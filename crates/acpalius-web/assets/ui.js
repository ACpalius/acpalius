// Small interactions without a framework: dialogs shaped as `.modal`, the
// drawers of narrow screens, pill tabs and the user menu. Everything is wired
// from data attributes, so a template needs no script of its own.
(() => {
  "use strict";

  const open = (modal, trigger) => {
    modal.classList.add("show");
    document.body.classList.add("modal-open");
    modal.dispatchEvent(new CustomEvent("ui:modal-show", { bubbles: true, detail: { relatedTarget: trigger || null } }));
    const field = modal.querySelector("input:not([type=hidden]), select, textarea");
    if (field) field.focus();
  };

  const close = (modal) => {
    modal.classList.remove("show");
    if (!document.querySelector(".modal.show")) document.body.classList.remove("modal-open");
  };

  // A dialog that opens by itself when the page loads.
  // A card's "?" moves next to the nearest title before it.
  const placeHelp = () => {
    document.querySelectorAll(".card .acp-cardhelp, .modal-body .acp-cardhelp").forEach((help) => {
      let title = null;
      for (let node = help.previousElementSibling; node && !title; node = node.previousElementSibling) {
        title = node.matches(".card-title") ? node : node.querySelector(".card-title");
      }
      // Never a title inside a dialog the "?" is not in (its own, among others).
      title ??= [...(help.closest(".card, .modal-content")?.querySelectorAll(".card-title, .modal-title") ?? [])]
        .find((found) => found.closest(".modal") === help.closest(".modal"));
      if (!title) return;
      help.classList.replace("acp-cardhelp", "acp-titlehelp");
      title.append(help);
    });
  };
  document.addEventListener("DOMContentLoaded", placeHelp);
  document.addEventListener("htmx:afterSettle", placeHelp);
  const autoshow = () => document.querySelectorAll("[data-ui-autoshow]").forEach((modal) => open(modal));
  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", autoshow);
  else autoshow();

  const target = (button) => {
    const selector = button.dataset.uiTarget;
    return selector ? document.querySelector(selector) : null;
  };

  document.addEventListener("click", (event) => {
    const source = event.target instanceof Element ? event.target : null;
    if (!source) return;

    const toggle = source.closest("[data-ui-toggle]");
    if (toggle) {
      const kind = toggle.dataset.uiToggle;
      const pane = target(toggle);
      if (kind === "modal" && pane) {
        // A modal opened from another one replaces it.
        document.querySelectorAll(".modal.show").forEach(close);
        open(pane, toggle);
      } else if (kind === "drawer" && pane) {
        pane.classList.toggle("open");
        toggle.setAttribute("aria-expanded", String(pane.classList.contains("open")));
      } else if (kind === "pill" && pane) {
        const bar = toggle.closest(".nav");
        bar.querySelectorAll(".nav-link").forEach((tab) => {
          tab.classList.remove("active");
          tab.setAttribute("aria-selected", "false");
          const other = target(tab);
          if (other) other.classList.remove("active", "show");
        });
        toggle.classList.add("active");
        toggle.setAttribute("aria-selected", "true");
        pane.classList.add("active", "show");
      }
      return;
    }

    const dismiss = source.closest("[data-ui-dismiss]");
    if (dismiss) {
      const modal = dismiss.closest(".modal");
      if (modal) close(modal);
      return;
    }

    // A click on the curtain around a modal closes it.
    if (source.classList.contains("modal") && source.classList.contains("show")) {
      close(source);
      return;
    }

    // The drawers and the user menu close on a click outside them.
    document.querySelectorAll(".app-nav.open, .app-sidebar.open").forEach((drawer) => {
      if (!drawer.contains(source)) drawer.classList.remove("open");
    });
    document.querySelectorAll("details.app-user[open]").forEach((menu) => {
      if (!menu.contains(source)) menu.removeAttribute("open");
    });
  });

  document.addEventListener("keydown", (event) => {
    if (event.key !== "Escape") return;
    document.querySelectorAll(".modal.show").forEach(close);
    document.querySelectorAll("details.app-user[open]").forEach((menu) => menu.removeAttribute("open"));
  });
  // Outcomes of an action (`.alert[role]`) and a finished background task
  // appear at the top right, close with the x and go away by themselves.
  const SHOWN_MS = { alert: 9000, task: 12000 };
  const closeLabel = () => ((document.documentElement.lang || "").startsWith("tr") ? "Kapat" : "Close");

  const dismissToast = (toast) => {
    toast.classList.add("leaving");
    setTimeout(() => toast.remove(), 200);
  };

  const toast = (element, kind) => {
    let stack = document.querySelector(".acp-toasts");
    if (!stack) {
      stack = document.createElement("div");
      stack.className = "acp-toasts";
      stack.setAttribute("aria-live", "polite");
      document.body.appendChild(stack);
    }
    element.classList.add("acp-toast");
    element.removeAttribute("hx-get");
    element.removeAttribute("hx-trigger");
    const button = document.createElement("button");
    button.type = "button";
    button.className = "btn-close acp-toast-close";
    button.setAttribute("aria-label", closeLabel());
    button.addEventListener("click", () => dismissToast(element));
    element.prepend(button);
    stack.appendChild(element);
    // An error stays a little longer; hovering holds every one.
    let timer = setTimeout(() => dismissToast(element), SHOWN_MS[kind]);
    element.addEventListener("mouseenter", () => clearTimeout(timer));
    element.addEventListener("mouseleave", () => {
      timer = setTimeout(() => dismissToast(element), 4000);
    });
  };

  const collect = () => {
    document.querySelectorAll(".alert[role]:not([hidden]):not(.acp-toast)").forEach((alert) => {
      if (!alert.closest(".modal")) toast(alert, "alert");
    });
    document.querySelectorAll('.acp-task[data-state="done"]:not(.acp-toast), .acp-task[data-state="failed"]:not(.acp-toast)').forEach((task) => toast(task, "task"));
  };

  document.addEventListener("DOMContentLoaded", () => {
    collect();
    // The result is shown once: a reload does not bring it back.
    const url = new URL(location.href);
    if (url.searchParams.has("error") || url.searchParams.has("done")) {
      url.searchParams.delete("error");
      url.searchParams.delete("done");
      history.replaceState(null, "", url.pathname + url.search + url.hash);
    }
  });
  document.addEventListener("htmx:afterSettle", collect);
})();

