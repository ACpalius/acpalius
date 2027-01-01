// One dialog asks before anything that cannot be taken back. A button says so
// with data-confirm; with data-expect the text has to be typed first. The
// server checks the typed value again, so this only guards against a slip.
document.addEventListener("alpine:init", () => {
  window.Alpine.data("confirmDialog", () => ({
    title: "",
    message: "",
    expected: "",
    typed: "",
    form: null,
    button: null,
    init() {
      const dialog = this.$el;
      document.addEventListener("submit", (event) => {
        const button = event.submitter;
        // The question may sit on the button or on its form.
        const message = button?.dataset.confirm || event.target.dataset.confirm;
        if (!button || !message || button.dataset.confirmed) return;
        event.preventDefault();
        this.form = event.target;
        this.button = button;
        // The OK button is never left without a word.
        this.title = button.dataset.title || button.textContent.trim();
        this.message = message;
        this.expected = button.dataset.expect || "";
        this.typed = "";
        dialog.querySelector("input").value = "";
        dialog.showModal();
      });
    },
    update(event) {
      this.typed = event.target.value.trim();
    },
    get needsText() {
      return this.expected !== "";
    },
    get blocked() {
      return this.needsText && this.typed !== this.expected;
    },
    cancel() {
      this.$root.close();
    },
    accept() {
      if (this.blocked) return;
      const field = this.form.querySelector("input[name=confirm]");
      if (field) field.value = this.typed;
      this.$root.close();
      this.button.dataset.confirmed = "1";
      this.form.requestSubmit(this.button);
      delete this.button.dataset.confirmed;
    },
  }));
});

// Letters and digits that are not mistaken for one another, and a few signs.
const ALPHABET = "ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnpqrstuvwxyz23456789!@#%^*-_=+";

function strongPassword(length = 24) {
  // Bytes above the last whole multiple are dropped, so every sign is as
  // likely as the others.
  const limit = 256 - (256 % ALPHABET.length);
  const byte = new Uint8Array(1);
  let password = "";
  while (password.length < length) {
    window.crypto.getRandomValues(byte);
    if (byte[0] < limit) password += ALPHABET[byte[0] % ALPHABET.length];
  }
  return password;
}

document.addEventListener("click", (event) => {
  const generate = event.target.closest("[data-generate]");
  if (generate) {
    const password = strongPassword();
    for (const id of [generate.dataset.generate, generate.dataset.also]) {
      const field = id && document.getElementById(id);
      if (!field) continue;
      field.value = password;
      // Shown, so it can be written down or copied.
      field.type = "text";
    }
    return;
  }
  const copy = event.target.closest("[data-copy]");
  if (copy && window.navigator.clipboard) {
    window.navigator.clipboard.writeText(copy.dataset.copy).then(() => {
      copy.dataset.state = "copied";
      window.setTimeout(() => delete copy.dataset.state, 1500);
    }, () => {
      // Refused by the browser; the value stays selectable.
    });
  }
});

// The footer's language list; the header has plain links to the same place.
document.addEventListener("change", (event) => {
  const list = event.target.closest("[data-language]");
  if (list) window.location.assign("/lang/" + list.value);
});

