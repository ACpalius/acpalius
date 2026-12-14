// The delete button stays off until the domain is typed. The server checks
// again, so this is only a guard against a slip of the hand.
document.addEventListener("alpine:init", () => {
  window.Alpine.data("confirmDomain", () => ({
    typed: "",
    expected: "",
    init() {
      this.expected = this.$el.dataset.domain;
    },
    update(event) {
      this.typed = event.target.value.trim();
    },
    get blocked() {
      return this.typed !== this.expected;
    },
  }));
});
