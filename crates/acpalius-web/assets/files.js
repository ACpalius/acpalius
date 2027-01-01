// The file manager of a site. Every change is a request the daemon carries out;
// this script only draws and asks. Names are always set as text, never as HTML:
// the site's users choose them.
(() => {
  "use strict";

  const root = document.getElementById("files");
  if (!root) return;

  const MODES = {
    php: "application/x-httpd-php", phtml: "application/x-httpd-php",
    html: "htmlmixed", htm: "htmlmixed", twig: "htmlmixed", vue: "htmlmixed",
    js: "javascript", mjs: "javascript", cjs: "javascript", ts: "text/typescript",
    json: "application/json", css: "css", scss: "text/x-scss", less: "text/x-less",
    xml: "xml", svg: "xml", sql: "sql", yml: "yaml", yaml: "yaml", md: "markdown",
    sh: "shell", bash: "shell", env: "shell", conf: "nginx", ini: "shell", cnf: "shell",
  };
  const IMAGES = {
    png: "image/png", jpg: "image/jpeg", jpeg: "image/jpeg", gif: "image/gif",
    webp: "image/webp", svg: "image/svg+xml",
  };
  const { base, csrf, home } = root.dataset;
  const T = {};
  root.querySelectorAll("#fm-text [data-k]").forEach((node) => { T[node.dataset.k] = node.textContent; });
  const text = (key) => T[key] || "";
  const get = (id) => document.getElementById(id);

  const rows = get("fm-rows");
  const all = get("fm-all");
  const picker = get("fm-picker");
  const drop = get("fm-drop");
  const errorBox = get("fm-error");
  const noticeBox = get("fm-notice");
  const progress = get("fm-progress");
  const menu = get("fm-menu");

  let current = "";
  let entries = [];
  let results = null; // search hits, shown instead of the folder
  let sortBy = "name";
  let sortDown = false;
  let anchor = null; // last row clicked, for ranges
  let clipboard = null; // { cut, dir, names }
  const selected = new Set();

  const join = (dir, name) => (dir ? dir + "/" + name : name);
  const parent = (path) => path.split("/").slice(0, -1).join("/");
  const baseName = (path) => path.split("/").pop();
  const query = (path) => "?path=" + encodeURIComponent(path);
  const isName = (name) => name !== "" && name !== "." && name !== ".." && !name.includes("/") && !name.includes("\\");
  const extension = (name) => (name.includes(".") ? name.slice(name.lastIndexOf(".") + 1).toLowerCase() : "");
  // Files a text editor is no use for: archives, media, documents, programs.
  const NOT_TEXT = /\.(zip|tar|tgz|gz|bz2|xz|zst|7z|rar|pdf|docx?|xlsx?|pptx?|odt|ods|mp3|mp4|m4a|wav|ogg|flac|avi|mkv|mov|webm|ttf|otf|woff2?|eot|exe|dll|so|bin|phar|class|jar|iso|dmg|db|sqlite3?|ico|bmp|tiff?|psd)$/i;
  const editable = (name) => !NOT_TEXT.test(name);
  const isArchive = (name) => /\.(zip|tar|tar\.gz|tgz)$/i.test(name);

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

  function notify(message) {
    noticeBox.hidden = !message;
    noticeBox.textContent = message || "";
  }

  const list = async (path) =>
    (await checked(await fetch(base + "/list" + query(path)))).json();

  // Sends one change; resolves to the answer's JSON when it has one.
  async function change(action) {
    const response = await checked(await fetch(base + "/op", {
      method: "POST",
      headers: { "Content-Type": "application/json", "X-CSRF-Token": csrf },
      body: JSON.stringify(action),
    }));
    return response.status === 204 ? null : response.json();
  }

  // Runs one change, shows why it failed and draws what is there now.
  async function run(work) {
    show(null);
    notify("");
    get("fm-progress-text").textContent = text("working");
    get("fm-progress-bar").removeAttribute("value");
    get("fm-progress-cancel").hidden = true;
    progress.hidden = false;
    let result = null;
    try {
      result = await work();
    } catch (error) {
      show(error);
    }
    progress.hidden = true;
    await open(current, true);
    return result;
  }

  // ---- listing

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

  const octal = (bits) => (bits & 0o777).toString(8).padStart(3, "0");
  const symbolic = (bits) =>
    [6, 3, 0].map((shift) => {
      const part = (bits >> shift) & 7;
      return (part & 4 ? "r" : "-") + (part & 2 ? "w" : "-") + (part & 1 ? "x" : "-");
    }).join("");

  function shown() {
    const filter = get("fm-filter").value.trim().toLowerCase();
    const hidden = get("fm-hidden").checked;
    const found = entries.filter((entry) =>
      (hidden || !entry.name.startsWith(".")) && (!filter || entry.name.toLowerCase().includes(filter)));
    const order = sortDown ? -1 : 1;
    found.sort((a, b) => {
      if (a.opens !== b.opens) return a.opens ? -1 : 1;
      if (sortBy === "size") return (a.size - b.size) * order;
      if (sortBy === "modified") return (a.modified - b.modified) * order;
      return a.name.localeCompare(b.name) * order;
    });
    return found;
  }

  function chosen() {
    return entries.filter((entry) => selected.has(entry.name));
  }

  function updateToolbar() {
    const picked = chosen();
    const allows = {
      some: picked.length > 0 && !results,
      paste: Boolean(clipboard) && !results,
    };
    root.querySelectorAll("[data-need]").forEach((button) => {
      button.disabled = !allows[button.dataset.need];
    });
    const visible = shown();
    all.checked = visible.length > 0 && visible.every((entry) => selected.has(entry.name));
    rows.querySelectorAll("tr[data-name]").forEach((row) => {
      const on = selected.has(row.dataset.name);
      row.classList.toggle("table-active", on);
      const box = row.querySelector("input");
      if (box) box.checked = on;
    });
  }

  function setSelection(name, on) {
    if (on) selected.add(name);
    else selected.delete(name);
  }

  function rowClick(entry, event) {
    const visible = shown();
    if (event.shiftKey && anchor !== null) {
      const from = visible.findIndex((e) => e.name === anchor);
      const to = visible.findIndex((e) => e.name === entry.name);
      if (from >= 0 && to >= 0) {
        const [low, high] = from < to ? [from, to] : [to, from];
        if (!(event.ctrlKey || event.metaKey)) selected.clear();
        for (let index = low; index <= high; index += 1) selected.add(visible[index].name);
        updateToolbar();
        return;
      }
    }
    if (event.ctrlKey || event.metaKey) {
      setSelection(entry.name, !selected.has(entry.name));
    } else {
      selected.clear();
      selected.add(entry.name);
    }
    anchor = entry.name;
    updateToolbar();
  }

  function entryButton(label, handler, className) {
    const button = element("button", "btn btn-sm " + (className || ""), label);
    button.type = "button";
    button.addEventListener("click", handler);
    return button;
  }

  function draw() {
    rows.textContent = "";
    if (results) return drawResults();
    for (const entry of shown()) {
      const row = element("tr");
      row.dataset.name = entry.name;

      const box = element("input", "form-check-input");
      box.type = "checkbox";
      box.setAttribute("aria-label", entry.name);
      box.addEventListener("click", (event) => {
        event.stopPropagation();
        if (event.shiftKey) {
          event.preventDefault();
          rowClick(entry, event);
          return;
        }
        setSelection(entry.name, box.checked);
        anchor = entry.name;
        updateToolbar();
      });
      row.append(element("td"));
      row.lastChild.append(box);

      const name = element("button", "btn btn-link p-0 acp-name text-reset");
      name.type = "button";
      const kind = entry.kind === "link" ? "link" : entry.opens ? "directory" : "file";
      name.append(icon(kind), element("span", "text-break", entry.name));
      name.addEventListener("click", (event) => {
        if (event.shiftKey || event.ctrlKey || event.metaKey) return rowClick(entry, event);
        if (entry.opens) return open(join(current, entry.name));
        return openFile(entry);
      });
      row.append(element("td"));
      row.lastChild.append(name);

      row.append(
        element("td", "text-end text-secondary text-nowrap acp-mono", entry.opens ? "" : size(entry.size)),
        element("td", "text-secondary text-nowrap acp-mono", octal(entry.mode) + " " + symbolic(entry.mode)),
        element("td", "text-secondary text-nowrap acp-mono", (entry.owner || "") + ":" + (entry.group || "")),
        element("td", "text-secondary text-nowrap",
          new Date(entry.modified * 1000).toLocaleString(document.documentElement.lang)),
      );
      const actions = element("td", "text-end text-nowrap");
      if (!entry.opens && IMAGES[extension(entry.name)]) actions.append(entryButton(text("preview"), () => openFile(entry)));
      const more = entryButton("⋯", (event) => {
        event.stopPropagation();
        if (!selected.has(entry.name)) { selected.clear(); selected.add(entry.name); updateToolbar(); }
        const box2 = more.getBoundingClientRect();
        openMenu(box2.left, box2.bottom);
      });
      more.setAttribute("aria-label", text("more"));
      more.setAttribute("aria-haspopup", "menu");
      actions.append(more);
      row.append(actions);

      row.addEventListener("click", (event) => {
        if (event.target.closest("button, input, a")) return;
        rowClick(entry, event);
      });
      row.addEventListener("contextmenu", (event) => {
        event.preventDefault();
        if (!selected.has(entry.name)) { selected.clear(); selected.add(entry.name); anchor = entry.name; updateToolbar(); }
        openMenu(event.clientX, event.clientY);
      });
      rows.append(row);
    }
    get("fm-empty").hidden = shown().length > 0;
    updateToolbar();
  }

  function drawResults() {
    get("fm-empty").hidden = results.hits.length > 0;
    get("fm-empty").textContent = text("search-none");
    for (const hit of results.hits) {
      const row = element("tr");
      const name = element("button", "btn btn-link p-0 acp-name text-reset");
      name.type = "button";
      name.append(icon(hit.kind === "directory" ? "directory" : "file"), element("span", "text-break", hit.path));
      name.addEventListener("click", async () => {
        results = null;
        get("fm-empty").textContent = "";
        if (hit.kind === "directory") return open(hit.path);
        await open(parent(hit.path));
        const found = entries.find((entry) => entry.name === baseName(hit.path));
        if (found) { selected.clear(); selected.add(found.name); updateToolbar(); }
        return undefined;
      });
      row.append(element("td"), element("td"));
      row.children[1].append(name);
      if (hit.snippet) row.children[1].append(element("div", "text-secondary small acp-mono text-break", text("line") + " " + hit.line + ": " + hit.snippet));
      row.append(element("td"), element("td"), element("td"), element("td"), element("td"));
      rows.append(row);
    }
    if (results.truncated) {
      const row = element("tr");
      const cell = element("td", "text-secondary", text("search-cut"));
      cell.colSpan = 7;
      row.append(cell);
      rows.append(row);
    }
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
    get("fm-goto-input").value = current;
    get("fm-copy-dir").dataset.value = home + (current ? "/" + current : "");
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
      results = null;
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

  function closed(element2, value) {
    return new Promise((resolve) => {
      element2.addEventListener("close", () => resolve(value()), { once: true });
    });
  }

  // Resolves to the typed text ("" without a field), or null when cancelled.
  function ask(title, { message = "", value } = {}) {
    get("fm-ask-title").textContent = title;
    get("fm-ask-text").textContent = message;
    input.hidden = value === undefined;
    input.required = value !== undefined;
    input.value = value || "";
    dialog.returnValue = "cancel";
    dialog.showModal();
    if (!input.hidden) input.select();
    return closed(dialog, () => (dialog.returnValue === "ok" ? input.value.trim() : null));
  }

  async function askName(title, value) {
    const name = await ask(title, { value });
    if (name === null) return null;
    if (isName(name)) return name;
    show(new Refused("invalid", text("bad-name")));
    return null;
  }

  // ---- context menu

  function menuItems() {
    const picked = chosen();
    const one = picked.length === 1 ? picked[0] : null;
    const file = one && !one.opens;
    const items = [];
    const add = (label, handler) => items.push([label, handler]);
    if (one && one.opens) add(text("open"), () => open(join(current, one.name)));
    if (file && !IMAGES[extension(one.name)] && editable(one.name)) add(text("edit"), () => openFile(one));
    if (file && IMAGES[extension(one.name)]) add(text("preview"), () => openFile(one));
    if (file) add(text("download"), () => actions.download());
    if (one) add(text("rename"), () => actions.rename());
    if (one) add(text("duplicate"), () => actions.duplicate());
    add(text("copy"), () => actions.copy());
    add(text("cut"), () => actions.cut());
    add(text("archive"), () => actions.archive());
    if (one && one.kind === "file" && isArchive(one.name)) add(text("extract"), () => actions.extract());
    add(text("permissions"), () => actions.chmod());
    add(text("repair"), () => actions.repair());
    add(text("copy-path"), () => actions["copy-path"]());
    add(text("delete"), () => actions.delete());
    return items;
  }

  function openMenu(x, y) {
    menu.textContent = "";
    for (const [label, handler] of menuItems()) {
      const item = element("li");
      item.setAttribute("role", "none");
      const button = element("button", "acp-menu-item", label);
      button.type = "button";
      button.setAttribute("role", "menuitem");
      button.addEventListener("click", () => {
        closeMenu();
        handler();
      });
      item.append(button);
      menu.append(item);
    }
    menu.hidden = false;
    const box = menu.getBoundingClientRect();
    menu.style.left = Math.max(0, Math.min(x, window.innerWidth - box.width - 4)) + "px";
    menu.style.top = Math.max(0, Math.min(y, window.innerHeight - box.height - 4)) + "px";
    menu.querySelector("button")?.focus();
  }

  function closeMenu() {
    menu.hidden = true;
  }

  document.addEventListener("click", (event) => {
    if (!menu.hidden && !menu.contains(event.target)) closeMenu();
  });
  document.addEventListener("scroll", closeMenu, true);
  menu.addEventListener("keydown", (event) => {
    const buttons = [...menu.querySelectorAll("button")];
    const at = buttons.indexOf(document.activeElement);
    if (event.key === "ArrowDown") { buttons[(at + 1) % buttons.length].focus(); event.preventDefault(); }
    if (event.key === "ArrowUp") { buttons[(at - 1 + buttons.length) % buttons.length].focus(); event.preventDefault(); }
    if (event.key === "Escape") closeMenu();
  });

  // ---- upload

  let uploading = null; // the request now running
  let cancelled = false;

  function send(path, file, label) {
    return new Promise((resolve, reject) => {
      const request = new XMLHttpRequest();
      uploading = request;
      const bar = get("fm-progress-bar");
      const status = get("fm-progress-text");
      const started = Date.now();
      request.open("PUT", base + "/file" + query(path));
      request.setRequestHeader("X-CSRF-Token", csrf);
      request.upload.addEventListener("progress", (event) => {
        if (!event.lengthComputable) return;
        bar.value = (event.loaded / event.total) * 100;
        const seconds = Math.max((Date.now() - started) / 1000, 0.1);
        status.textContent = `${text("uploading")} ${label} · ${Math.round(bar.value)}% · ${size(event.loaded / seconds)} ${text("per-second")}`;
      });
      status.textContent = text("uploading") + " " + label;
      get("fm-progress-cancel").hidden = false;
      progress.hidden = false;
      request.addEventListener("load", () => {
        uploading = null;
        if (request.status === 204) return resolve();
        let body = {};
        try {
          body = JSON.parse(request.responseText);
        } catch (_) {
          // Not from the file routes.
        }
        return reject(new Refused(body.error || "failed", body.message || path));
      });
      request.addEventListener("abort", () => { uploading = null; reject(new Refused("failed", text("cancelled"))); });
      request.addEventListener("error", () => { uploading = null; reject(new Refused("failed", path)); });
      request.send(file);
    });
  }

  get("fm-progress-cancel").addEventListener("click", () => {
    cancelled = true;
    if (uploading) uploading.abort();
  });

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
    cancelled = false;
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
        if (cancelled) break;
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

  // ---- syntax

  // Brackets and quotes of JavaScript and CSS, tags of HTML. Errors name a line.
  function scanBrackets(source, cssLike) {
    const pairs = { ")": "(", "]": "[", "}": "{" };
    const stack = [];
    const issues = [];
    let line = 1;
    let column = 0;
    for (let i = 0; i < source.length; i += 1) {
      const c = source[i];
      const next = source[i + 1];
      column += 1;
      if (c === "\n") { line += 1; column = 0; continue; }
      if (c === "/" && next === "*") {
        const end = source.indexOf("*/", i + 2);
        if (end < 0) { issues.push({ line, column, message: "/* is never closed" }); return issues; }
        for (const ch of source.slice(i, end + 2)) if (ch === "\n") { line += 1; }
        i = end + 1;
        continue;
      }
      if (!cssLike && c === "/" && next === "/") {
        while (i < source.length && source[i] !== "\n") i += 1;
        i -= 1;
        continue;
      }
      if (c === '"' || c === "'" || (!cssLike && c === "`")) {
        const startLine = line;
        let j = i + 1;
        while (j < source.length && source[j] !== c) {
          if (source[j] === "\\") j += 1;
          if (source[j] === "\n") {
            line += 1;
            if (c !== "`") break;
          }
          j += 1;
        }
        if (source[j] !== c) { issues.push({ line: startLine, column, message: "a quote is never closed" }); return issues; }
        i = j;
        continue;
      }
      if (c === "(" || c === "[" || c === "{") stack.push({ c, line, column });
      if (pairs[c]) {
        const top = stack.pop();
        if (!top || top.c !== pairs[c]) {
          issues.push({ line, column, message: `unexpected ${c}` });
          return issues;
        }
      }
    }
    for (const open2 of stack.slice(-1)) issues.push({ line: open2.line, column: open2.column, message: `${open2.c} is never closed` });
    return issues;
  }

  const VOID = new Set("area base br col embed hr img input link meta param source track wbr".split(" "));

  function scanTags(source) {
    // The scan is not linear; a large file from a site must not freeze the tab.
    if (source.length > 200000) return [];
    const stack = [];
    const issues = [];
    // The lookahead stops the name and the attributes from splitting the same run.
    const pattern = /<!--[\s\S]*?-->|<(\/?)([a-zA-Z][\w:-]*)(?![\w:-])((?:"[^"]*"|'[^']*'|[^'">])*)>/g;
    const lineAt = (offset) => source.slice(0, offset).split("\n").length;
    let found;
    while ((found = pattern.exec(source)) !== null) {
      if (!found[2]) continue;
      const name = found[2].toLowerCase();
      if (name === "script" || name === "style") {
        if (!found[1]) {
          const end = source.toLowerCase().indexOf("</" + name, pattern.lastIndex);
          if (end < 0) { issues.push({ line: lineAt(found.index), column: 0, message: `<${name}> is never closed` }); return issues; }
          pattern.lastIndex = end;
        }
      }
      if (VOID.has(name) || found[3].endsWith("/")) continue;
      if (!found[1]) {
        stack.push({ name, line: lineAt(found.index) });
      } else {
        const top = stack.pop();
        if (!top || top.name !== name) {
          issues.push({ line: lineAt(found.index), column: 0, message: `</${name}> does not match ${top ? "<" + top.name + ">" : "an open tag"}` });
          return issues;
        }
      }
    }
    // Closing tags are optional for a few elements.
    const optional = new Set(["li", "p", "td", "th", "tr", "option", "dt", "dd", "body", "html", "head"]);
    for (const left of stack.filter((tag) => !optional.has(tag.name)).slice(-1)) {
      issues.push({ line: left.line, column: 0, message: `<${left.name}> is never closed` });
    }
    return issues;
  }

  function clientCheck(name, source) {
    const ext = extension(name);
    if (ext === "js" || ext === "mjs" || ext === "cjs") return scanBrackets(source, false);
    if (ext === "css") return scanBrackets(source, true);
    if (ext === "html" || ext === "htm") return scanTags(source);
    return null;
  }

  async function serverCheck(path, source) {
    const response = await checked(await fetch(base + "/check" + query(path), {
      method: "POST",
      headers: { "X-CSRF-Token": csrf },
      body: new Blob([source]),
    }));
    return response.json();
  }

  // ---- editor

  const editorDialog = get("fm-editor");
  const editorState = get("fm-editor-state");
  let editor = null;
  let editing = "";
  let marked = []; // lines carrying an error mark

  function clearMarks() {
    if (!editor) return;
    for (const line of marked) {
      editor.removeLineClass(line, "background", "acp-err-line");
      editor.setGutterMarker(line, "acp-lint", null);
    }
    marked = [];
    get("fm-syntax").hidden = true;
  }

  function markIssues(issues) {
    clearMarks();
    if (!issues.length) return;
    for (const issue of issues.slice(0, 20)) {
      const line = Math.min(Math.max(issue.line - 1, 0), editor.lineCount() - 1);
      editor.addLineClass(line, "background", "acp-err-line");
      const dot = element("span", "acp-gutter-dot", "●");
      dot.title = issue.message;
      editor.setGutterMarker(line, "acp-lint", dot);
      marked.push(line);
    }
    const first = issues[0];
    get("fm-syntax-text").textContent = text("syntax-found") + ": " + first.message;
    const jump = get("fm-syntax-jump");
    jump.textContent = text("line") + " " + first.line;
    jump.onclick = () => {
      editor.setCursor({ line: Math.max(first.line - 1, 0), ch: Math.max(first.column - 1, 0) });
      editor.focus();
    };
    get("fm-syntax").hidden = false;
  }

  // Resolves to the issues found, or null when this kind of file has no check.
  async function issuesOf(path, source) {
    const local = clientCheck(baseName(path), source);
    if (local) return local;
    const report = await serverCheck(path, source);
    return report.checked ? report.issues : null;
  }

  async function checkSyntax() {
    editorState.textContent = text("working");
    try {
      const issues = await issuesOf(editing, editor.getValue());
      if (issues === null) editorState.textContent = text("syntax-unchecked");
      else if (issues.length === 0) { clearMarks(); editorState.textContent = text("syntax-ok"); }
      else { markIssues(issues); editorState.textContent = ""; }
    } catch (error) {
      editorState.textContent = error.message;
    }
  }

  async function save() {
    editorState.textContent = text("working");
    const source = editor.getValue();
    try {
      // A syntax error does not stop the save, but it is asked about first.
      const issues = await issuesOf(editing, source).catch(() => null);
      if (issues && issues.length) {
        markIssues(issues);
        if ((await ask(text("syntax-found"), { message: text("syntax-save-anyway") })) === null) {
          editorState.textContent = "";
          return;
        }
      } else {
        clearMarks();
      }
      const generation = editor.changeGeneration();
      await send(editing, new Blob([source]), editing);
      editor.markClean(generation);
      editorState.textContent = text("saved");
    } catch (error) {
      editorState.textContent = error.message + (error.detail ? ": " + error.detail : "");
    }
    progress.hidden = true;
  }

  // Lines that start a more indented block can be folded.
  function foldAt(line) {
    const indent = (n) => {
      const value = editor.getLine(n);
      return value.trim() === "" ? -1 : value.search(/\S/);
    };
    const start = indent(line);
    if (start === -1) return null;
    let end = line;
    for (let n = line + 1; n < editor.lineCount(); n += 1) {
      const level = indent(n);
      if (level === -1) continue;
      if (level <= start) break;
      end = n;
    }
    if (end === line) return null;
    return { from: { line, ch: editor.getLine(line).length }, to: { line: end, ch: editor.getLine(end).length } };
  }

  // Whether the next line with text is indented further. Looks only a little
  // ahead, so a file of blank or deep lines stays cheap on every change.
  function startsBlock(line) {
    const value = editor.getLine(line);
    if (value.trim() === "") return false;
    for (let n = line + 1; n < editor.lineCount() && n <= line + 100; n += 1) {
      const next = editor.getLine(n);
      if (next.trim() !== "") return next.search(/\S/) > value.search(/\S/);
    }
    return false;
  }

  function toggleFold(line) {
    const existing = editor.findMarksAt({ line, ch: editor.getLine(line).length }).find((mark) => mark.acpFold);
    if (existing) { existing.clear(); return; }
    const range = foldAt(line);
    if (!range) return;
    const widget = element("span", "acp-fold-widget", "⋯");
    const mark = editor.markText(range.from, range.to, { collapsed: true, replacedWith: widget });
    mark.acpFold = true;
    widget.addEventListener("click", () => mark.clear());
  }

  function ensureEditor() {
    if (editor) return;
    editor = window.CodeMirror.fromTextArea(get("fm-editor-text"), {
      lineNumbers: true,
      matchBrackets: true,
      indentUnit: 4,
      gutters: ["CodeMirror-linenumbers", "acp-fold", "acp-lint"],
      extraKeys: {
        "Ctrl-S": save, "Cmd-S": save,
        "Ctrl-F": () => openFind(false), "Cmd-F": () => openFind(false),
        "Ctrl-H": () => openFind(true), "Cmd-Alt-F": () => openFind(true),
        "Esc": () => { if (editorDialog.classList.contains("acp-full")) toggleFull(); },
      },
    });
    editor.on("change", () => { editorState.textContent = ""; });
    editor.on("gutterClick", (cm, line, gutter) => { if (gutter === "acp-fold") toggleFold(line); });
    editor.on("changes", () => {
      // A fold arrow where a block starts.
      for (let n = 0; n < editor.lineCount() && n < 5000; n += 1) {
        const can = startsBlock(n);
        const has = editor.lineInfo(n).gutterMarkers?.["acp-fold"];
        if (can && !has) {
          const arrow = element("span", "acp-fold-arrow", "▾");
          arrow.title = text("fold");
          editor.setGutterMarker(n, "acp-fold", arrow);
        } else if (!can && has) {
          editor.setGutterMarker(n, "acp-fold", null);
        }
      }
    });
  }

  async function openFile(entry) {
    const ext = extension(entry.name);
    if (IMAGES[ext]) return preview(entry, IMAGES[ext]);
    return edit(entry);
  }

  async function edit(entry) {
    show(null);
    const path = join(current, entry.name);
    let body;
    try {
      body = await (await checked(await fetch(base + "/text" + query(path)))).json();
    } catch (error) {
      return show(error);
    }
    if (body.error === "too_large") return show(new Refused("too-large", path));
    if (body.error) return show(new Refused("binary", path));
    editing = path;
    get("fm-editor-name").textContent = path;
    editorState.textContent = "";
    editorDialog.showModal();
    ensureEditor();
    clearMarks();
    editor.setOption("lineSeparator", body.text.includes("\r\n") ? "\r\n" : null);
    editor.setOption("mode", entry.name.startsWith(".env") ? "shell" : MODES[extension(entry.name)] || null);
    editor.setOption("lineWrapping", get("fm-editor-wrap").checked);
    editor.setValue(body.text);
    editor.clearHistory();
    editor.markClean();
    editor.refresh();
    editor.focus();
    return undefined;
  }

  async function close() {
    if (!editor.isClean() && !window.confirm(text("discard"))) return;
    editorDialog.classList.remove("acp-full");
    editorDialog.close();
    get("fm-find-bar").hidden = true;
    await open(current);
  }

  function toggleFull() {
    editorDialog.classList.toggle("acp-full");
    editor.refresh();
  }

  // Find and replace over the text, without an add-on.
  let findFrom = 0;

  function matchAt(from) {
    const needle = get("fm-find-text").value;
    if (!needle) return -1;
    const haystack = editor.getValue();
    let at = haystack.toLowerCase().indexOf(needle.toLowerCase(), from);
    if (at < 0) at = haystack.toLowerCase().indexOf(needle.toLowerCase(), 0);
    return at;
  }

  function findNext() {
    const at = matchAt(findFrom);
    if (at < 0) return false;
    const needle = get("fm-find-text").value;
    editor.setSelection(editor.posFromIndex(at), editor.posFromIndex(at + needle.length));
    findFrom = at + needle.length;
    return true;
  }

  function replaceOne() {
    const needle = get("fm-find-text").value;
    if (editor.getSelection().toLowerCase() === needle.toLowerCase() && needle) {
      editor.replaceSelection(get("fm-replace-text").value);
      findFrom = editor.indexFromPos(editor.getCursor());
    }
    findNext();
  }

  function replaceAll() {
    const needle = get("fm-find-text").value;
    if (!needle) return;
    const replacement = get("fm-replace-text").value;
    const lower = editor.getValue().toLowerCase();
    const wanted = needle.toLowerCase();
    const starts = [];
    for (let at = lower.indexOf(wanted); at >= 0; at = lower.indexOf(wanted, at + wanted.length)) starts.push(at);
    editor.operation(() => {
      for (const at of starts.reverse()) {
        editor.replaceRange(replacement, editor.posFromIndex(at), editor.posFromIndex(at + needle.length));
      }
    });
  }

  function openFind(withReplace) {
    const bar = get("fm-find-bar");
    bar.hidden = false;
    const selection = editor.getSelection();
    if (selection && !selection.includes("\n")) get("fm-find-text").value = selection;
    findFrom = editor.indexFromPos(editor.getCursor());
    (withReplace ? get("fm-replace-text") : get("fm-find-text")).focus();
  }

  get("fm-find-next").addEventListener("click", findNext);
  get("fm-replace-one").addEventListener("click", replaceOne);
  get("fm-replace-all").addEventListener("click", replaceAll);
  get("fm-find-text").addEventListener("keydown", (event) => { if (event.key === "Enter") { event.preventDefault(); findNext(); } });
  get("fm-editor-find").addEventListener("click", () => openFind(false));
  get("fm-editor-full").addEventListener("click", toggleFull);
  get("fm-editor-check").addEventListener("click", checkSyntax);
  get("fm-editor-wrap").addEventListener("change", () => editor.setOption("lineWrapping", get("fm-editor-wrap").checked));
  get("fm-editor-goto").addEventListener("submit", (event) => {
    event.preventDefault();
    const line = parseInt(get("fm-editor-line").value, 10);
    if (line >= 1) { editor.setCursor({ line: Math.min(line, editor.lineCount()) - 1, ch: 0 }); editor.focus(); }
  });
  get("fm-editor-save").addEventListener("click", save);
  get("fm-editor-close").addEventListener("click", close);
  editorDialog.addEventListener("cancel", (event) => {
    event.preventDefault();
    close();
  });
  window.addEventListener("beforeunload", (event) => {
    if (editorDialog.open && editor && !editor.isClean()) event.preventDefault();
  });

  // ---- image preview

  const previewDialog = get("fm-preview");
  let previewUrl = null;

  async function preview(entry, type) {
    show(null);
    const path = join(current, entry.name);
    let bytes;
    try {
      bytes = await (await checked(await fetch(base + "/file" + query(path)))).arrayBuffer();
    } catch (error) {
      return show(error);
    }
    // The type is set here, not taken from the file: an SVG is only ever an
    // image, where it runs no script.
    if (previewUrl) URL.revokeObjectURL(previewUrl);
    previewUrl = URL.createObjectURL(new Blob([bytes], { type }));
    const img = get("fm-preview-img");
    img.onload = () => {
      get("fm-preview-info").textContent =
        `${text("dimensions")}: ${img.naturalWidth}×${img.naturalHeight} · ${size(bytes.byteLength)}`;
    };
    img.src = previewUrl;
    get("fm-preview-name").textContent = path;
    get("fm-preview-info").textContent = size(bytes.byteLength);
    previewDialog.showModal();
    return undefined;
  }

  get("fm-preview-close").addEventListener("click", () => {
    previewDialog.close();
    get("fm-preview-img").removeAttribute("src");
    if (previewUrl) URL.revokeObjectURL(previewUrl);
    previewUrl = null;
  });

  // ---- archive, extract, permissions

  const pad = (n) => String(n).padStart(2, "0");

  function archiveName(names, format) {
    if (names.length === 1) return names[0] + "." + format;
    const now = new Date();
    const stamp = `${now.getFullYear()}${pad(now.getMonth() + 1)}${pad(now.getDate())}-${pad(now.getHours())}${pad(now.getMinutes())}`;
    return `${current ? baseName(current) : "archive"}-${stamp}.${format}`;
  }

  // Makes every folder of `path`, as far as they are not there.
  async function makePath(path) {
    const parts = path.split("/").filter(Boolean);
    for (let depth = 1; depth <= parts.length; depth += 1) {
      try {
        await change({ kind: "mkdir", path: parts.slice(0, depth).join("/") });
      } catch (error) {
        if (error.code !== "exists") throw error;
      }
    }
  }

  const archiveDialog = get("fm-archive");

  async function doArchive() {
    const names = chosen().map((entry) => entry.name);
    const format = get("fm-archive-format");
    const name = get("fm-archive-name");
    format.value = "zip";
    name.value = archiveName(names, "zip");
    get("fm-archive-dest").value = current;
    // The default name follows the chosen format until it is edited.
    let edited = false;
    name.oninput = () => { edited = true; };
    format.onchange = () => {
      if (!edited) name.value = archiveName(names, format.value);
    };
    archiveDialog.returnValue = "cancel";
    archiveDialog.showModal();
    name.select();
    await closed(archiveDialog, () => null);
    if (archiveDialog.returnValue !== "ok") return;
    const file = name.value.trim();
    const dest = get("fm-archive-dest").value.trim().replace(/^\/+|\/+$/g, "");
    if (!isName(file)) return show(new Refused("invalid", text("bad-name")));
    const paths = names.map((entry) => join(current, entry));
    const action = (overwrite) => ({
      kind: "compress", paths, to: join(dest, file), format: format.value, overwrite,
    });
    await run(async () => {
      if (dest !== current) await makePath(dest);
      try {
        await change(action(false));
      } catch (error) {
        if (error.code !== "exists") throw error;
        if ((await ask(text("replace-archive"), { message: file })) === null) return;
        await change(action(true));
      }
    });
  }

  const extractDialog = get("fm-extract");

  async function doExtract() {
    const entry = chosen()[0];
    const path = join(current, entry.name);
    get("fm-extract-name").textContent = path;
    const folder = entry.name.replace(/\.(tar\.gz|tgz|zip|tar)$/i, "");
    get("fm-extract-folder").textContent = folder + "/";
    get("fm-extract-custom").value = current;
    extractDialog.returnValue = "cancel";
    extractDialog.showModal();
    await closed(extractDialog, () => null);
    if (extractDialog.returnValue !== "ok") return;
    const where = extractDialog.querySelector("input[name=where]:checked").value;
    const overwrite = get("fm-extract-overwrite").value === "overwrite";
    let target = current;
    if (where === "named") target = join(current, folder);
    if (where === "custom") target = get("fm-extract-custom").value.trim().replace(/^\/+|\/+$/g, "");
    const report = await run(async () => {
      if (target !== current) await makePath(target);
      return change({ kind: "extract", path, to: target, overwrite });
    });
    if (report) {
      notify(`${text("extracted")}: ${report.files} ${text("files")}, ${size(report.bytes)}` +
        (report.skipped ? ` · ${report.skipped} ${text("skipped")}` : ""));
    }
  }

  const chmodDialog = get("fm-chmod");
  const bits = [...chmodDialog.querySelectorAll("[data-bit]")];
  const octalInput = get("fm-chmod-octal");

  const readBits = () => bits.reduce((sum, box) => sum + (box.checked ? Number(box.dataset.bit) : 0), 0);
  function writeBits(value) {
    bits.forEach((box) => { box.checked = Boolean(value & Number(box.dataset.bit)); });
    octalInput.value = octal(value);
  }
  bits.forEach((box) => box.addEventListener("change", () => { octalInput.value = octal(readBits()); }));
  octalInput.addEventListener("input", () => {
    if (/^[0-7]{3}$/.test(octalInput.value)) writeBits(parseInt(octalInput.value, 8));
  });
  get("fm-chmod-files").addEventListener("click", () => { writeBits(0o644); get("fm-chmod-scope").value = "files"; get("fm-chmod-recursive").checked = true; });
  get("fm-chmod-dirs").addEventListener("click", () => { writeBits(0o755); get("fm-chmod-scope").value = "dirs"; get("fm-chmod-recursive").checked = true; });

  async function doChmod() {
    const picked = chosen();
    get("fm-chmod-names").textContent = picked.map((entry) => entry.name).join(", ");
    writeBits(picked[0].mode);
    const folderPicked = picked.some((entry) => entry.kind === "directory");
    get("fm-chmod-tree").hidden = !folderPicked;
    get("fm-chmod-recursive").checked = false;
    get("fm-chmod-scope").value = "both";
    chmodDialog.returnValue = "cancel";
    chmodDialog.showModal();
    await closed(chmodDialog, () => null);
    if (chmodDialog.returnValue !== "ok") return;
    if (!/^[0-7]{3}$/.test(octalInput.value)) return show(new Refused("invalid", text("mode")));
    const mode = parseInt(octalInput.value, 8);
    const recursive = folderPicked && get("fm-chmod-recursive").checked;
    const scope = get("fm-chmod-scope").value;
    await run(async () => {
      for (const entry of picked) {
        await change({ kind: "chmod", path: join(current, entry.name), mode, recursive: recursive && entry.kind === "directory", scope });
      }
    });
  }

  // ---- clipboard

  function uniqueName(name, taken) {
    if (!taken.has(name)) return name;
    const dot = name.lastIndexOf(".");
    const [stem, ext] = dot > 0 ? [name.slice(0, dot), name.slice(dot)] : [name, ""];
    for (let n = 1; ; n += 1) {
      const candidate = `${stem} ${text("copy").toLowerCase()}${n > 1 ? " " + n : ""}${ext}`;
      if (!taken.has(candidate)) return candidate;
    }
  }

  async function paste() {
    if (!clipboard) return;
    const taken = new Set(entries.map((entry) => entry.name));
    const board = clipboard;
    await run(async () => {
      for (const name of board.names) {
        const from = join(board.dir, name);
        if (board.cut) {
          if (board.dir === current) continue;
          const to = join(current, uniqueName(name, taken));
          await change({ kind: "rename", from, to });
        } else {
          const target = uniqueName(name, taken);
          taken.add(target);
          await change({ kind: "copy", from, to: join(current, target) });
        }
      }
      if (board.cut) clipboard = null;
    });
    folders.clear();
  }

  // ---- toolbar

  // The import assistant downloads on the server; the form posts through htmx.
  const importer = get("fm-import");
  get("fm-import-cancel").addEventListener("click", () => importer.close());
  get("fm-import-form").addEventListener("submit", () => importer.close());
  let fetching = false;
  document.addEventListener("htmx:afterSettle", () => {
    const now = root.querySelector("[data-fetch-running]") !== null;
    if (fetching && !now) actions.refresh();
    fetching = now;
  });

  const actions = {
    import: () => {
      const folder = get("fm-import-folder");
      folder.value = current || folder.defaultValue;
      importer.showModal();
    },
    up: () => open(parent(current)),
    refresh: () => {
      folders.clear();
      return open(current);
    },
    upload: () => picker.click(),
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
    duplicate: async () => {
      const name = chosen()[0].name;
      const target = uniqueName(name, new Set(entries.map((entry) => entry.name)));
      await run(() => change({ kind: "copy", from: join(current, name), to: join(current, target) }));
    },
    copy: () => {
      clipboard = { cut: false, dir: current, names: chosen().map((entry) => entry.name) };
      notify(`${clipboard.names.length} ${text("selected")}: ${text("copy")}`);
      updateToolbar();
    },
    cut: () => {
      clipboard = { cut: true, dir: current, names: chosen().map((entry) => entry.name) };
      notify(`${clipboard.names.length} ${text("selected")}: ${text("cut")}`);
      updateToolbar();
    },
    paste,
    "copy-path": async () => {
      const value = "/" + join(current, chosen()[0].name);
      try {
        await navigator.clipboard.writeText(value);
        notify(text("copied") + ": " + value);
      } catch (_) {
        notify(value);
      }
    },
    "copy-dir": async () => {
      const value = get("fm-copy-dir").dataset.value;
      try {
        await navigator.clipboard.writeText(value);
        notify(text("copied") + ": " + value);
      } catch (_) {
        notify(value);
      }
    },
    chmod: doChmod,
    archive: doArchive,
    extract: doExtract,
    repair: async () => {
      const picked = chosen();
      const message = text("repair-hint") + "\n" + picked.map((entry) => entry.name).join(", ");
      if ((await ask(text("repair"), { message })) === null) return;
      const report = await run(async () => {
        let changed = 0;
        let skipped = 0;
        for (const entry of picked) {
          const done = await change({
            kind: "repair", paths: [join(current, entry.name)], recursive: entry.kind === "directory",
          });
          changed += done.changed;
          skipped += done.skipped;
        }
        return { changed, skipped };
      });
      if (report) notify(`${text("repaired")}: ${report.changed} ${text("changed")}, ${report.skipped} ${text("skipped")}`);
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
    if (all.checked) shown().forEach((entry) => selected.add(entry.name));
    else selected.clear();
    updateToolbar();
  });

  root.querySelectorAll("[data-sort]").forEach((button) => {
    button.addEventListener("click", () => {
      sortDown = sortBy === button.dataset.sort ? !sortDown : false;
      sortBy = button.dataset.sort;
      draw();
    });
  });

  get("fm-filter").addEventListener("input", draw);
  get("fm-hidden").addEventListener("change", draw);

  get("fm-goto").addEventListener("submit", (event) => {
    event.preventDefault();
    const wanted = get("fm-goto-input").value.trim().replace(/^\/+|\/+$/g, "");
    if (wanted.split("/").some((part) => part === ".." || part === ".")) return show(new Refused("invalid", wanted));
    return open(wanted);
  });

  get("fm-search").addEventListener("submit", async (event) => {
    event.preventDefault();
    const q = get("fm-search-q").value.trim();
    if (!q) { results = null; return open(current); }
    show(null);
    try {
      const url = base + "/search" + query(current) + "&q=" + encodeURIComponent(q) +
        (get("fm-search-content").checked ? "&content=true" : "");
      results = await (await checked(await fetch(url))).json();
      draw();
    } catch (error) {
      show(error);
    }
    return undefined;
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
    return upload(items);
  });

  // F2 renames, Delete deletes, Ctrl+A selects all; not while typing.
  document.addEventListener("keydown", (event) => {
    const target = event.target;
    if (target.closest("input, textarea, select, .CodeMirror") || document.querySelector("dialog[open]")) return;
    if (!root.contains(target) && target !== document.body) return;
    const some = chosen().length > 0 && !results;
    if (event.key === "F2" && chosen().length === 1) { event.preventDefault(); actions.rename(); }
    else if (event.key === "Delete" && some) { event.preventDefault(); actions.delete(); }
    else if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "a") {
      event.preventDefault();
      shown().forEach((entry) => selected.add(entry.name));
      updateToolbar();
    } else if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "c" && some) { actions.copy(); }
    else if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "x" && some) { actions.cut(); }
    else if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "v" && clipboard) { actions.paste(); }
  });

  // Start where the address says, else in the folder of the site's pages.
  (async () => {
    const wanted = window.location.hash.slice(1);
    let start = "htdocs";
    try {
      start = wanted ? decodeURIComponent(wanted) : start;
    } catch (_) {
      // A broken address starts at the usual place.
    }
    await open(start);
  })();

})();
