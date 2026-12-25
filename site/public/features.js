// The search and the side list of the page with all features.
const $ = (q, e = document) => e.querySelector(q), $$ = (q, e = document) => [...e.querySelectorAll(q)];
const field = $("#find"), all = $(".all"), found = $(".found"), links = $$("aside nav a");
const sections = $$(".all > section[id]").map((el) => ({
  el,
  title: `${$("h2", el).textContent} ${el.dataset.also ?? ""}`.toLowerCase(),
  // Each entry explains one feature. The other parts only decorate, and a search hides them.
  entries: $$(".rows > div, .samples > li, figure:has(figcaption), .beside", el).map((e) => ({ el: e, text: `${e.textContent} ${e.dataset.also ?? ""}`.toLowerCase() })),
  extra: $$(":scope > p, :scope > figure:not(:has(figcaption)), .trio, .term", el),
}));

function mark(words) {
  if (!window.Highlight) return;
  const ranges = [], walk = document.createTreeWalker(all, NodeFilter.SHOW_TEXT);
  while (words.length && walk.nextNode()) {
    const node = walk.currentNode, text = node.data.toLowerCase();
    if (!node.parentElement.closest("section[id]") || !node.parentElement.checkVisibility()) continue;
    for (const w of words) {
      for (let i = text.indexOf(w); i >= 0; i = text.indexOf(w, i + w.length)) {
        const r = new Range(); r.setStart(node, i); r.setEnd(node, i + w.length); ranges.push(r);
      }
    }
  }
  CSS.highlights.set("found", new Highlight(...ranges));
}

function search() {
  const words = field.value.toLowerCase().split(/\s+/).filter(Boolean), on = words.length > 0;
  let count = 0;
  for (const s of sections) {
    const whole = !on || words.every((w) => s.title.includes(w));
    let some = 0;
    for (const e of s.entries) {
      const hit = whole || words.every((w) => e.text.includes(w) || s.title.includes(w));
      e.el.hidden = !hit; some += hit;
    }
    for (const e of s.extra) e.hidden = !whole;
    for (const box of $$(".rows, .samples, .duo", s.el)) box.hidden = ![...box.children].some((c) => !c.hidden);
    s.el.hidden = !some; count += some;
  }
  all.classList.toggle("searching", on);
  found.textContent = !on ? "" : count ? `${count} ${count === 1 ? "feature" : "features"} for “${field.value.trim()}”` : `Nothing for “${field.value.trim()}”. Try another word.`;
  for (const a of links) a.classList.toggle("none", $(a.hash).hidden);
  mark(words);
}
field.addEventListener("input", () => { search(); if (field.value) scrollTo({ top: 0, behavior: "instant" }); });
field.addEventListener("keydown", (e) => { if (e.key === "Escape" && field.value) { e.preventDefault(); field.value = ""; search(); } });
// A link of the side list shows its section again if the search hides it.
for (const a of links) a.addEventListener("click", () => { if (field.value) { field.value = ""; search(); } });
// The browser can keep the text of the field after a reload.
if (field.value) search();

/* The section in view gets the mark in the side list. */
const inView = new IntersectionObserver((list) => {
  for (const e of list) {
    const a = links.find((l) => l.hash === `#${e.target.id}`);
    if (e.isIntersecting) a.setAttribute("aria-current", "true"); else a.removeAttribute("aria-current");
  }
}, { rootMargin: "-30% 0px -69% 0px" });
for (const s of sections) inView.observe(s.el);