// Password strength: a percentage from length and the kinds of characters,
// shown beside the field. It never blocks anything; the person decides.
(() => {
  "use strict";
  const pct = (text) => {
    if (!text) return 0;
    let pool = 0;
    if (/[a-z]/.test(text)) pool += 26;
    if (/[A-Z]/.test(text)) pool += 26;
    if (/[0-9]/.test(text)) pool += 10;
    if (/[^A-Za-z0-9]/.test(text)) pool += 33;
    // Repeated characters add little: count the distinct ones twice as much.
    const spread = new Set(text).size;
    const bits = Math.min(text.length, spread * 2) * Math.log2(pool || 1);
    return Math.min(100, Math.round((bits / 70) * 100));
  };
  document.addEventListener("input", (event) => {
    const field = event.target;
    if (!(field instanceof HTMLInputElement) || !field.dataset.strength) return;
    const meter = document.getElementById(field.dataset.strength);
    if (!meter) return;
    const value = pct(field.value);
    const level = value === 0 ? 0 : value < 35 ? 1 : value < 60 ? 2 : value < 85 ? 3 : 4;
    const labels = (meter.dataset.labels || "").split("|");
    meter.dataset.level = String(level);
    meter.querySelector(".acp-strength-bar").style.width = `${value}%`;
    meter.querySelector(".acp-strength-label").textContent = value ? `${value}% ${labels[level - 1] || ""}` : "";
  });
})();

// The search box closes its list on Escape or when something else is used.
(() => {
  "use strict";
  const clear = (form) => {
    const list = form.querySelector(".app-search-results");
    if (list) list.replaceChildren();
  };
  document.addEventListener("keydown", (event) => {
    if (event.key !== "Escape") return;
    document.querySelectorAll("[data-search]").forEach(clear);
  });
  document.addEventListener("click", (event) => {
    const inside = event.target instanceof Element ? event.target.closest("[data-search]") : null;
    document.querySelectorAll("[data-search]").forEach((form) => {
      if (form !== inside) clear(form);
    });
  });
})();

// A form that has a site type shows only the fields that type uses.
(() => {
  "use strict";
  const apply = (select) => {
    const form = select.form;
    if (!form) return;
    form.querySelectorAll("[data-for]").forEach((field) => {
      const shown = field.dataset.for.split(" ").includes(select.value);
      field.hidden = !shown;
      field.querySelectorAll("input, select").forEach((input) => {
        input.disabled = !shown;
      });
    });
  };
  document.addEventListener("change", (event) => {
    if (event.target instanceof HTMLSelectElement && event.target.hasAttribute("data-kind")) {
      apply(event.target);
    }
  });
  document.querySelectorAll("select[data-kind]").forEach(apply);
  // A form that htmx puts on the page later.
  document.addEventListener("htmx:afterSettle", () => {
    document.querySelectorAll("select[data-kind]").forEach(apply);
  });
})();

