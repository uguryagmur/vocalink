// Markdown shown in place. The document is the source, line by line, and is
// never changed by showing it: every line is drawn rendered by decorations,
// except the ones with the cursor, which show what is really there.

import { Decoration, DecorationSet, Plugin, PluginKey, TextSelection } from "../../vendor/prosemirror.js";
import { startsRtl } from "./schema.js";
import { LineDecorations } from "./decorations.js";
import { picture } from "./diagram.js";

// ------------------------------------------------------------------ inline

const PUNCTUATION = /[!-/:-@[-`{-~\p{P}\p{S}]/u;

// Matching marks takes the square of a line's length, so a longer line is shown
// as plain source.
const LONGEST = 20000;

// The emphasis, code and links of one piece of a line, after CommonMark's rules.
// hide: ranges of marks that are not shown. spans: {from, to, cls}, the content.
// pairs: {cls, open: [a, b], close: [c, d]}, for taking marks along or away.
export function parseInline(text, from = 0) {
  const hide = [], spans = [], pairs = [], delimiters = [], brackets = [];
  if (text.length > LONGEST) return { hide, spans, pairs };
  const pair = (cls, a, b, c, d) => {
    hide.push([a, b], [c, d]);
    spans.push({ from: b, to: c, cls });
    pairs.push({ cls, open: [a, b], close: [c, d] });
  };

  // Emphasis among the delimiters found after `bottom`.
  const emphasis = (bottom) => {
    for (let c = bottom; c < delimiters.length; c++) {
      const closer = delimiters[c];
      while (closer.canClose && closer.length) {
        let o = c - 1;
        for (; o >= bottom; o--) {
          const d = delimiters[o];
          if (d.char !== closer.char || !d.canOpen || !d.length) continue;
          // "*a**b" is not emphasis: the rule of three.
          if (closer.char !== "~" && (d.canClose || closer.canOpen) && (d.total + closer.total) % 3 === 0 && (d.total % 3 || closer.total % 3)) continue;
          if (closer.char === "~" && d.length !== closer.length) continue;
          break;
        }
        if (o < bottom) break;
        const opener = delimiters[o];
        const n = closer.char === "~" ? closer.length : opener.length >= 2 && closer.length >= 2 ? 2 : 1;
        const cls = closer.char === "~" ? "md-strike" : n === 2 ? "md-bold" : "md-italic";
        const open = opener.at + opener.length;
        pair(cls, open - n, open, closer.at, closer.at + n);
        opener.length -= n;
        closer.length -= n;
        closer.at += n;
        for (let k = o + 1; k < c; k++) delimiters[k].length = 0;
      }
    }
    delimiters.length = bottom;
  };

  let i = from;
  while (i < text.length) {
    const c = text[i];
    if (c === "\\" && i + 1 < text.length && /[!-/:-@[-`{-~]/.test(text[i + 1])) {
      hide.push([i, i + 1]);
      i += 2;
    } else if (c === "`") {
      const run = /`+/y;
      run.lastIndex = i;
      const open = run.exec(text)[0];
      const close = new RegExp(`(?<!\`)${open}(?!\`)`, "g");
      close.lastIndex = i + open.length;
      const found = close.exec(text);
      if (found) {
        pair("md-code", i, i + open.length, found.index, found.index + open.length);
        i = found.index + open.length;
      } else i += open.length;
    } else if (c === "<") {
      const link = /<((?:https?|mailto):[^\s<>]*|[^\s<>@]+@[^\s<>@]+\.\w+)>/y;
      link.lastIndex = i;
      const found = link.exec(text);
      if (found) pair("md-link", i, i + 1, i + found[0].length - 1, i + found[0].length);
      i += found ? found[0].length : 1;
    } else if (c === "[" || (c === "!" && text[i + 1] === "[")) {
      const image = c === "!";
      brackets.push({ at: i, end: i + (image ? 2 : 1), image, bottom: delimiters.length });
      i += image ? 2 : 1;
    } else if (c === "]") {
      const open = brackets.pop();
      const target = /\((?:<[^<>]*>|(?:[^\s()\\]|\\.|\([^\s()]*\))*)(?:\s+(?:"[^"]*"|'[^']*'|\([^()]*\)))?\s*\)/y;
      target.lastIndex = i + 1;
      const found = open && target.exec(text);
      if (found) {
        emphasis(open.bottom);
        pair(open.image ? "md-image" : "md-link", open.at, open.end, i, i + 1 + found[0].length);
        // A link cannot hold another link.
        if (!open.image) brackets.length = 0;
        i += 1 + found[0].length;
      } else i++;
    } else if (c === "*" || c === "_" || c === "~") {
      let end = i + 1;
      while (text[end] === c) end++;
      const before = i > from ? text[i - 1] : " ", after = text[end] ?? " ";
      const left = !/\s/.test(after) && (!PUNCTUATION.test(after) || /\s/.test(before) || PUNCTUATION.test(before));
      const right = !/\s/.test(before) && (!PUNCTUATION.test(before) || /\s/.test(after) || PUNCTUATION.test(after));
      // "_" inside a word is only a character.
      const canOpen = c === "_" ? left && (!right || PUNCTUATION.test(before)) : left;
      const canClose = c === "_" ? right && (!left || PUNCTUATION.test(after)) : right;
      if (c !== "~" || end - i <= 2) delimiters.push({ char: c, at: i, length: end - i, total: end - i, canOpen, canClose });
      i = end;
    } else i++;
  }
  emphasis(0);
  hide.sort((a, b) => a[0] - b[0]);
  return { hide, spans, pairs };
}

// ------------------------------------------------------------------ lines

const FENCE = /^ {0,3}(`{3,}(?=[^`]*$)|~{3,})(.*)$/;
const SEPARATOR = /^ {0,3}(?=.*\|)\|?[ \t]*:?-+:?[ \t]*(\|[ \t]*:?-+:?[ \t]*)*\|?[ \t]*$/;

