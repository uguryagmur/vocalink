// Between the document's JSON blocks and ProseMirror, and what comes in and
// goes out through the clipboard.

import { DOMSerializer, Fragment, Slice } from "../../vendor/prosemirror.js";
import { blockAttrs, isLink, schema } from "./schema.js";

function marksOf(run) {
  const marks = [];
  if (isLink(run.link)) marks.push(schema.marks.link.create({ href: run.link }));
  for (const name of ["b", "i", "u", "s"]) if (run[name]) marks.push(schema.marks[name].create());
  if (run.v === "sub" || run.v === "sup") marks.push(schema.marks[run.v].create());
  if (run.size != null) marks.push(schema.marks.size.create({ pt: run.size }));
  if (run.font != null) marks.push(schema.marks.font.create({ name: run.font }));
  return marks;
}

// Text with "\n" and "\f" in it, as inline nodes.
export function inline(text, marks = []) {
  return text.split(/([\n\f])/).filter(Boolean).map((part) => {
    if (part === "\n") return schema.nodes.hard_break.create(null, null, marks);
    if (part === "\f") return schema.nodes.page_break.create(null, null, marks);
    return schema.text(part, marks);
  });
}

export const paragraph = (content, attrs) => schema.nodes.paragraph.create(attrs, content);

export function toDoc(blocks, mode) {
  const list = (blocks.length ? blocks : [{ style: "p", runs: [] }]).map((block) => {
    if (mode !== "rich") {
      const text = block.runs.map((r) => r.text).join("");
      return paragraph(text ? schema.text(text) : null);
    }
    return paragraph(block.runs.flatMap((run) => inline(run.text, marksOf(run))), blockAttrs(block));
  });
  return schema.nodes.doc.create(null, list);
}

// A node never changes, so its block is made only once.
const made = new WeakMap();

function toBlock(node) {
  let block = made.get(node);
  if (block) return block;
  block = { style: node.attrs.style, runs: [] };
  const { align, list, level, indent, line, rtl } = node.attrs;
  if (align) block.align = align;
  if (list) block.list = { kind: list, level };
  if (indent) block.indent = indent;
  if (line) block.line = line;
  if (rtl !== null) block.rtl = rtl;
  let marks = null;
  node.forEach((child) => {
    const text = child.isText ? child.text : child.type.spec.leafText(child);
    const last = block.runs.at(-1);
    if (last && sameMarks(marks, child.marks)) last.text += text;
    else {
      const run = { text };
      for (const mark of child.marks) {
        if (mark.type.name === "size") run.size = mark.attrs.pt;
        else if (mark.type.name === "font") run.font = mark.attrs.name;
        else if (mark.type.name === "link") run.link = mark.attrs.href;
        else if (mark.type.name === "sub" || mark.type.name === "sup") run.v = mark.type.name;
        else run[mark.type.name] = true;
      }
      block.runs.push(run);
    }
    marks = child.marks;
  });
  made.set(node, block);
  return block;
}

const sameMarks = (a, b) => a.length === b.length && a.every((mark, i) => mark.eq(b[i]));

export function toBlocks(doc) {
  const blocks = [];
  // Copies, so that nobody can change what is remembered.
  doc.forEach((node) => {
    const block = toBlock(node);
    blocks.push({ ...block, runs: block.runs.map((run) => ({ ...run })) });
  });
  return blocks;
}

// ------------------------------------------------------------------ clipboard

// A <br> that ends a paragraph is taken for padding when pasted, so ours is
// wrapped: our own copy keeps everything.
export const clipboardSerializer = new DOMSerializer(
  { ...DOMSerializer.nodesFromSchema(schema), hard_break: () => ["span", { "data-break": "" }, ["br"]] },
  // Other programs know a link only as <a>.
  { ...DOMSerializer.marksFromSchema(schema), link: (mark) => ["a", { href: mark.attrs.href }, 0] },
);

export const clipboardText = (slice) =>
  slice.content.textBetween(0, slice.content.size, "\n", (leaf) => leaf.type.spec.leafText?.(leaf) ?? "");

// Lines of plain text, empty ones included.
export function textSlice(text) {
  const lines = text.replace(/\r\n?/g, "\n").split("\n");
  return new Slice(Fragment.from(lines.map((line) => paragraph(line ? schema.text(line) : null))), 1, 1);
}

// Stands for a tab, which reading HTML would turn into a space.
const TAB = "\ue000";
const BLOCKS = "p, div, h1, h2, h3, h4, h5, h6, ul, ol, li";