// The panel's policy allows no style written into a page, so a bar says how
// full it is in data-pct and the width is set here, which the policy allows.
(() => {
  "use strict";
  const fill = (root) => {
    root.querySelectorAll("[data-pct]").forEach((bar) => {
      const value = Number.parseFloat(bar.dataset.pct);
      bar.style.width = `${Number.isFinite(value) ? Math.min(100, Math.max(0, value)) : 0}%`;
    });
  };
  document.addEventListener("DOMContentLoaded", () => fill(document));
  document.addEventListener("htmx:afterSettle", (event) => fill(event.target || document));
})();

// Enter in the search box opens the first result instead of doing nothing.
(() => {
  "use strict";
  document.addEventListener("keydown", (event) => {
    if (event.key !== "Enter") return;
    const input = event.target;
    if (!(input instanceof HTMLInputElement) || !input.closest("[data-search]")) return;
    const first = input.closest("[data-search]").querySelector(".app-search-results a[href]");
    if (!first) return;
    event.preventDefault();
    window.location.assign(first.getAttribute("href"));
  });
})();

// Times the server writes as 2026-12-21T11:22:19Z are shown in the browser's own
// time zone, the one the charts and the file manager already use, and read as
// 2026-12-21 14:22:19. Logs and command output are left as they are.
(() => {
  "use strict";
  const stamp = /\b(\d{4})-(\d\d)-(\d\d)T(\d\d):(\d\d):(\d\d)(?:\.\d+)?Z\b/g;
  const pad = (n) => String(n).padStart(2, "0");
  const local = (_, y, mo, d, h, mi, s) => {
    const at = new Date(Date.UTC(+y, +mo - 1, +d, +h, +mi, +s));
    return `${at.getFullYear()}-${pad(at.getMonth() + 1)}-${pad(at.getDate())} ${pad(at.getHours())}:${pad(at.getMinutes())}:${pad(at.getSeconds())}`;
  };
  const convert = (root) => {
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT, {
      acceptNode: (node) => {
        const parent = node.parentElement;
        if (!parent || parent.closest("pre, code, textarea, script, style, .acp-keep-time")) {
          return NodeFilter.FILTER_REJECT;
        }
        stamp.lastIndex = 0;
        return stamp.test(node.nodeValue) ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_REJECT;
      },
    });
    const found = [];
    while (walker.nextNode()) found.push(walker.currentNode);
    found.forEach((node) => {
      node.nodeValue = node.nodeValue.replace(stamp, local);
    });
  };
  const run = (root) => convert(root instanceof Element ? root : document.body);
  document.addEventListener("DOMContentLoaded", () => run(document.body));
  document.addEventListener("htmx:afterSettle", (event) => run(event.target));
})();

// Seconds on a progress bar, so a slow request does not look like a dead one.
(() => {
  const timers = new WeakMap();
  document.addEventListener("htmx:beforeSend", (event) => {
    const selector = event.detail.elt.closest("[hx-indicator]")?.getAttribute("hx-indicator");
    const shown = selector && document.querySelector(`${selector} [data-elapsed]`);
    if (!shown) return;
    let seconds = 0;
    shown.textContent = "0 s";
    clearInterval(timers.get(shown));
    timers.set(shown, setInterval(() => { shown.textContent = `${++seconds} s`; }, 1000));
    event.detail.xhr.addEventListener("loadend", () => clearInterval(timers.get(shown)));
  });
})();

// htmx leaves the page as it was when a request fails, which reads as a button
// that does nothing. Say what happened.
(() => {
  const say = (text) => {
    const alert = document.createElement("div");
    alert.className = "alert alert-danger";
    alert.setAttribute("role", "alert");
    alert.textContent = text;
    (document.querySelector(".acp-toasts") || document.querySelector("main") || document.body).prepend(alert);
  };
  const where = (detail) => `${detail.requestConfig.verb.toUpperCase()} ${detail.requestConfig.path}`;
  // An update restarts the panel under the page that watches it.
  const restarting = (event) => event.detail.elt?.closest?.("[data-restarts]");
  document.addEventListener("htmx:responseError", (event) => {
    if (restarting(event)) return;
    const { xhr } = event.detail;
    say(`HTTP ${xhr.status} ${xhr.statusText}: ${where(event.detail)}`);
  });
  document.addEventListener("htmx:sendError", (event) => {
    if (!restarting(event)) say(`No answer from the panel: ${where(event.detail)}`);
  });
})();
