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
})();