// What kind of line this is, judged by itself. prefix: how many characters are
// block marks; hidden: whether they are left out of the shown line.
function lineKind(text) {
  let prefix = 0, quote = 0, m;
  while ((m = /^ {0,3}>[ \t]?/.exec(text.slice(prefix)))) {
    prefix += m[0].length;
    quote++;
  }
  const rest = text.slice(prefix);
  const line = { kind: "p", prefix, quote, hidden: true, level: 0 };
  if (!rest.trim()) return { ...line, kind: "blank", prefix: text.length };
  if ((m = /^ {0,3}(#{1,6})([ \t]+|$)/.exec(rest))) {
    return { ...line, kind: "heading", level: m[1].length, prefix: prefix + m[0].length };
  }
  if (/^ {0,3}([-*_])([ \t]*\1){2,}[ \t]*$/.test(rest)) return { ...line, kind: "rule", prefix: text.length };
  if ((m = /^([ \t]*)([-*+]|\d{1,9}[.)])([ \t]+|$)(\[([ xX])\]([ \t]+|$))?/.exec(rest))) {
    const ordered = /\d/.test(m[2]);
    const level = Math.floor(m[1].replace(/\t/g, "    ").length / 2);
    if (m[4]) return { ...line, kind: "task", level, checked: m[5] !== " ", box: prefix + m[0].indexOf("[") + 1, prefix: prefix + m[0].length };
    return { ...line, kind: ordered ? "number" : "bullet", level, prefix: prefix + m[0].length, hidden: !ordered };
  }
  return line;
}

// Parsed once for each line that exists: unchanged lines are the same nodes.
const parsed = new WeakMap();
function lineOf(node) {
  let line = parsed.get(node);
  if (!line) {
    const text = node.textContent;
    line = {
      text, ...lineKind(text), fence: FENCE.exec(text), separator: SEPARATOR.test(text),
      pipe: text.includes("|"),
    };
    parsed.set(node, line);
  }
  return line;
}

const inlined = new WeakMap();
function inlineOf(node, line) {
  let found = inlined.get(node);
  if (!found) {
    found = parseInline(line.text, line.prefix);
    // The closing #s of a heading are marks too.
    const tail = line.kind === "heading" && line.text.length <= LONGEST && /(^|[ \t]+)#+[ \t]*$/.exec(line.text.slice(line.prefix));
    if (tail) found.hide.push([line.prefix + tail.index, line.text.length]);
    inlined.set(node, found);
  }
  return found;
}

// The cells of a table row, as ranges of the line.
function cellsOf(text) {
  const cuts = [];
  for (let i = 0; i < text.length; i++) {
    if (text[i] === "\\") i++;
    else if (text[i] === "|") cuts.push(i);
  }
  const edges = [-1, ...cuts, text.length];
  const cells = edges.slice(1).map((to, i) => ({ from: edges[i] + 1, to }));
  // Nothing before a leading pipe or after a trailing one.
  if (cells.length > 1 && !text.slice(cells[0].from, cells[0].to).trim()) cells.shift();
  if (cells.length > 1 && !text.slice(cells.at(-1).from, cells.at(-1).to).trim()) cells.pop();
  return cells.map(({ from, to }) => {
    while (from < to && /\s/.test(text[from])) from++;
    while (to > from && /\s/.test(text[to - 1])) to--;
    return { from, to };
  });
}

// Every line with what it means where it stands (in a fence, in a table).
const read = new WeakMap();
export function lines(doc) {
  if (read.has(doc)) return read.get(doc);
  const list = [];
  let fence = null, pos = 0, opened = -1;
  for (let index = 0; index < doc.childCount; index++) {
    const node = doc.child(index);
    const line = lineOf(node);
    const entry = { node, line, pos, kind: line.kind, table: null };
    pos += node.nodeSize;
    if (fence) {
      const end = line.fence && line.fence[1][0] === fence[0] && line.fence[1].length >= fence.length && !line.fence[2].trim();
      entry.kind = end ? "fence-end" : "code";
      if (end) fence = null;
    } else if (line.fence) {
      fence = line.fence[1];
      entry.kind = "fence";
      opened = /^\s*mermaid(\s|$)/i.test(line.fence[2]) ? index : -1;
    }
    list.push(entry);
    // A finished block of a diagram: its lines know where it begins and ends.
    if (entry.kind === "fence-end" && opened >= 0) {
      const block = { first: opened, last: index };
      for (let i = opened; i <= index; i++) list[i].diagram = block;
      opened = -1;
    }
  }
  for (let i = 1; i < list.length; i++) {
    const head = list[i - 1], rule = list[i];
    if (!rule.line.separator || head.table || head.kind !== "p" || !head.line.pipe || !["p", "rule"].includes(rule.kind)) continue;
    const rows = [head];
    let end = i + 1;
    while (end < list.length && list[end].line.pipe && list[end].kind === "p") rows.push(list[end++]);
    const widths = [];
    for (const row of rows) {
      cellsOf(row.line.text).forEach((cell, c) => (widths[c] = Math.min(40, Math.max(widths[c] || 3, cell.to - cell.from))));
    }
    const aligns = cellsOf(rule.line.text).map(({ from, to }) => {
      const cell = rule.line.text.slice(from, to);
      return cell.endsWith(":") ? (cell.startsWith(":") ? "center" : "right") : "left";
    });
    const table = { widths, aligns, key: widths.join() + aligns.join() };
    for (const row of rows) Object.assign(row, { kind: "row", table });
    head.kind = "head";
    Object.assign(rule, { kind: "separator", table });
    i = end - 1;
  }
  read.set(doc, list);
  return list;
}

// The text of a diagram, without the fences around it.
export const diagramSource = (list, { first, last }) => list.slice(first + 1, last).map((e) => e.line.text).join("\n");

// Which characters of a line are marks, not words.
function hiddenIn(entry) {
  const { node, line, kind } = entry;
  const all = [[0, line.text.length]];
  if (kind === "code") return [];
  if (["fence", "fence-end", "separator", "rule", "blank"].includes(kind)) return all;
  if (kind === "row" || kind === "head") {
    const found = inlineOf(node, line);
    const cells = cellsOf(line.text);
    const gaps = [[0, cells[0].from], ...cells.slice(1).map((c, i) => [cells[i].to, c.from]), [cells.at(-1).to, line.text.length]];
    return [...gaps, ...found.hide].sort((a, b) => a[0] - b[0]);
  }
  // The number of a list item is shown, but not read or searched.
  return [[0, line.prefix], ...inlineOf(node, line).hide].sort((a, b) => a[0] - b[0]);
}

// The shown words of a line, as ranges of its source.
export function shownRanges(entry) {
  const ranges = [];
  let at = 0;
  for (const [from, to] of hiddenIn(entry)) {
    if (from > at) ranges.push([at, from]);
    at = Math.max(at, to);
  }
  if (at < entry.line.text.length) ranges.push([at, entry.line.text.length]);
  return ranges;
}

export function inlinePairs(entry) {
  return ["code", "fence", "fence-end", "separator", "rule", "blank"].includes(entry.kind) ? [] : inlineOf(entry.node, entry.line).pairs;
}

// ------------------------------------------------------------------ drawing

const el = (tag, className) => {
  const element = document.createElement(tag);
  element.className = className;
  return element;
};

// The cells of a rendered table row. Every piece knows its place in the line,
// so that a click lands on the right character.
function drawRow(entry, lit) {
  const { node, line, table, kind } = entry;
  const row = el("span", "md-cells");
  const found = inlineOf(node, line);
  const cells = cellsOf(line.text);
  table.widths.forEach((width, c) => {
    const cell = el("span", "md-cell" + (kind === "head" ? " md-th" : ""));
    cell.style.width = width + "ch";
    cell.style.textAlign = table.aligns[c] || "left";
    const { from, to } = cells[c] || { from: line.text.length, to: line.text.length };
    cell.dataset.at = from;
    const cuts = new Set([from, to]);
    for (const [a, b] of [...found.hide, ...found.spans.map((s) => [s.from, s.to]), ...lit.map((l) => [l.from, l.to])]) {
      for (const x of [a, b]) if (x > from && x < to) cuts.add(x);
    }
    const edges = [...cuts].sort((a, b) => a - b);
    for (let i = 0; i + 1 < edges.length; i++) {
      const a = edges[i], b = edges[i + 1];
      if (found.hide.some(([x, y]) => x <= a && b <= y)) continue;
      const classes = [...found.spans, ...lit].filter((s) => s.from <= a && b <= s.to).map((s) => s.cls);
      const piece = el("span", classes.join(" "));
      piece.textContent = line.text.slice(a, b);
      piece.dataset.at = a;
      cell.append(piece);
    }
    row.append(cell);
  });
  return row;
}

function drawBox(checked) {
  const box = el("input", "md-box");
  box.type = "checkbox";
  box.checked = checked;
  box.setAttribute("aria-label", checked ? "Done" : "Not done");
  return box;
}

// What the paragraph element of a line is given.
function lineAttrs(entry, active) {
  const { line, kind } = entry;
  const classes = ["md", "md-" + kind];
  if (kind === "heading") classes.push("md-h" + line.level);
  if (line.quote && !["code", "fence", "fence-end"].includes(kind)) classes.push("md-quote");
  if (active || line.text.length > LONGEST) classes.push("md-source");
  const attrs = { class: classes.join(" ") };
  // The "x" of a ticked box is not a letter of the line.
  if (kind === "task") attrs.dir = startsRtl(line.text.slice(line.prefix)) ? "rtl" : "ltr";
  if (["bullet", "number", "task"].includes(kind) && !active) attrs.style = `margin-inline-start: ${line.level * 1.5}em`;
  return attrs;
}

// The decorations inside a line, in its own positions.
function decorate(entry, active, lit, out) {
  const { node, line, kind } = entry;
  const start = 0, end = node.content.size;
  if (active || kind === "code" || line.text.length > LONGEST) return;
  const hide = (a, b) => a < b && out.push(Decoration.inline(start + a, start + b, { class: "md-hide" }));
  if (kind === "row" || kind === "head") {
    hide(0, line.text.length);
    const key = `${line.text}|${entry.table.key}|${kind}|${lit.map((l) => `${l.from}-${l.to}${l.cls}`).join()}`;
    out.push(Decoration.widget(end, () => drawRow(entry, lit), { key, side: 1, ignoreSelection: true }));
    return;
  }
  if (["fence", "fence-end", "separator", "rule"].includes(kind)) return hide(0, line.text.length);
  if (kind === "blank") return;
  if (line.hidden) hide(0, line.prefix);
  else out.push(Decoration.inline(start + line.prefix - line.text.slice(0, line.prefix).replace(/^[\s>]+/, "").length, start + line.prefix, { class: "md-number-mark" }));
  if (kind === "task") {
    out.push(Decoration.widget(start, () => drawBox(line.checked), { key: "box" + line.checked, side: -1, ignoreSelection: true }));
  }
  const found = inlineOf(node, line);
  for (const [a, b] of found.hide) hide(a, b);
  for (const span of found.spans) {
    if (span.from < span.to) out.push(Decoration.inline(start + span.from, start + span.to, { class: span.cls }));
  }
}

export const markdownKey = new PluginKey("markdown");

// Lines that show their source: those of the selection, while the editor has the focus.
function activeLines(state, focused) {
  if (!focused) return [1, 0];
  const { $from, $to } = state.selection;
  return [$from.index(0), Math.min($to.index(0), state.doc.childCount - 1)];
}

// A line that looks as it did keeps its decorations, so only changed ones cost.
const drawn = new WeakMap();

// The pictures of the diagrams, by the line that opens each: typing inside one
// keeps its picture. (A line that is pasted twice has two.)
const figures = new WeakMap();
function figureOf(node, nth) {
  const list = figures.get(node) || [];
  figures.set(node, list);
  return (list[nth] ||= { view: null, node });
}

// The place under a diagram's last line where its picture stands.
function diagramWidget(list, block, editing, seen) {
  const { node } = list[block.first], end = list[block.last];
  const nth = seen.get(node) || 0;
  seen.set(node, nth + 1);
  const figure = figureOf(node, nth);
  figure.picture ||= picture(() => editDiagram(figure));
  figure.picture.set(diagramSource(list, block), editing);
  return Decoration.widget(end.pos + end.node.nodeSize, (view) => {
    figure.view = view;
    return figure.picture.dom;
  }, { key: "diagram" + figure.picture.id, side: -1, stopEvent: () => true, ignoreSelection: true });
}

// A click on a picture puts the cursor into its text.
function editDiagram({ view, node }) {
  const list = lines(view.state.doc);
  const entry = list.find((e) => e.diagram && e.node === node);
  if (!entry) return;
  const inside = list[Math.min(entry.diagram.first + 1, entry.diagram.last)];
  view.focus();
  view.dispatch(view.state.tr.setSelection(TextSelection.create(view.state.doc, inside.pos + 1)).scrollIntoView());
}

function draw(state, previous, focused, frozen, lit) {
  const list = lines(state.doc);
  const [first, last] = frozen && previous ? previous.active : activeLines(state, focused);
  const starts = [], inner = [], outer = [], seen = new Map();
  list.forEach((entry, i) => {
    const { node, pos, table, diagram } = entry;
    // With the cursor anywhere in a diagram, all its lines show.
    const editing = diagram && diagram.first <= last && diagram.last >= first;
    const active = editing || (i >= first && i <= last);
    const marks = (table && lit(i)) || [];
    // Most lines are in no table: nothing to put together for those.
    let key = entry.kind;
    if (active) key += "!";
    if (diagram) key += "d";
    if (table) key += table.key + marks.map((m) => `${m.from}-${m.to}${m.cls}`);
    let made = drawn.get(node);
    if (made?.key !== key) {
      const decorations = [];
      decorate(entry, active, marks, decorations);
      const attrs = lineAttrs(entry, active);
      if (diagram) attrs.class += active ? " md-diagram-line" : " md-diagram-line md-diagram-hidden";
      made = { key, attrs, set: decorations.length ? DecorationSet.create(node, decorations) : undefined };
      drawn.set(node, made);
    }
    starts.push(pos);
    inner.push(made.set);
    if (made.node?.from !== pos) made.node = Decoration.node(pos, pos + node.nodeSize, made.attrs);
    outer.push(made.node);
    if (diagram?.last === i) outer.push(diagramWidget(list, diagram, editing, seen));
  });
  return { decorations: new LineDecorations(starts, inner, outer), active: [first, last], focused, frozen };
}

// The source place of a point inside a rendered table row.
function placeInRow(event, row) {
  const caret = document.caretPositionFromPoint?.(event.clientX, event.clientY);
  const range = !caret && document.caretRangeFromPoint?.(event.clientX, event.clientY);
  const node = caret?.offsetNode ?? range?.startContainer;
  const offset = caret?.offset ?? range?.startOffset;
  const piece = node?.nodeType === Node.TEXT_NODE && node.parentElement.closest("[data-at]");
  if (piece && row.contains(piece)) return +piece.dataset.at + offset;
  const cell = event.target.closest("[data-at]") || row.querySelector("[data-at]");
  const last = cell.lastElementChild;
  return last ? +last.dataset.at + last.textContent.length : +cell.dataset.at;
}

// The index of the line whose DOM element this is in.
function lineAt(view, dom) {
  const element = dom.closest?.("p.md");
  if (!element) return -1;
  return view.state.doc.resolve(view.posAtDOM(element, 0)).index(0);
}

const HIDDEN = ["row", "head", "separator", "rule", "fence", "fence-end"];

// Native cursor movement cannot enter a line whose text is not shown.
function arrow(view, key) {
  const { selection, doc } = view.state;
  if (!selection.empty) return false;
  const { $head } = selection;
  const vertical = key === "ArrowUp" || key === "ArrowDown";
  const by = key === "ArrowUp" || key === "ArrowLeft" ? -1 : 1;
  const index = $head.index(0) + by;
  if (index < 0 || index >= doc.childCount) return false;
  if (!view.endOfTextblock(vertical ? (by < 0 ? "up" : "down") : (by < 0 ? "left" : "right"))) return false;
  const list = lines(doc);
  const entry = list[index];
  // Nor can the native movement get past a picture.
  if (!HIDDEN.includes(entry.kind) && !entry.diagram && !list[$head.index(0)].diagram) return false;
  const size = entry.node.content.size;
  const offset = vertical ? Math.min($head.parentOffset, size) : by < 0 ? size : 0;
  view.dispatch(view.state.tr.setSelection(TextSelection.create(doc, entry.pos + 1 + offset)).scrollIntoView());
  return true;
}

function toggleTask(view, index) {
  const entry = lines(view.state.doc)[index];
  if (entry?.kind !== "task") return;
  const at = entry.pos + 1 + entry.line.box;
  view.dispatch(view.state.tr.insertText(entry.line.checked ? " " : "x", at, at + 1));
}

// litRanges: of a state, the highlighted ranges by line, which table rows draw
// themselves.
export function markdownPlugin(litRanges) {
  return new Plugin({
    key: markdownKey,
    state: {
      init: (_, state) => draw(state, null, false, false, litRanges(state)),
      apply(tr, previous, _, state) {
        const meta = tr.getMeta(markdownKey) || {};
        const focused = meta.focused ?? previous.focused;
        const frozen = meta.frozen ?? previous.frozen;
        return draw(state, previous, focused, frozen, litRanges(state));
      },
    },
    props: {
      decorations: (state) => markdownKey.getState(state).decorations,
      handleKeyDown: (view, event) =>
        event.key.startsWith("Arrow") && !event.shiftKey && !event.altKey && !event.metaKey && !event.ctrlKey && arrow(view, event.key),
      handleDOMEvents: {
        focus: (view) => void view.dispatch(view.state.tr.setMeta(markdownKey, { focused: true })),
        blur: (view) => void view.dispatch(view.state.tr.setMeta(markdownKey, { focused: false, frozen: false })),
        mousedown(view, event) {
          if (event.button !== 0) return false;
          if (event.target.classList.contains("md-box")) {
            event.preventDefault();
            toggleTask(view, lineAt(view, event.target));
            return true;
          }
          const row = event.target.closest(".md-cells");
          if (row) {
            event.preventDefault();
            const entry = lines(view.state.doc)[lineAt(view, row)];
            const at = entry.pos + 1 + placeInRow(event, row);
            view.focus();
            view.dispatch(view.state.tr.setSelection(TextSelection.create(view.state.doc, at)));
            return true;
          }
          // Marks appearing under the pointer would move the text being
          // clicked, so the lines stay as they are until the button is let go.
          view.dispatch(view.state.tr.setMeta(markdownKey, { frozen: true }));
          // A drag ends without a "mouseup".
          const letGo = new AbortController();
          for (const type of ["mouseup", "dragend", "drop"]) {
            addEventListener(type, () => {
              letGo.abort();
              setTimeout(() => {
                if (!view.isDestroyed && markdownKey.getState(view.state)?.frozen) {
                  view.dispatch(view.state.tr.setMeta(markdownKey, { frozen: false }));
                }
              });
            }, { capture: true, signal: letGo.signal });
          }
          return false;
        },
        // Links are never opened.
        click: (view, event) => void (event.target.closest("a") && event.preventDefault()),
      },
    },
  });
}
