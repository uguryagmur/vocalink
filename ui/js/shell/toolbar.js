// The format bar: only what the document's kind can do.

import { $, h } from "../core/dom.js";
import { icon } from "../core/icons.js";

export const FONTS = ["Times New Roman", "Georgia", "Garamond", "Palatino", "Calibri", "Arial", "Helvetica", "Verdana", "Courier New"];
export const SIZES = [9, 10, 11, 12, 13, 14, 16, 18, 20, 24, 28, 36];
const STYLES = [["p", "Normal text"], ["title", "Title"], ["h1", "Heading 1"], ["h2", "Heading 2"], ["h3", "Heading 3"]];

export function createToolbar(app) {
  const bar = $("#formatbar");
  const edit = (run) => () => {
    run();
    app.editor.focus();
    render();
  };
  // A click on a button must not take the cursor out of the page.
  const button = (attrs, ...children) => h("button", { type: "button", onmousedown: (e) => e.preventDefault(), ...attrs }, ...children);

  const style = h("select", { id: "style", "aria-label": "Paragraph style", "data-tip": "Paragraph style" }, STYLES.map(([value, label]) => h("option", { value }, label)));
  style.onchange = edit(() => app.editor.setStyle(style.value));
  const font = h("select", { id: "selfont", "aria-label": "Font of the selected text" }, h("option", { value: "" }, "Font"), FONTS.map((f) => h("option", { value: f }, f)));
  font.onchange = edit(() => app.editor.setFont(font.value));
  const size = h("select", { id: "selsize", "aria-label": "Size of the selected text" }, h("option", { value: "" }, "Size"), SIZES.map((s) => h("option", { value: s }, String(s))));
  size.onchange = edit(() => app.editor.setSize(size.value));
  const marks = [["b", "bold", "Bold"], ["i", "italic", "Italic"], ["u", "underline", "Underline"]].map(([mark, id, label]) =>
    button({ class: "mark " + mark, "data-mark": mark, "data-action": id, "aria-label": label, onclick: edit(() => app.editor.toggleMark(mark)) }, mark.toUpperCase()));
  const aligns = [["left", "Align left"], ["center", "Centre"], ["right", "Align right"], ["justify", "Justify"]].map(([align, label]) =>
    button({ "data-align": align, "data-tip": label, "aria-label": label, onclick: edit(() => app.editor.setAlign(align)) }, icon(align)));
  const groups = {
    style: h("div", { class: "group" }, style),
    marks: h("div", { class: "group" }, marks),
    align: h("div", { class: "group" }, aligns),
    fonts: h("div", { class: "group" }, font, size),
  };
  bar.append(...Object.values(groups));

  let pending = 0;
  function render() {
    pending ||= requestAnimationFrame(() => {
      pending = 0;
      const doc = app.docs.current;
      const active = doc && app.editor.active();
      const can = active?.can;
      bar.hidden = !can || !Object.values(can).some(Boolean);
      if (bar.hidden) return;
      groups.style.hidden = !can.style;
      groups.align.hidden = !can.align;
      groups.fonts.hidden = !can.font;
      style.value = active.style;
      for (const b of marks) {
        b.hidden = !can[b.dataset.mark];
        b.setAttribute("aria-pressed", String(active[b.dataset.mark]));
      }
      for (const b of aligns) b.setAttribute("aria-pressed", String(active.align === b.dataset.align));
      font.value = active.font === doc.settings.font ? "" : active.font;
      size.value = active.size === doc.settings.size ? "" : String(active.size);
    });
  }
  app.on("selection", render);
  app.on("document", render);
}
