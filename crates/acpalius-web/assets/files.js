// The file manager of a site. Every change is a request the daemon carries out
// as the site's own user; this script only draws. Names are always set as text,
// never as HTML: the site's users choose them.
(() => {
  "use strict";

  const root = document.getElementById("files");
  if (!root) return;

  const EDIT_LIMIT = 2 * 1024 * 1024;
  const MODES = {
    php: "application/x-httpd-php", phtml: "application/x-httpd-php",
    html: "htmlmixed", htm: "htmlmixed", twig: "htmlmixed", vue: "htmlmixed",
    js: "javascript", mjs: "javascript", cjs: "javascript", ts: "text/typescript",
    json: "application/json", css: "css", scss: "text/x-scss", less: "text/x-less",
    xml: "xml", svg: "xml", sql: "sql", yml: "yaml", yaml: "yaml", md: "markdown",
    sh: "shell", bash: "shell", env: "shell", conf: "nginx",
  };

  const { base, csrf } = root.dataset;
  const text = (key) => root.getAttribute("data-t-" + key) || "";
  const get = (id) => document.getElementById(id);

  const rows = get("fm-rows");
  const all = get("fm-all");
  const picker = get("fm-picker");
  const drop = get("fm-drop");
  const errorBox = get("fm-error");
  const progress = get("fm-progress");

  let current = "";
  let entries = [];
  const selected = new Set();

  const join = (dir, name) => (dir ? dir + "/" + name : name);
  const parent = (path) => path.split("/").slice(0, -1).join("/");
  const query = (path) => "?path=" + encodeURIComponent(path);
  const isName = (name) => name !== "" && name !== "." && name !== ".." && !name.includes("/");

  function element(tag, className, content) {
    const node = document.createElement(tag);
    if (className) node.className = className;
    if (content !== undefined) node.textContent = content;
    return node;
  }

  function icon(kind) {
    const template = get("fm-icon-" + (kind === "directory" || kind === "link" ? kind : "file"));
    return template.content.cloneNode(true);
  }

  class Refused extends Error {
    constructor(code, detail) {
      super(text(code) || text("failed"));
      this.code = code;
      this.detail = detail || "";
    }
  }

  async function checked(response) {
    // A session that ended is answered with the login page.
    if (response.redirected) {
      window.location.assign("/login");
      throw new Refused("failed");
    }
    if (response.ok) return response;
    let body = {};
    try {
      body = await response.json();
    } catch (_) {
      // Not from the file routes, such as a proxy's page.
    }
    throw new Refused(body.error || "failed", body.message);
  }

  function show(error) {
    errorBox.hidden = !error;
    errorBox.textContent = "";
    if (!error) return;
    errorBox.append(element("div", "", error.message));
    if (error.detail) errorBox.append(element("code", "text-break", error.detail));
  }

  const list = async (path) =>
    (await checked(await fetch(base + "/list" + query(path)))).json();

  async function change(action) {
    await checked(await fetch(base + "/op", {
      method: "POST",
      headers: { "Content-Type": "application/json", "X-CSRF-Token": csrf },
      body: JSON.stringify(action),
    }));
  }

  // Runs one change, shows why it failed and draws what is there now.
  async function run(work) {
    show(null);
    get("fm-progress-text").textContent = text("working");
    get("fm-progress-bar").removeAttribute("value");
    progress.hidden = false;
    try {
      await work();
    } catch (error) {
      show(error);
    }
    progress.hidden = true;
    await open(current, true);
  }

  // ---- listing and tree

  const size = (bytes) => {
    const units = ["B", "KB", "MB", "GB", "TB"];
    let unit = 0;
    let value = bytes;
    while (value >= 1024 && unit < units.length - 1) {
      value /= 1024;
      unit += 1;
    }
    return (unit ? value.toFixed(1) : value) + " " + units[unit];
  };

  const mode = (bits) => bits.toString(8).padStart(3, "0");

  function chosen() {
    return entries.filter((entry) => selected.has(entry.name));
  }

  const isArchive = (name) => /\.(zip|tar|tar\.gz|tgz)$/i.test(name);

  function updateToolbar() {
    const picked = chosen();
    const one = picked.length === 1;
    const allows = {
      some: picked.length > 0,
      one,
      file: one && picked[0].kind !== "directory" && !picked[0].opens,
      archive: one && picked[0].kind === "file" && isArchive(picked[0].name),
    };
    root.querySelectorAll("[data-need]").forEach((button) => {
      button.disabled = !allows[button.dataset.need];
    });
    all.checked = entries.length > 0 && picked.length === entries.length;
    rows.querySelectorAll("tr").forEach((row) => {
      const on = selected.has(row.dataset.name);
      row.classList.toggle("table-active", on);
      row.querySelector("input").checked = on;
    });
  }

  function draw() {
    rows.textContent = "";
    for (const entry of entries) {
      const row = element("tr");
      row.dataset.name = entry.name;

      const box = element("input", "form-check-input");
      box.type = "checkbox";
      box.setAttribute("aria-label", entry.name);
      box.addEventListener("change", () => {
        if (box.checked) selected.add(entry.name);
        else selected.delete(entry.name);
        updateToolbar();
      });
      row.append(element("td"));
      row.lastChild.append(box);

      const name = element("button", "btn btn-link p-0 acp-name text-reset");
      name.type = "button";
      const kind = entry.kind === "link" ? "link" : entry.opens ? "directory" : "file";
      name.append(icon(kind), element("span", "text-break", entry.name));
      name.addEventListener("click", () => {
        if (entry.opens) open(join(current, entry.name));
        else edit(entry);
      });
      row.append(element("td"));
      row.lastChild.append(name);

      row.append(
        element("td", "text-end text-secondary text-nowrap", entry.opens ? "" : size(entry.size)),
        element("td", "font-monospace text-secondary", mode(entry.mode)),
        element("td", "text-secondary text-nowrap",
          new Date(entry.modified * 1000).toLocaleString(document.documentElement.lang)),
      );
      rows.append(row);
    }
    get("fm-empty").hidden = entries.length > 0;
    updateToolbar();
  }

  function crumbs() {
    const trail = get("fm-path");
    trail.textContent = "";
    const parts = current ? current.split("/") : [];
    [text("home"), ...parts].forEach((part, index) => {
      const item = element("li", "breadcrumb-item" + (index === parts.length ? " active" : ""));
      const link = element("button", "btn btn-link p-0", part);
      link.type = "button";
      link.addEventListener("click", () => open(parts.slice(0, index).join("/")));
      item.append(link);
      trail.append(item);
    });
  }

  // The tree holds the folders seen so far, and is open along the current path.
  const folders = new Map();

  function branch(path) {
    const ul = element("ul");
    for (const name of folders.get(path) || []) {
      const below = join(path, name);
      const li = element("li");
      const link = element("button", "btn btn-link p-0 acp-name text-reset" + (below === current ? " active" : ""));
      link.type = "button";
      link.append(icon("directory"), element("span", "", name));
      link.addEventListener("click", () => open(below));
      li.append(link);
      if (current === below || current.startsWith(below + "/")) li.append(branch(below));
      ul.append(li);
    }
    return ul;
  }

  function drawTree() {
    const tree = get("fm-tree");
    tree.textContent = "";
    const li = element("li");
    const home = element("button", "btn btn-link p-0 acp-name text-reset" + (current === "" ? " active" : ""));
    home.type = "button";
    home.append(icon("directory"), element("span", "", text("home")));
    home.addEventListener("click", () => open(""));
    li.append(home, branch(""));
    tree.append(li);
  }

  let latest = 0;
  let drawn = false;

  async function open(path, keepError) {
    const request = ++latest;
    if (!keepError) show(null);
    try {
      const found = await list(path);
      // Fill in the folders above, so the tree is complete after a reload.
      const parts = path ? path.split("/") : [];
      for (let depth = 0; depth < parts.length; depth += 1) {
        const above = parts.slice(0, depth).join("/");
        if (!folders.has(above)) {
          folders.set(above, (await list(above)).filter((e) => e.opens).map((e) => e.name));
        }
      }
      if (request !== latest) return;
      if (path !== current) selected.clear();
      current = path;
      entries = found;
      drawn = true;
      folders.set(path, found.filter((entry) => entry.opens).map((entry) => entry.name));
      const names = new Set(found.map((entry) => entry.name));
      for (const name of selected) if (!names.has(name)) selected.delete(name);
      history.replaceState(null, "", "#" + encodeURIComponent(path));
      crumbs();
      draw();
      drawTree();
    } catch (error) {
      if (request !== latest) return;
      if (error.code === "not_found" && path) {
        folders.clear();
        await open(parent(path), keepError);
      } else {
        show(error);
        // Nothing on screen yet: show the site folder below the reason.
        if (!drawn && path) await open("", true);
      }
    }
  }

  // ---- questions

  const dialog = get("fm-ask");
  const input = get("fm-ask-input");
  const format = get("fm-ask-format");

  // Resolves to the typed text ("" without a field), or null when cancelled.
  function ask(title, { message = "", value, pick = false } = {}) {
    get("fm-ask-title").textContent = title;
    get("fm-ask-text").textContent = message;
    input.hidden = value === undefined;
    input.required = value !== undefined;
    input.value = value || "";
    format.hidden = !pick;
    dialog.returnValue = "cancel";
    dialog.showModal();
    if (!input.hidden) input.select();
    return new Promise((resolve) => {
      dialog.addEventListener("close", () => {
        resolve(dialog.returnValue === "ok" ? input.value.trim() : null);
      }, { once: true });
    });
  }

  async function askName(title, value) {
    const name = await ask(title, { value });
    if (name === null) return null;
    if (isName(name)) return name;
    show(new Refused("invalid", text("bad-name")));
    return null;
  }

  // ---- upload

  function send(path, file, label) {
    return new Promise((resolve, reject) => {
      const request = new XMLHttpRequest();
      const bar = get("fm-progress-bar");
      request.open("PUT", base + "/file" + query(path));
      request.setRequestHeader("X-CSRF-Token", csrf);
      request.upload.addEventListener("progress", (event) => {
        if (event.lengthComputable) bar.value = (event.loaded / event.total) * 100;
      });
      get("fm-progress-text").textContent = text("uploading") + " " + label;
      progress.hidden = false;
      request.addEventListener("load", () => {
        if (request.status === 204) return resolve();
        let body = {};
        try {
          body = JSON.parse(request.responseText);
        } catch (_) {
          // Not from the file routes.
        }
        reject(new Refused(body.error || "failed", body.message || path));
      });
      request.addEventListener("error", () => reject(new Refused("failed", path)));
      request.send(file);
    });
  }

  // `items` are { path, file }, and `file` is missing for an empty folder.
  async function upload(items) {
    if (!items.length) return;
    const taken = new Set(entries.map((entry) => entry.name));
    const replaced = [...new Set(items.map((item) => item.path.split("/")[0]))]
      .filter((name) => taken.has(name));
    if (replaced.length &&
        (await ask(text("confirm-replace"), { message: replaced.join(", ") })) === null) {
      return;
    }
    const into = current;
    await run(async () => {
      const made = new Set();
      const makeFolders = async (relative) => {
        const parts = relative.split("/");
        for (let depth = 1; depth <= parts.length; depth += 1) {
          const folder = parts.slice(0, depth).join("/");
          if (!folder || made.has(folder)) continue;
          try {
            await change({ kind: "mkdir", path: join(into, folder) });
          } catch (error) {
            if (error.code !== "exists") throw error;
          }
          made.add(folder);
        }
      };
      let done = 0;
      for (const item of items) {
        done += 1;
        await makeFolders(item.file ? parent(item.path) : item.path);
        if (item.file) {
          await send(join(into, item.path), item.file, `${item.path} (${done}/${items.length})`);
        }
      }
    });
  }

  // Reads a dropped folder, a batch at a time as the browser hands it out.
  async function walk(entry, prefix, into) {
    const path = prefix + entry.name;
    if (entry.isFile) {
      const file = await new Promise((resolve, reject) => entry.file(resolve, reject));
      into.push({ path, file });
      return;
    }
    const reader = entry.createReader();
    let empty = true;
    for (;;) {
      const batch = await new Promise((resolve, reject) => reader.readEntries(resolve, reject));
      if (!batch.length) break;
      empty = false;
      for (const child of batch) await walk(child, path + "/", into);
    }
    if (empty) into.push({ path });
  }

  // ---- editor

  const editorDialog = get("fm-editor");
  const editorState = get("fm-editor-state");
  let editor = null;
  let editing = "";

  function extension(name) {
    return name.slice(name.lastIndexOf(".") + 1).toLowerCase();
  }

  async function save() {
    editorState.textContent = text("working");
    const content = new Blob([editor.getValue()]);
    const generation = editor.changeGeneration();
    try {
      await send(editing, content, editing);
      editor.markClean(generation);
      editorState.textContent = text("saved");
    } catch (error) {
      editorState.textContent = error.message + (error.detail ? ": " + error.detail : "");
    }
    progress.hidden = true;
  }

  async function edit(entry) {
    show(null);
    const path = join(current, entry.name);
    if (entry.size > EDIT_LIMIT) return show(new Refused("too-large", path));
    let content;
    try {
      const response = await checked(await fetch(base + "/file" + query(path)));
      const bytes = await response.arrayBuffer();
      // Anything that would not be written back unchanged is not opened.
      content = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(bytes);
      if (content.includes("\0")) throw new TypeError("binary");
    } catch (error) {
      return show(error instanceof TypeError ? new Refused("binary", path) : error);
    }
    editing = path;
    get("fm-editor-name").textContent = path;
    editorState.textContent = "";
    editorDialog.showModal();
    if (!editor) {
      editor = window.CodeMirror.fromTextArea(get("fm-editor-text"), {
        lineNumbers: true,
        matchBrackets: true,
        indentUnit: 4,
        extraKeys: { "Ctrl-S": save, "Cmd-S": save },
      });
      editor.on("change", () => { editorState.textContent = ""; });
    }
    editor.setOption("lineSeparator", content.includes("\r\n") ? "\r\n" : null);
    editor.setOption("mode", entry.name.startsWith(".env") ? "shell" : MODES[extension(entry.name)] || null);
    editor.setValue(content);
    editor.clearHistory();
    editor.markClean();
    editor.refresh();
    editor.focus();
  }

  async function close() {
    if (!editor.isClean() && !window.confirm(text("discard"))) return;
    editorDialog.close();
    await open(current);
  }

  get("fm-editor-save").addEventListener("click", save);
  get("fm-editor-close").addEventListener("click", close);
  editorDialog.addEventListener("cancel", (event) => {
    event.preventDefault();
    close();
  });
  window.addEventListener("beforeunload", (event) => {
    if (editorDialog.open && !editor.isClean()) event.preventDefault();
  });

  // ---- toolbar

  const actions = {
    up: () => open(parent(current)),
    refresh: () => {
      folders.clear();
      return open(current);
    },
    upload: () => picker.click(),
    edit: () => edit(chosen()[0]),
    download: () => window.location.assign(base + "/file" + query(join(current, chosen()[0].name))),
    "new-file": async () => {
      const name = await askName(text("new-file"), "");
      if (name) await run(() => change({ kind: "create_file", path: join(current, name) }));
    },
    "new-folder": async () => {
      const name = await askName(text("new-folder"), "");
      if (name) await run(() => change({ kind: "mkdir", path: join(current, name) }));
    },
    rename: async () => {
      const old = chosen()[0].name;
      const name = await askName(text("rename"), old);
      if (!name || name === old) return;
      folders.clear();
      await run(() => change({ kind: "rename", from: join(current, old), to: join(current, name) }));
    },
    chmod: async () => {
      const entry = chosen()[0];
      const value = await ask(text("permissions"), { message: text("mode"), value: mode(entry.mode) });
      if (value === null) return;
      if (!/^[0-7]{3}$/.test(value)) return show(new Refused("invalid", text("mode")));
      await run(() => change({ kind: "chmod", path: join(current, entry.name), mode: parseInt(value, 8) }));
    },
    compress: async () => {
      const paths = chosen().map((entry) => join(current, entry.name));
      const first = chosen().length === 1 ? chosen()[0].name : "archive";
      const name = await ask(text("compress"), { value: first, pick: true });
      if (name === null) return;
      if (!isName(name)) return show(new Refused("invalid", text("bad-name")));
      const kind = format.value;
      const file = name.endsWith("." + kind) ? name : name + "." + kind;
      await run(() => change({ kind: "compress", paths, to: join(current, file), format: kind }));
    },
    extract: async () => {
      const path = join(current, chosen()[0].name);
      const to = await ask(text("extract"), { message: text("destination"), value: "." });
      if (to === null) return;
      if (to !== "." && !isName(to)) return show(new Refused("invalid", text("bad-name")));
      const target = to === "." ? current : join(current, to);
      await run(async () => {
        if (to !== ".") {
          try {
            await change({ kind: "mkdir", path: target });
          } catch (error) {
            if (error.code !== "exists") throw error;
          }
        }
        await change({ kind: "extract", path, to: target });
      });
    },
    delete: async () => {
      const names = chosen().map((entry) => entry.name);
      if ((await ask(text("confirm-delete"), { message: names.join(", ") })) === null) return;
      folders.clear();
      await run(() => change({ kind: "delete", paths: names.map((name) => join(current, name)) }));
    },
  };

  root.querySelectorAll("[data-do]").forEach((button) => {
    button.addEventListener("click", () => actions[button.dataset.do]());
  });

  all.addEventListener("change", () => {
    selected.clear();
    if (all.checked) entries.forEach((entry) => selected.add(entry.name));
    updateToolbar();
  });

  picker.addEventListener("change", () => {
    const items = [...picker.files].map((file) => ({ path: file.name, file }));
    picker.value = "";
    upload(items);
  });

  drop.addEventListener("dragover", (event) => {
    event.preventDefault();
    drop.classList.add("acp-dropping");
  });
  drop.addEventListener("dragleave", (event) => {
    if (!drop.contains(event.relatedTarget)) drop.classList.remove("acp-dropping");
  });
  drop.addEventListener("drop", async (event) => {
    event.preventDefault();
    drop.classList.remove("acp-dropping");
    // Both lists empty themselves once this handler yields.
    const dropped = [...event.dataTransfer.items]
      .map((item) => item.webkitGetAsEntry && item.webkitGetAsEntry())
      .filter(Boolean);
    const plain = [...event.dataTransfer.files];
    const items = [];
    try {
      for (const entry of dropped) await walk(entry, "", items);
    } catch (_) {
      return show(new Refused("failed"));
    }
    if (!dropped.length) items.push(...plain.map((file) => ({ path: file.name, file })));
    await upload(items);
  });

  // Start where the address says, else in the folder that holds the site.
  (async () => {
    const wanted = window.location.hash.slice(1);
    let start = "current";
    try {
      start = wanted ? decodeURIComponent(wanted) : start;
    } catch (_) {
      // A broken address starts at the usual place.
    }
    await open(start);
  })();
})();
