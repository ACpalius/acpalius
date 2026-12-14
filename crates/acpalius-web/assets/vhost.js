// Syntax colouring for the vhost. The textarea still works without it.
(() => {
  "use strict";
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
