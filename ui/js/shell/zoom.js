// The size of the page on the screen, in the status bar: a magnifier, minus, a
// slider, plus, and the percentage, which goes back to 100 %. Ctrl (or a pinch)
// with the wheel over the page does the same. Printing is not changed by it.

import { $, h } from "../core/dom.js";
import { icon } from "../core/icons.js";

const LEAST = 50, MOST = 300, STEP = 10;
const within = (percent) => Math.max(LEAST, Math.min(MOST, Math.round(percent)));

export function createZoom(app) {
  const mount = $("#mount"), scroller = $("#scroll");
  const now = () => within((+app.prefs.get("zoom") || 1) * 100);
  const button = (label, name, by) => h("button", { type: "button", class: "plain", title: label, "aria-label": label, onclick: () => go(next(by)) }, icon(name));
  const less = button("Smaller page", "minus", -1), more = button("Larger page", "plus", 1);
  const slider = h("input", { type: "range", min: LEAST, max: MOST, step: 5, "aria-label": "Page zoom" });
  const shown = h("button", { type: "button", class: "plain percent", title: "Page zoom. Press for 100 %", onclick: () => go(100) });
  $("#zoombar").append(icon("search"), less, slider, more, shown);

  // The next round step, also from a value in between.
  const next = (by) => within((by > 0 ? Math.floor(now() / STEP + 0.01) + 1 : Math.ceil(now() / STEP - 0.01) - 1) * STEP);

  // What is in the middle of the window stays there.
  function keeping(change) {
    const frame = scroller.getBoundingClientRect();
    const middle = frame.top + frame.height / 2;
    const rows = mount.querySelector(".vi-page")?.children || [];
    // The first paragraph that ends below the middle; found by halving.
    let low = 0, high = rows.length;
    while (low < high) {
      const at = (low + high) >> 1;
      if (rows[at].getBoundingClientRect().bottom < middle) low = at + 1;
      else high = at;
    }
    const row = rows[Math.min(low, rows.length - 1)];
    const before = row?.getBoundingClientRect();
    const part = before?.height ? (middle - before.top) / before.height : 0;
    change();
    if (!row || !scroller.scrollTop) return;
    const after = row.getBoundingClientRect();
    const scale = frame.height / scroller.offsetHeight || 1;
    scroller.scrollTop += (after.top + part * after.height - middle) / scale;
  }

  function show(percent) {
    slider.value = percent;
    slider.setAttribute("aria-valuetext", `${percent} percent`);
    shown.textContent = `${percent} %`;
    // `aria-disabled`: a button that is switched off would lose the keyboard.
    less.setAttribute("aria-disabled", percent <= LEAST);
    more.setAttribute("aria-disabled", percent >= MOST);
  }

  function go(percent) {
    if (percent !== now()) keeping(() => app.view.set("zoom", percent === 100 ? null : String(percent / 100)));
    show(percent);
  }

  // Seen while it is dragged, remembered when it is let go.
  slider.addEventListener("input", () => {
    keeping(() => (mount.style.zoom = slider.value / 100));
    show(+slider.value);
  });
  slider.addEventListener("change", () => app.view.set("zoom", +slider.value === 100 ? null : String(slider.value / 100)));

  let turned = 0;
  scroller.addEventListener("wheel", (e) => {
    if (!e.ctrlKey || !app.docs.current) return;
    e.preventDefault();
    // A wheel comes in steps of about 100, a pinch in many small ones.
    turned += e.deltaY;
    if (Math.abs(turned) < 20) return;
    go(next(-Math.sign(turned)));
    turned = 0;
  }, { passive: false });

  app.on("settings", () => show(now()));
  show(now());
}