// Makes another program's HTML into what the page can hold.
export function tidyHtml(html) {
  if (html.includes("data-pm-slice") || !/<(table|br)\b/i.test(html)) return html;
  const { body } = new DOMParser().parseFromString(html, "text/html");
  // Inner tables first. A table of one-line cells becomes a paragraph for each
  // row, a tab between its cells; any other (a page's layout, a contract in two
  // columns) its paragraphs one after the other.
  for (const table of [...body.querySelectorAll("table")].reverse()) {
    const rows = [...table.rows];
    const tabbed = rows.some((row) => row.cells.length > 1) && rows.every((row) => [...row.cells].every(oneLine));
    const out = tabbed ? rows.map(tabbedRow) : rows.flatMap((row) => [...row.cells].flatMap(paragraphs));
    table.replaceWith(...(table.caption ? [...table.caption.childNodes] : []), ...out);
  }
  // Google Docs writes an empty line as a <br> between paragraphs, where it
  // would become a paragraph that holds a line break: two empty lines.
  const block = (node) => !node || node.matches?.("p, h1, h2, h3, h4, h5, h6, ul, ol, br");
  const beside = (node, side) => {
    do node = node[side];
    while (node && node.nodeType !== Node.ELEMENT_NODE && !node.textContent.trim());
    return node;
  };
  const between = [...body.querySelectorAll("br")].filter((br) =>
    !br.closest("p, h1, h2, h3, h4, h5, h6, li") && !/page-break-before:\s*always/i.test(br.getAttribute("style")) && block(beside(br, "previousSibling")) && block(beside(br, "nextSibling")));
  for (const br of between) br.replaceWith(body.ownerDocument.createElement("p"));
  return body.innerHTML;
}

function oneLine(cell) {
  const blocks = [...cell.querySelectorAll(BLOCKS)].filter((el) => !el.querySelector(BLOCKS));
  if (blocks.length > 1 || (blocks.length && blocks[0].textContent.trim() !== cell.textContent.trim())) return false;
  // A <br> with nothing after it only holds the line open.
  return [...cell.querySelectorAll("br")].every((br) => {
    const rest = br.ownerDocument.createRange();
    rest.setStartAfter(br);
    rest.setEnd(cell, cell.childNodes.length);
    return !rest.toString().trim();
  });
}

function tabbedRow(row) {
  const line = row.ownerDocument.createElement("p");
  [...row.cells].forEach((cell, i) => {
    if (i) line.append(TAB);
    for (const inner of [...cell.querySelectorAll(BLOCKS)].reverse()) inner.replaceWith(" ", ...inner.childNodes, " ");
    const first = line.childNodes.length;
    line.append(...cell.childNodes);
    trim([...line.childNodes].slice(first));
  });
  return line;
}

// What a cell holds, as paragraphs: loose words get one of their own.
function paragraphs(cell) {
  const out = [];
  let loose = null;
  for (const node of [...cell.childNodes]) {
    if (node.matches?.(BLOCKS)) {
      out.push(node);
      loose = null;
    } else if (loose || node.textContent.trim() || node.matches?.("br, img") || node.querySelector?.("br")) {
      if (!loose) out.push((loose = cell.ownerDocument.createElement("p")));
      loose.append(node);
    }
  }
  for (const el of out) trim([el]);
  return out;
}

// The white space around what a cell holds is how its HTML was laid out.
function trim(nodes) {
  const texts = nodes.flatMap((node) => {
    if (node.nodeType === Node.TEXT_NODE) return [node];
    const walker = node.ownerDocument.createTreeWalker(node, NodeFilter.SHOW_TEXT);
    const found = [];
    while (walker.nextNode()) found.push(walker.currentNode);
    return found;
  });
  // Not the no-break space, which was typed.
  for (const [list, edge] of [[texts, /^[ \t\r\n]+/], [[...texts].reverse(), /[ \t\r\n]+$/]]) {
    for (const text of list) {
      text.data = text.data.replace(edge, "");
      if (text.data) break;
    }
  }
}

// Text from Word or a web page. Formatting that only repeats the document's own
// would stop the text following a later change of font or size.
export function cleanPasted(slice, settings) {
  const clean = (fragment, style) => {
    const out = [];
    fragment.forEach((node) => {
      if (!node.isInline) return out.push(node.copy(clean(node.content, node.attrs.style)));
      const marks = node.marks.filter((mark) =>
        !(mark.type.name === "font" && mark.attrs.name === settings.font) &&
        !(mark.type.name === "size" && style === "p" && mark.attrs.pt === settings.size));
      out.push(node.isText ? schema.text(node.text.replace(/\u00a0/g, " ").replaceAll(TAB, "\t"), marks) : node.mark(marks));
    });
    return Fragment.from(out);
  };
  return new Slice(clean(slice.content, "p"), slice.openStart, slice.openEnd);
}