document.addEventListener("DOMContentLoaded", () => {
  const root = document.querySelector("[data-site-list]");
  if (!root) return;

  const rows = [...root.querySelectorAll("[data-site-row]")];
  const search = root.querySelector('[data-site-filter="search"]');
  const user = root.querySelector('[data-site-filter="user"]');
  const status = root.querySelector('[data-site-filter="status"]');
  const framework = root.querySelector('[data-site-filter="framework"]');
  const pageSize = root.querySelector("[data-site-page-size]");
  const empty = root.querySelector("[data-site-no-results]");
  const from = root.querySelector("[data-site-from]");
  const to = root.querySelector("[data-site-to]");
  const total = root.querySelector("[data-site-total]");
  const pageLabel = root.querySelector("[data-site-page]");
  const previous = root.querySelector("[data-site-prev]");
  const next = root.querySelector("[data-site-next]");
  let page = 1;

  const normalize = (value) => value.trim().toLowerCase();
  const selected = (control) => normalize(control ? control.value : "");

  function update() {
    const query = selected(search);
    const selectedUser = selected(user);
    const selectedStatus = selected(status);
    const selectedFramework = selected(framework);
    const filtered = rows.filter((row) => {
      const users = normalize(row.dataset.user || "").split(/\s+/);
      return (!query || normalize(row.dataset.search || "").includes(query))
        && (!selectedUser
          || (selectedUser === "__unassigned__"
            ? !normalize(row.dataset.user || "")
            : users.includes(selectedUser)))
        && (!selectedStatus || row.dataset.status === selectedStatus)
        && (!selectedFramework || row.dataset.framework === selectedFramework);
    });

    const size = Number.parseInt(pageSize.value, 10);
    const pageCount = Math.max(1, Math.ceil(filtered.length / size));
    page = Math.min(page, pageCount);
    const start = (page - 1) * size;
    const end = Math.min(start + size, filtered.length);
    const visible = new Set(filtered.slice(start, end));

    rows.forEach((row) => {
      row.hidden = !visible.has(row);
    });
    empty.hidden = filtered.length !== 0;
    from.textContent = filtered.length ? String(start + 1) : "0";
    to.textContent = String(end);
    total.textContent = String(filtered.length);
    pageLabel.textContent = `${page} / ${pageCount}`;
    previous.disabled = page <= 1;
    next.disabled = page >= pageCount;
  }

  root.addEventListener("input", (event) => {
    if (event.target === search) {
      page = 1;
      update();
    }
  });
  root.addEventListener("change", (event) => {
    if ([user, status, framework, pageSize].includes(event.target)) {
      page = 1;
      update();
    }
  });
  root.querySelector("[data-site-reset]").addEventListener("click", () => {
    [search, user, status, framework].forEach((control) => {
      if (control) control.value = "";
    });
    page = 1;
    update();
    search.focus();
  });
  previous.addEventListener("click", () => {
    page -= 1;
    update();
  });
  next.addEventListener("click", () => {
    page += 1;
    update();
  });
  update();
});

// The "edit access" dialog is filled from the button that opened it; the
// delete dialog after it acts on the same account.
document.addEventListener("ui:modal-show", (event) => {
  const dialog = event.target;
  const button = event.detail.relatedTarget;
  if (!button) return;
  if (dialog.id === "modal-edit-user") {
    const { userId, username, role, maxSites, sites } = button.dataset;
    const assigned = (sites || "").split(",").filter(Boolean);
    document.getElementById("edit-user-title").textContent = username;
    document.getElementById("edit-user-form").action = `/admin/users/${userId}/access`;
    document.getElementById("eu-role").value = role;
    document.getElementById("eu-max-sites").value = maxSites;
    const picker = dialog.querySelector("[data-site-picker]");
    picker.pickerClear();
    for (const entry of assigned) {
      const [id, ...name] = entry.split(":");
      picker.pickerAdd(id, name.join(":"));
    }
    for (const id of ["eu-new-password", "eu-proof-password", "eu-proof-code"]) {
      document.getElementById(id).value = "";
    }
    const remove = document.getElementById("btn-delete-user");
    remove.dataset.userId = userId;
    remove.dataset.username = username;
  }
  if (dialog.id === "modal-delete-user") {
    const { userId, username } = button.dataset;
    document.getElementById("delete-user-form").action = `/admin/users/${userId}/delete`;
    document.getElementById("delete-user-name").textContent = username;
    dialog.querySelectorAll("input[type=password], input[name=code]").forEach((input) => {
      input.value = "";
    });
  }
});

// A new site's user name follows the domain until somebody types their own.
document.addEventListener("input", (event) => {
  if (event.target.id === "new-site-user") {
    // Emptied again: it follows the domain once more.
    event.target.dataset.edited = event.target.value ? "1" : "";
    return;
  }
  if (event.target.id !== "new-site-domain") return;
  const user = document.getElementById("new-site-user");
  if (!user || user.dataset.edited) return;
  const name = event.target.value
    .toLowerCase()
    .replace(/^www\./, "")
    .split(".")[0]
    .replace(/-/g, "_")
    .replace(/[^a-z0-9_]/g, "")
    .slice(0, 32);
  user.value = /^[a-z][a-z0-9_]+$/.test(name) ? name : "";
});

