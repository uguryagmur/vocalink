// The format bar: only what the document's kind can do. What is used less, and
// on a narrow screen what does not fit, is in its "More" menu. Also the small
// box of a link that was clicked.

import { openLink } from "../actions.js";
import { $, h, onPage } from "../core/dom.js";
import { icon } from "../core/icons.js";
import { keysLabel, keysOf } from "./keys.js";

export const FONTS = ["Times New Roman", "Georgia", "Garamond", "Palatino", "Calibri", "Arial", "Helvetica", "Verdana", "Courier New"];
export const SIZES = [9, 10, 11, 12, 13, 14, 16, 18, 20, 24, 28, 36];
const STYLES = [["p", "Normal text"], ["title", "Title"], ["h1", "Heading 1"], ["h2", "Heading 2"], ["h3", "Heading 3"]];
const ALIGNS = [["left", "Align left"], ["center", "Centre"], ["right", "Align right"], ["justify", "Justify"]];
const SPACINGS = [["1", "Single"], ["1.15", "1.15"], ["1.5", "1.5"], ["2", "Double"], ["0", "Normal"]];

// Symbols that only the bar has, drawn like those of core/icons.js.
const PATHS = {
  bullets: "M9 6h11M9 12h11M9 18h11M4.5 6h.01M4.5 12h.01M4.5 18h.01",
  numbers: "M10 6h10M10 12h10M10 18h10M3.5 4.5l1.5-.7V9M3.5 15.5c.5-1.2 2.7-1 2.5.3-.2 1-2.5 2.7-2.5 2.7h2.7",
  indent: "M4 5h16M11 10h9M11 14h9M4 19h16M4 9l3.5 3L4 15",
  outdent: "M4 5h16M11 10h9M11 14h9M4 19h16M7.5 9L4 12l3.5 3",
  link: "M10 14a4 4 0 0 0 6 .4l3-3a4 4 0 0 0-5.7-5.7l-1.2 1.2M14 10a4 4 0 0 0-6-.4l-3 3a4 4 0 0 0 5.7 5.7l1.2-1.2",
  more: "M5 12h.01M12 12h.01M19 12h.01",
};
function drawn(name) {
  const svg = icon("check");
  svg.firstChild.setAttribute("d", PATHS[name]);
  if (name === "bullets" || name === "more") svg.classList.add("dots");
  return svg;
}

