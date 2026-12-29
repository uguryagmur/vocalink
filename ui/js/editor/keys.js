// What the keys do while writing. Everything else is in actions.js.

import { baseKeymap, keymap, redo, undo } from "../../vendor/prosemirror.js";
import { HAS_RTL, schema } from "./schema.js";
import { autoList, listKeys, numbering } from "./lists.js";

// Splits the paragraph at the cursor. After a heading or a title the writing
// goes on in normal text.
export function splitParagraph(tr, mode) {
  if (!tr.selection.empty) tr.deleteSelection();
  const { $head } = tr.selection;
  const node = $head.parent;
  const atEnd = $head.parentOffset === node.content.size;
  const attrs = atEnd && node.attrs.style !== "p" ? { ...node.attrs, style: "p" } : node.attrs;
  const marks = tr.storedMarks || (mode === "rich" ? $head.marks() : []);
  // As saved: what moves to the new paragraph is right to left only by its own
  // letters. An empty one then follows what is typed. At the very start the text
  // moves down as a whole and stays as it was.
  const moved = node.textContent.slice($head.parentOffset);
  const free = attrs.rtl === true && ($head.parentOffset > 0 || atEnd) && !HAS_RTL.test(moved);
  tr.split($head.pos, 1, [{ type: schema.nodes.paragraph, attrs: free ? { ...attrs, rtl: null } : attrs }]);
  return tr.ensureMarks(marks);
}

// toggle(mark) is the editor's: bold and friends work without the rest of the page.
export function keys(mode, toggle) {
  const enter = (state, dispatch) => {
    dispatch?.(splitParagraph(state.tr, mode).scrollIntoView());
    return true;
  };
  const lineBreak = mode === "rich"
    ? (state, dispatch) => {
      dispatch?.(state.tr.replaceSelectionWith(schema.nodes.hard_break.create(), true).scrollIntoView());
      return true;
    }
    : enter;
  const history = { "Mod-z": undo, "Shift-Mod-z": redo, "Mod-y": redo };
  const marks = Object.fromEntries(["b", "i", "u"].map((mark) => [`Mod-${mark}`, () => toggle(mark) || true]));
  const list = listKeys(mode);
  return [
    list.watch,
    keymap({ ...history, ...marks, "Shift-Enter": lineBreak }),
    keymap(list.bindings),
    keymap({ Enter: enter }),
    keymap(baseKeymap),
    ...(mode === "rich" ? [numbering(), autoList()] : []),
  ];
}