// Site picker: the server finds sites by a part of the domain while somebody
// types; the chosen ones travel as hidden `site_<id>` fields. Texts are set
// with textContent, never as HTML.
(() => {
  function setup(root) {
    const input = root.querySelector("[data-picker-input]");
    const list = root.querySelector("[data-picker-list]");
    const chosen = root.querySelector("[data-picker-chosen]");
    let timer = 0;
    let asked = 0;

    const has = (id) => chosen.querySelector(`input[name="site_${id}"]`) !== null;
    const options = () => [...list.querySelectorAll('[role="option"]')];

    function close() {
      list.hidden = true;
      input.setAttribute("aria-expanded", "false");
    }

    function add(id, domain) {
      if (has(id)) return;
      const chip = document.createElement("span");
      chip.className = "acp-picker-chip";
      const name = document.createElement("span");
      name.textContent = domain;
      const remove = document.createElement("button");
      remove.type = "button";
      remove.textContent = "×";
      remove.setAttribute("aria-label", `${root.dataset.remove}: ${domain}`);
      remove.addEventListener("click", () => chip.remove());
      const field = document.createElement("input");
      field.type = "hidden";
      field.name = `site_${id}`;
      field.value = "on";
      chip.append(name, remove, field);
      chosen.append(chip);
    }

    function show(found) {
      list.replaceChildren();
      const fresh = found.filter((site) => !has(site.id));
      if (fresh.length === 0) {
        const note = document.createElement("div");
        note.className = "acp-picker-note";
        note.textContent = root.dataset.none;
        list.append(note);
      }
      for (const site of fresh) {
        const option = document.createElement("button");
        option.type = "button";
        option.setAttribute("role", "option");
        option.textContent = site.domain;
        option.addEventListener("click", () => {
          add(site.id, site.domain);
          input.value = "";
          close();
          input.focus();
        });
        list.append(option);
      }
      list.hidden = false;
      input.setAttribute("aria-expanded", "true");
    }

    async function search() {
      const text = input.value.trim();
      if (!text) return close();
      const mine = ++asked;
      try {
        const reply = await fetch(`${root.dataset.url}?q=${encodeURIComponent(text)}`, {
          headers: { Accept: "application/json" },
          credentials: "same-origin",
        });
        if (!reply.ok || mine !== asked) return;
        show(await reply.json());
      } catch {
        close();
      }
    }

    input.addEventListener("input", () => {
      clearTimeout(timer);
      timer = setTimeout(search, 250);
    });
    input.addEventListener("keydown", (event) => {
      const all = options();
      const at = all.findIndex((option) => option.getAttribute("aria-selected") === "true");
      if (event.key === "Escape") return close();
      if (event.key === "Enter") {
        event.preventDefault();
        (all[at] || all[0])?.click();
        return;
      }
      if (event.key === "ArrowDown" || event.key === "ArrowUp") {
        event.preventDefault();
        if (all.length === 0) return;
        const next = (at + (event.key === "ArrowDown" ? 1 : -1) + all.length) % all.length;
        all.forEach((option, i) => option.setAttribute("aria-selected", String(i === next)));
        all[next].scrollIntoView({ block: "nearest" });
      }
    });
    document.addEventListener("click", (event) => {
      if (!root.contains(event.target)) close();
    });

    root.pickerAdd = add;
    root.pickerClear = () => {
      chosen.replaceChildren();
      input.value = "";
      close();
    };
  }

  document.querySelectorAll("[data-site-picker]").forEach(setup);
})();

