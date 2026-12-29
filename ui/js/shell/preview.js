// A small picture of a page: the first lines of a document in their own style.

import { h } from "../core/dom.js";
import { WORDS } from "../editor/sentences.js";

const LINES = 9;

const text = (block) => block.runs.map((r) => r.text).join("");
export const countWords = (blocks) => blocks.reduce((n, b) => n + (text(b).match(WORDS)?.length || 0), 0);

// Markdown is shown as it reads, without its marks.
function markdown(line) {
  const mark = /^\s*(#{1,6}\s|>\s?|[-*+]\s(\[[ x]\]\s)?|\d+[.)]\s)/.exec(line)?.[0] || "";
  const words = line.slice(mark.length).replace(/\*\*|__|~~|`|(?<!\w)[*_]|[*_](?!\w)/g, "").replace(/!?\[([^\]]*)\]\([^)]*\)/g, "$1");
  const kind = mark.trim();
  return h("p", {
    class: kind.startsWith("#") ? (kind.length === 1 ? "h1" : "h2") : "",
    "data-mark": /^[-*+]/.test(kind) ? "•" : /^\d/.test(kind) ? kind : null,
  }, words);
}

function rich(block, number) {
  const list = block.list?.kind;
  return h("p", {
    class: [block.style !== "p" && block.style, block.align].filter(Boolean).join(" "),
    "data-mark": list === "bullet" ? "•" : list === "number" ? number + "." : null,
  }, block.runs.map((r) => {
    const style = [r.b && "font-weight:bold", r.i && "font-style:italic", r.u && "text-decoration:underline"].filter(Boolean).join(";");
    return style ? h("span", { style }, r.text) : r.text;
  }));
}

// blocks, mode and font of a document; only the beginning is drawn.
export function preview({ blocks, mode, settings }) {
  let number = 0;
  const lines = [];
  for (const block of blocks) {
    number = block.list?.kind === "number" ? number + 1 : 0;
    if (!text(block).trim() || /^\s*(```|\|?\s*:?-{3})/.test(mode === "markdown" ? text(block) : "")) continue;
    lines.push(mode === "markdown" ? markdown(text(block)) : rich(block, number));
    if (lines.length === LINES) break;
  }
  const el = h("span", { class: "preview " + mode, "aria-hidden": "true", dir: "auto" }, lines);
  if (mode === "rich" && settings?.font) el.style.fontFamily = `"${settings.font}", serif`;
  return el;
}
