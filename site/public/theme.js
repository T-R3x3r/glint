// Sets the theme and the accent color before the first paint. The page follows the system until the
// visitor selects a theme.
(() => {
  const root = document.documentElement, dark = matchMedia("(prefers-color-scheme: dark)");
  const get = (k) => { try { return localStorage.getItem(k); } catch { return null; } };
  const show = () => { root.dataset.theme = get("theme") || (dark.matches ? "dark" : "light"); };
  show();
  root.dataset.accent = get("accent") || "blue";
  dark.addEventListener("change", show);
})();
