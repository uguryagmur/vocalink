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

// A font's name goes into a style: nothing in it may end the name or the
// declaration. Files and the clipboard are not trusted.
const cleanFont = (name) => String(name).replace(/[\p{Cc}"';{}<>\\]/gu, "").slice(0, 64);
const fontName = (css) => cleanFont(css.split(",")[0]).trim();

// "left" is only ever chosen for text that starts on the right; on a web page it
// is just how things are.
const alignOf = (el) => (el.getAttribute("data-align") === "left" ? "left" : ALIGNS.includes(el.style.textAlign) ? el.style.textAlign : null);

// Whether the first letter is one of a script written from right to left.
export const startsRtl = (text) => /^[^\p{L}\u200e\u200f]*(?!\u200e)(?:\u200f|(?=[\p{Script=Hebrew}\p{Script=Arabic}\p{Script=Syriac}\p{Script=Thaana}\p{Script=Nko}\p{Script=Adlam}])\p{L})/u.test(text);

export const HAS_RTL = /[\u200f\p{Script=Hebrew}\p{Script=Arabic}\p{Script=Syriac}\p{Script=Thaana}\p{Script=Nko}\p{Script=Adlam}]/u;

// The side a paragraph starts on: what its file says, else its first letter.
export const isRtl = (node) => node.attrs.rtl ?? startsRtl(node.textContent);

// The only addresses a link may have: the rule of `safe_link` in src/doc.rs.
export const isLink = (url) => typeof url === "string" && /^(https?:\/\/|mailto:)[^\x00-\x1f\x7f-\x9f]*$/i.test(url)
  && new TextEncoder().encode(url).length <= 2048;

export const LISTS = ["bullet", "number"];
const within = (n, low, high) => (Number.isFinite(n) && n >= low && n <= high ? n : null);

// The paragraph attributes of a block of JSON or of the page: what is unknown is dropped.
export function blockAttrs({ style, align, list, indent, line, rtl }) {
  const kind = LISTS.includes(list?.kind) ? list.kind : null;
  return {
    style, align: align ?? null, list: kind,
    level: (kind && within(list.level, 0, 8)) || 0,
    indent: (!kind && Number.isInteger(indent) && within(indent, 1, 8)) || 0,
    line: within(line, 0.5, 10),
    rtl: typeof rtl === "boolean" ? rtl : null,
  };
}

// Spacing that means something: what a web page sets for its looks does not.
const SPACINGS = [1, 1.15, 1.5, 2, 2.5, 3];
const spacingOf = (css) => {
  const n = /%$/.test(css) ? parseFloat(css) / 100 : /^[\d.]+$/.test(css) ? +css : NaN;
  return SPACINGS.includes(n) ? n : null;
};

// Inches of a CSS length, for indents.
const inches = (css) => (parseFloat(css) || 0) / ({ in: 1, cm: 2.54, mm: 25.4, pt: 72, px: 96 }[/[a-z]+$/.exec(css)?.[0]] || Infinity);

// A list item of a web page (<li>) or of Word (a paragraph with "mso-list").
function listOf(el) {
  const own = el.getAttribute("data-list");
  if (own) return { kind: own, level: +el.getAttribute("data-level") || 0 };
  const item = el.closest("li");
  if (item) {
    let level = -1;
    for (let up = item.parentElement; up; up = up.parentElement) if (/^(UL|OL)$/.test(up.tagName)) level++;
    // Google Docs says the level itself and does not nest.
    const said = +item.getAttribute("aria-level");
    return { kind: item.parentElement?.tagName === "OL" ? "number" : "bullet", level: Math.min(8, said ? said - 1 : Math.max(0, level)) };
  }
  const word = /mso-list:\s*l\d+\s+level(\d)/i.exec(el.getAttribute("style") || "");
  if (!word) return null;
  // The bullet or number Word wrote as text says which kind it is.
  const mark = el.querySelector("[style*='mso-list']")?.textContent.trim() || "";
  return { kind: /^\(?([0-9]+|[a-z]|[ivxl]+)[.)]/i.test(mark) ? "number" : "bullet", level: Math.min(8, word[1] - 1) };
}

function attrsOf(el, style) {
  const own = el.getAttribute("data-indent");
  return blockAttrs({
    style, align: alignOf(el), list: listOf(el),
    indent: own ? +own : Math.min(8, Math.round(inches(el.style.marginLeft) / 0.5)),
    line: +el.getAttribute("data-line") || spacingOf(el.style.lineHeight),
    rtl: { rtl: true, ltr: false }[el.getAttribute("data-dir")],
  });
}

const block = (tag, style) => ({ tag, getAttrs: (el) => attrsOf(el, style) });

// Where a text-decoration says it, other decorations may stand beside it.
const decorated = (word) => ["text-decoration", "text-decoration-line"].map((style) =>
  ({ style, consuming: false, getAttrs: (v) => (v.includes(word) ? null : false) }));

export const schema = new Schema({
  nodes: {
    doc: { content: "paragraph+" },
    paragraph: {
      content: "inline*",
      attrs: {
        style: { default: "p" }, align: { default: null }, list: { default: null }, level: { default: 0 },
        indent: { default: 0 }, line: { default: null }, rtl: { default: null },
      },
      // Pasting a heading into an empty line keeps it a heading.
      defining: true,
      toDOM(node) {
        const { style, align, list, level, indent, line, rtl } = node.attrs;
        // Each paragraph is read the way its own first letter says, unless its
        // file says otherwise.
        const attrs = { dir: "auto" };
        if (rtl !== null) attrs.dir = attrs["data-dir"] = rtl ? "rtl" : "ltr";
        const css = [];
        if (align === "left") attrs["data-align"] = align;
        if (align) css.push(`text-align: ${align}`);
        if (list) {
          Object.assign(attrs, { "data-list": list, "data-level": level });
          css.push(`--level: ${level}`);
        }
        if (indent) {
          attrs["data-indent"] = indent;
          css.push(`margin-inline-start: ${indent * 0.5}in`);
        }
        if (line) {
          attrs["data-line"] = line;
          // Single spacing is about 1.2 times the size of the letters.
          css.push(`line-height: ${Math.round(line * 120) / 100}`);
        }
        if (css.length) attrs.style = css.join("; ");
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
        // An item that holds paragraphs is read through them.
        { tag: "li", getAttrs: (el) => (el.querySelector(":scope > p, :scope > h1, :scope > h2, :scope > h3") ? false : attrsOf(el, "p")) },
        // The bullet or number Word writes as text.
        { tag: "span[style*='mso-list:Ignore']", ignore: true },
        { tag: "span[style*='mso-list: Ignore']", ignore: true },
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
    // First, so that it is the outermost: one link around differently formatted words.
    link: {
      attrs: { href: {} },
      inclusive: false,
      // Not an <a> on the page: nothing there can ever open by itself.
      toDOM: (mark) => ["span", { class: "link", "data-href": mark.attrs.href, title: mark.attrs.href }, 0],
      parseDOM: ["a[href]", "span[data-href]"].map((tag) => ({
        tag,
        getAttrs: (el) => {
          const href = el.getAttribute("data-href") ?? el.getAttribute("href");
          return isLink(href) ? { href } : false;
        },
      })),
    },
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
      parseDOM: [{ tag: "u" }, ...decorated("underline")],
    },
    s: {
      toDOM: () => ["s", 0],
      parseDOM: [{ tag: "s" }, { tag: "del" }, { tag: "strike" }, ...decorated("line-through")],
    },
    sub: {
      // Never both.
      excludes: "sub sup",
      toDOM: () => ["sub", 0],
      parseDOM: [{ tag: "sub" }, { style: "vertical-align=sub" }],
    },
    sup: {
      excludes: "sub sup",
      toDOM: () => ["sup", 0],
      parseDOM: [{ tag: "sup" }, { style: "vertical-align=super" }],
    },
    size: {
      attrs: { pt: {} },
      toDOM: (mark) => ["span", { style: `font-size: ${mark.attrs.pt}pt` }, 0],
      parseDOM: [{ style: "font-size", getAttrs: (v) => (toPt(v) ? { pt: toPt(v) } : false) }],
    },
    font: {
      attrs: { name: {} },
      toDOM: (mark) => ["span", { style: `font-family: "${cleanFont(mark.attrs.name)}"` }, 0],
      parseDOM: [
        { tag: "font[face]", getAttrs: (el) => (fontName(el.getAttribute("face")) ? { name: fontName(el.getAttribute("face")) } : false) },
        { style: "font-family", getAttrs: (v) => (fontName(v) ? { name: fontName(v) } : false) },
      ],
    },
  },
});
