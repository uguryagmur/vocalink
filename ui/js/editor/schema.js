// What a page can hold. Rich documents use all of it; Markdown and plain text
// documents are paragraphs (one per line) of bare text.

import { Schema } from "../../vendor/prosemirror.js";

const ALIGNS = ["center", "right", "justify"];

// CSS sizes of pasted text, in points to the nearest half.
function toPt(css) {
  const n = parseFloat(css);
  if (!n || !/(pt|px)$/.test(css)) return null;
  return Math.round((css.endsWith("px") ? n * 0.75 : n) * 2) / 2;
}

const fontName = (css) => css.split(",")[0].replace(/["']/g, "").trim();

const alignOf = (el) => (ALIGNS.includes(el.style.textAlign) ? el.style.textAlign : null);

const block = (tag, style) => ({ tag, getAttrs: (el) => ({ style, align: alignOf(el) }) });

export const schema = new Schema({
  nodes: {
    doc: { content: "paragraph+" },
    paragraph: {
      content: "inline*",
      attrs: { style: { default: "p" }, align: { default: null } },
      // Pasting a heading into an empty line keeps it a heading.
      defining: true,
      toDOM(node) {
        const { style, align } = node.attrs;
        const attrs = align ? { style: `text-align: ${align}` } : {};
        if (style === "title") return ["p", { ...attrs, class: "title" }, 0];
        return [style, attrs, 0];
      },
      parseDOM: [
        block("p.title", "title"),
        block("p.MsoTitle", "title"),
        block("h1", "h1"),
        block("h2", "h2"),
        ...["h3", "h4", "h5", "h6"].map((tag) => block(tag, "h3")),
        block("p", "p"),
      ],
    },
    text: { group: "inline" },
    hard_break: {
      group: "inline",
      inline: true,
      selectable: false,
      linebreakReplacement: true,
      leafText: () => "\n",
      toDOM: () => ["br"],
      parseDOM: [{ tag: "span[data-break]" }, { tag: "br" }],
    },
    page_break: {
      group: "inline",
      inline: true,
      leafText: () => "\f",
      toDOM: () => ["span", { class: "pagebreak", contenteditable: "false" }],
      parseDOM: [
        { tag: "span.pagebreak" },
        // Word's way of writing a page break.
        { tag: "br", priority: 60, getAttrs: (el) => (/page-break-before:\s*always/.test(el.getAttribute("style") || "") ? null : false) },
      ],
    },
  },
  marks: {
    b: {
      toDOM: () => ["b", 0],
      parseDOM: [
        // Google Docs wraps everything in a <b> that is not bold.
        { tag: "b", getAttrs: (el) => (/^(normal|400)$/.test(el.style.fontWeight) ? false : null) },
        { tag: "strong" },
        { style: "font-weight", getAttrs: (v) => (/^(bold(er)?|[6-9]\d\d)$/.test(v) ? null : false) },
      ],
    },
    i: {
      toDOM: () => ["i", 0],
      parseDOM: [{ tag: "i" }, { tag: "em" }, { style: "font-style=italic" }],
    },
    u: {
      toDOM: () => ["u", 0],
      parseDOM: [
        { tag: "u" },
        { style: "text-decoration", getAttrs: (v) => (v.includes("underline") ? null : false) },
        { style: "text-decoration-line", getAttrs: (v) => (v.includes("underline") ? null : false) },
      ],
    },
    size: {
      attrs: { pt: {} },
      toDOM: (mark) => ["span", { style: `font-size: ${mark.attrs.pt}pt` }, 0],
      parseDOM: [{ style: "font-size", getAttrs: (v) => (toPt(v) ? { pt: toPt(v) } : false) }],
    },
    font: {
      attrs: { name: {} },
      toDOM: (mark) => ["span", { style: `font-family: "${mark.attrs.name}"` }, 0],
      parseDOM: [
        { tag: "font[face]", getAttrs: (el) => ({ name: fontName(el.getAttribute("face")) }) },
        { style: "font-family", getAttrs: (v) => (fontName(v) ? { name: fontName(v) } : false) },
      ],
    },
  },
});
