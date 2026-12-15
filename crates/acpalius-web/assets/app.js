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
        if (!button || !button.dataset.confirm || button.dataset.confirmed) return;
        event.preventDefault();
        this.form = event.target;
        this.button = button;
        this.title = button.dataset.title;
        this.message = button.dataset.confirm;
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
document.addEventListener("show.bs.modal", (event) => {
  const dialog = event.target;
  const button = event.relatedTarget;
  if (!button) return;
  if (dialog.id === "modal-edit-user") {
    const { userId, username, role, maxSites, sites } = button.dataset;
    const assigned = (sites || "").split(",").filter(Boolean);
    document.getElementById("edit-user-title").textContent = username;
    document.getElementById("edit-user-form").action = `/admin/users/${userId}/access`;
    document.getElementById("eu-role").value = role;
    document.getElementById("eu-max-sites").value = maxSites;
    dialog.querySelectorAll(".eu-site-cb").forEach((box) => {
      box.checked = assigned.includes(box.dataset.siteId);
    });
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
    event.target.dataset.edited = "1";
    return;
  }
  if (event.target.id !== "new-site-domain") return;
  const user = document.getElementById("new-site-user");
  if (!user || user.dataset.edited) return;
  const name = event.target.value
    .split(".")[0]
    .toLowerCase()
    .replace(/-/g, "_")
    .replace(/[^a-z0-9_]/g, "")
    .slice(0, 32);
  user.value = /^[a-z][a-z0-9_]+$/.test(name) ? name : "";
});
