// Run before anything is drawn, so that a dark page does not flash white.
(() => {
  const theme = localStorage.getItem("vocalink.theme") || "auto";
  const dark = matchMedia("(prefers-color-scheme: dark)").matches;
  document.documentElement.dataset.theme = theme === "auto" ? (dark ? "dark" : "light") : theme;
})();