export function createToolbar(app) {
  const bar = $("#formatbar");
  const edit = (run) => () => {
    run();
    app.editor.focus();
    render();
  };
  const act = (id, args) => edit(() => app.run(id, args));
  // A click on a button must not take the cursor out of the page.
  const button = (attrs, ...children) => h("button", { type: "button", onmousedown: (e) => e.preventDefault(), ...attrs }, ...children);

  const style = h("select", { id: "style", "aria-label": "Paragraph style", "data-tip": "Paragraph style" }, STYLES.map(([value, label]) => h("option", { value }, label)));
  style.onchange = edit(() => app.editor.setStyle(style.value));
  const font = h("select", { id: "selfont", "aria-label": "Font of the selected text" }, h("option", { value: "" }, "Font"), FONTS.map((f) => h("option", { value: f }, f)));
  font.onchange = edit(() => app.editor.setFont(font.value));
  const size = h("select", { id: "selsize", "aria-label": "Size of the selected text" }, h("option", { value: "" }, "Size"), SIZES.map((s) => h("option", { value: s }, String(s))));
  size.onchange = edit(() => app.editor.setSize(size.value));
  const marks = [["b", "bold", "Bold", "B"], ["i", "italic", "Italic", "I"], ["u", "underline", "Underline", "U"], ["s", "strikethrough", "Strikethrough", "S"]]
    .map(([mark, id, label, letter]) =>
      button({ class: "mark " + mark, "data-mark": mark, "data-action": id, "aria-label": label, onclick: act(id) }, letter));
  const lists = [["bullet", "bullets", "Bulleted list"], ["number", "numbers", "Numbered list"]].map(([list, kind, label]) =>
    button({ "data-list": list, "data-action": "list", "data-variant": kind, "aria-label": label, onclick: act("list", { kind }) }, drawn(kind)));
  const indents = [["indent_less", "outdent", "Indent less"], ["indent_more", "indent", "Indent more"]].map(([id, name, label]) =>
    button({ "data-action": id, "aria-label": label, onclick: act(id) }, drawn(name)));
  const link = button({ "data-action": "link", "aria-label": "Link", onclick: () => app.run("link") }, drawn("link"));
  const aligns = ALIGNS.map(([align, label]) =>
    button({ "data-align": align, "data-action": "align", "data-variant": align, "aria-label": label, onclick: edit(() => app.editor.setAlign(align)) }, icon(align)));

  // ---------------------------------------------------------------- the menu

  const menu = h("div", { id: "more-menu", class: "menu", popover: "auto", role: "menu", "aria-label": "More formatting" });
  const more = button({ id: "more", "data-tip": "More formatting", "aria-label": "More formatting", "aria-haspopup": "menu", popovertarget: "more-menu" }, drawn("more"));
  // can: what the document's kind must hold; narrow: only shown when the bar has no room.
  const item = (label, id, args, { can, narrow, checked, keys } = {}) => ({ label, id, args, can, narrow, checked, keys });
  const items = [
    item("Subscript", "subscript", {}, { can: "sub", checked: (a) => a.sub }),
    item("Superscript", "superscript", {}, { can: "sup", checked: (a) => a.sup }),
    item("Clear formatting", "clear_format", {}, { can: "b" }),
    item("Copy formatting", "copy_format", {}, { can: "font" }),
    item("Paste formatting", "paste_format", {}, { can: "font" }),
    item("Change case", "change_case", {}),
    item("All capitals", "change_case", { to: "capitals" }, { keys: "capitals" }),
    ...SPACINGS.map(([line, label]) => item("Line spacing: " + label, "line_spacing", { line: +line }, { can: "line", checked: (a) => a.line === +line, keys: line })),
    ...ALIGNS.map(([align, label]) => item(label, "align", { to: align }, { can: "align", narrow: true, checked: (a) => a.align === align, keys: align })),
    item("Indent more", "indent_more", {}, { can: "indent", narrow: true }),
    item("Indent less", "indent_less", {}, { can: "indent", narrow: true }),
    item("Page break", "page_break", {}, { can: "line" }),
    item("Insert today's date", "insert_date", {}),
    item("Keyboard shortcuts", "shortcuts", {}),
  ];
  for (const entry of items) {
    entry.shown = h("kbd", {});
    entry.el = button({
      role: entry.checked ? "menuitemcheckbox" : "menuitem", class: entry.narrow ? "narrow" : "",
      onclick: () => {
        menu.hidePopover();
        act(entry.id, entry.args)();
      },
    }, h("span", {}, entry.label), entry.shown);
  }
  menu.append(...items.map((e) => e.el));

  // What applies and which keys do it, when the menu opens.
  menu.addEventListener("beforetoggle", (e) => {
    if (e.newState !== "open") return;
    const active = app.editor.active();
    for (const entry of items) {
      const action = app.actions.find((a) => a.id === entry.id);
      const variant = entry.keys && action.variants.find((v) => Object.values(v.args).map(String).includes(entry.keys));
      const [key] = keysLabel(keysOf(variant || action, app.keys.word()));
      entry.shown.textContent = key || "";
      entry.shown.hidden = !key;
      entry.el.hidden = Boolean(entry.can) && !active.can[entry.can];
      if (entry.checked) entry.el.setAttribute("aria-checked", String(entry.checked(active)));
    }
    const box = onPage(more.getBoundingClientRect());
    menu.style.top = box.bottom + 4 + "px";
    menu.style.right = Math.max(8, document.body.offsetWidth - box.right) + "px";
    menu.style.maxHeight = document.body.offsetHeight - box.bottom - 12 + "px";
  });
  const shownItems = () => [...menu.children].filter((el) => el.offsetParent !== null);
  menu.addEventListener("toggle", (e) => e.newState === "open" && shownItems()[0]?.focus());
  menu.addEventListener("keydown", (e) => {
    const all = shownItems();
    const at = all.indexOf(document.activeElement);
    const next = { ArrowDown: at + 1, ArrowUp: at - 1, Home: 0, End: all.length - 1 }[e.key];
    if (next === undefined) return;
    e.preventDefault();
    all[(next + all.length) % all.length].focus();
  });

  // For every kind of document, at the end of the bar, so that it is found.
  const suggest = button({ "data-action": "edit_with_ai", "aria-pressed": "false", onclick: () => app.run("edit_with_ai").catch(app.report) }, "Suggest changes");

  const group = (name, ...children) => h("div", { class: "group " + name }, ...children);
  const groups = {
    style: group("styles", style),
    marks: group("marks", marks),
    lists: group("lists", lists, indents),
    link: group("links", link),
    align: group("aligns", aligns),
    fonts: group("fonts", font, size),
    more: group("mores", more, menu),
  };
  bar.append(...Object.values(groups), group("suggest", suggest));
  const pressed = () => suggest.setAttribute("aria-pressed", String(Boolean(app.editing?.busy)));
  app.on("editing", pressed);

  let pending = 0;
  function render() {
    pending ||= requestAnimationFrame(() => {
      pending = 0;
      const doc = app.docs.current;
      const active = doc && app.editor.active();
      const can = active?.can;
      bar.hidden = !can;
      shownLink();
      if (bar.hidden) return;
      // Plain text has nothing to format: its commands have keys and the palette.
      const formatted = can.b || can.style;
      for (const g of Object.values(groups)) g.hidden = !formatted;
      if (!formatted) return;
      groups.style.hidden = !can.style;
      groups.align.hidden = !can.align;
      groups.fonts.hidden = !can.font;
      style.value = active.style;
      for (const b of marks) {
        b.hidden = !can[b.dataset.mark];
        b.setAttribute("aria-pressed", String(active[b.dataset.mark]));
      }
      for (const b of lists) b.setAttribute("aria-pressed", String(active.list === b.dataset.list));
      link.setAttribute("aria-pressed", String(Boolean(active.link)));
      for (const b of aligns) b.setAttribute("aria-pressed", String(active.align === b.dataset.align));
      font.value = active.font === doc.settings.font ? "" : active.font;
      size.value = active.size === doc.settings.size ? "" : String(active.size);
    });
  }
  app.on("selection", render);
  app.on("document", render);

  // ---------------------------------------------------------------- a clicked link

  const box = h("div", { class: "linkbox", role: "group", "aria-label": "Link", hidden: true });
  document.body.append(box);
  const hide = () => (box.hidden = true);
  // It goes away as soon as the cursor is not on that link any more.
  function shownLink() {
    if (!box.hidden && (!app.docs.current || app.editor.link() !== box.dataset.url)) hide();
  }
  function show(x, y) {
    const url = app.docs.current && !app.editor.textAround(1).selection && app.editor.link();
    if (!url) return hide();
    box.dataset.url = url;
    box.replaceChildren(h("span", { class: "url" }, url),
      button({ class: "link", onclick: () => (hide(), openLink(app, url).catch(app.report)) }, "Open"),
      button({ class: "link", onclick: () => (hide(), app.run("link")) }, "Edit"),
      button({ class: "link", onclick: () => (hide(), edit(() => app.editor.setLink(null))()) }, "Remove"));
    box.hidden = false;
    const at = onPage({ left: x, top: y });
    box.style.left = Math.max(8, Math.min(at.left - 20, document.body.offsetWidth - box.offsetWidth - 8)) + "px";
    box.style.top = Math.min(at.top + 16, document.body.offsetHeight - box.offsetHeight - 8) + "px";
  }
  $("#mount").addEventListener("click", (e) => {
    const { clientX, clientY } = e;
    // After the editor has put the cursor there.
    setTimeout(() => show(clientX, clientY));
  });
  addEventListener("keydown", (e) => !box.contains(e.target) && !["Tab", "Shift"].includes(e.key) && hide(), true);
  $("#scroll").addEventListener("scroll", hide);
}
