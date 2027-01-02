// The ready-made settings open over the editor, and colouring for the vhost.
// The textarea still works without the colouring.
(() => {
  "use strict";
  const presets = document.getElementById("vh-presets");
  if (presets) {
    document.getElementById("vh-presets-open").addEventListener("click", () => presets.showModal());
    // A saved setting or rule comes back here; an error is read on the page first.
    if (location.hash === "#rules" && !new URLSearchParams(location.search).has("error")) {
      presets.showModal();
    }
  }
  const field = document.querySelector('textarea[data-editor="nginx"]');
  if (field && window.CodeMirror) {
    window.CodeMirror.fromTextArea(field, {
      mode: "nginx",
      lineNumbers: true,
      matchBrackets: true,
      indentUnit: 4,
    });
  }
})();
