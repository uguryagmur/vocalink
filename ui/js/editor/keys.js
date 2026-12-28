// What the keys do while writing. Everything else is in actions.js.

import { baseKeymap, keymap, redo, toggleMark, undo } from "../../vendor/prosemirror.js";
import { schema } from "./schema.js";

// Splits the paragraph at the cursor. After a heading or a title the writing
// goes on in normal text.
export function splitParagraph(tr, mode) {
  if (!tr.selection.empty) tr.deleteSelection();
  const { $head } = tr.selection;
  const node = $head.parent;
  const atEnd = $head.parentOffset === node.content.size;
  const attrs = atEnd && node.attrs.style !== "p" ? { style: "p", align: node.attrs.align } : node.attrs;
  const marks = tr.storedMarks || (mode === "rich" ? $head.marks() : []);
  tr.split($head.pos, 1, [{ type: schema.nodes.paragraph, attrs }]);
  return tr.ensureMarks(marks);
}

export function keys(mode) {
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
  const marks = mode === "rich"
    ? { "Mod-b": toggleMark(schema.marks.b), "Mod-i": toggleMark(schema.marks.i), "Mod-u": toggleMark(schema.marks.u) }
    : {};
  return [keymap({ ...history, ...marks, Enter: enter, "Shift-Enter": lineBreak }), keymap(baseKeymap)];
}
