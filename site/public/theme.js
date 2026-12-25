// Sets the theme and the accent color before the first paint. The page follows the system until the
// visitor selects a theme with the button in the bar.
(() => {
  const root = document.documentElement, dark = matchMedia("(prefers-color-scheme: dark)");
  const get = (k) => { try { return localStorage.getItem(k); } catch { return null; } };
  const show = () => { root.dataset.theme = get("theme") || (dark.matches ? "dark" : "light"); };
  show();
  root.dataset.accent = get("accent") || "blue";
  dark.addEventListener("change", show);
  document.addEventListener("DOMContentLoaded", () => document.querySelector("#theme")?.addEventListener("click", () => {
    root.dataset.theme = root.dataset.theme === "dark" ? "light" : "dark";
    try { localStorage.setItem("theme", root.dataset.theme); } catch { /* The choice then lasts until the page closes. */ }
  }));
})();