// The users list narrows as somebody types or picks.
document.addEventListener("DOMContentLoaded", () => {
  const root = document.querySelector("[data-user-list]");
  if (!root) return;
  const search = root.querySelector('[data-user-filter="search"]');
  const role = root.querySelector('[data-user-filter="role"]');
  const twoFactor = root.querySelector('[data-user-filter="two_factor"]');
  const rows = [...root.querySelectorAll("[data-user-row]")];
  const empty = root.querySelector("[data-user-empty]");
  const count = root.querySelector("[data-user-count]");

  function update() {
    const text = search.value.trim().toLowerCase();
    let shown = 0;
    for (const row of rows) {
      const match =
        row.dataset.search.includes(text) &&
        (!role.value || row.dataset.role === role.value) &&
        (!twoFactor.value || row.dataset.twoFactor === twoFactor.value);
      row.hidden = !match;
      if (match) shown += 1;
    }
    empty.hidden = shown !== 0;
    count.textContent = `${shown} / ${rows.length}`;
  }

  root.addEventListener("input", (event) => {
    if (event.target === search) update();
  });
  root.addEventListener("change", (event) => {
    if (event.target === role || event.target === twoFactor) update();
  });
  root.querySelector("[data-user-reset]").addEventListener("click", () => {
    [search, role, twoFactor].forEach((control) => {
      control.value = "";
    });
    update();
    search.focus();
  });
  update();
});

// Passkeys. A browser offers them over HTTPS or on localhost only, so the
// forms stay hidden elsewhere.
document.addEventListener("DOMContentLoaded", () => {
  if (!window.PublicKeyCredential) return;
  const fromHex = (hex) => Uint8Array.from(hex.match(/../g), (byte) => parseInt(byte, 16));
  const fromText = (text) =>
    Uint8Array.from(atob(text.replace(/-/g, "+").replace(/_/g, "/")), (c) => c.charCodeAt(0));
  const toText = (buffer) =>
    btoa(String.fromCharCode(...new Uint8Array(buffer)))
      .replace(/\+/g, "-")
      .replace(/\//g, "_")
      .replace(/=+$/, "");

  document.querySelectorAll("[data-passkey-unavailable]").forEach((note) => (note.hidden = true));
  document.querySelectorAll("form[data-passkey]").forEach((form) => {
    form.hidden = false;
    form.addEventListener("submit", async (event) => {
      event.preventDefault();
      const challenge = fromHex(form.dataset.challenge);
      const set = (name, value) => (form.elements[name].value = value);
      try {
        if (form.dataset.passkey === "register") {
          const name = form.dataset.user;
          const made = await navigator.credentials.create({
            publicKey: {
              challenge,
              rp: { name: "ACpalius" },
              user: { id: new TextEncoder().encode(name), name, displayName: name },
              pubKeyCredParams: [
                { type: "public-key", alg: -7 },
                { type: "public-key", alg: -257 },
              ],
              authenticatorSelection: { residentKey: "required", userVerification: "required" },
            },
          });
          set("credential_id", toText(fromText(made.id)));
          set("client_data", toText(made.response.clientDataJSON));
          set("auth_data", toText(made.response.getAuthenticatorData()));
          set("public_key", toText(made.response.getPublicKey()));
        } else {
          const got = await navigator.credentials.get({
            publicKey: { challenge, userVerification: "required" },
          });
          set("credential_id", got.id);
          set("client_data", toText(got.response.clientDataJSON));
          set("auth_data", toText(got.response.authenticatorData));
          set("signature", toText(got.response.signature));
        }
        form.submit();
      } catch {
        // Cancelled or refused by the device: nothing is sent.
      }
    });
  });
});

// Ctrl+K (or ⌘K) goes to the search box.
document.addEventListener("keydown", (event) => {
  if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "k") {
    const box = document.getElementById("app-search-input");
    if (!box) return;
    event.preventDefault();
    box.focus();
    box.select();
  }
});

// A bar that says whose account this is while somebody looks through it.
document.addEventListener("DOMContentLoaded", () => {
  const name = document.cookie.match(/(?:^|; )acp_as=([^;]+)/);
  if (!name) return;
  const bar = document.createElement("div");
  bar.className = "alert alert-warning m-0 text-center";
  bar.textContent =
    document.documentElement.lang === "tr"
      ? `${name[1]} hesabındasınız. Çıkış yapınca kendi hesabınıza dönersiniz.`
      : `You are in the account of ${name[1]}. Log out to return to yours.`;
  document.body.prepend(bar);
});
