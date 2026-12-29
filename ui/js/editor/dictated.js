// Puts spoken text in place and takes it back. A session remembers its own
// passages in `dictated`.

import { TextSelection, closeHistory, undo, redo } from "../../vendor/prosemirror.js";
import { schema } from "./schema.js";
import { splitParagraph } from "./keys.js";
import { leafText } from "./sentences.js";

// Punctuation that belongs to the word before it, and marks that the next word belongs to.
const CLOSING = /^[.,;:!?…)\]}”’»]/;
const OPENING = /([\s([{“‘«—-]|(^|\s)["'])$/;
// Sentence punctuation, and such a mark at the end of a text, maybe inside quotes.
const MARKS = /^[.,;:!?…]+/;
// Japanese and Chinese punctuation takes the room of a space itself.
const WIDE = /[\u3000-\u303f\uff01-\uff0f\uff1a-\uff20\uff3b-\uff40\uff5b-\uff65]$/;
const END_MARKS = /([.,;:!?…]+)([”’"'»)\]]*)$/;

// The text of the paragraph before and after a place, line breaks included.
const before = ($pos) => leafText($pos.parent).slice(0, $pos.parentOffset).replace(/\u00a0/g, " ");
const after = ($pos) => leafText($pos.parent).slice($pos.parentOffset).replace(/\u00a0/g, " ");

// A new paragraph. In Markdown that takes an empty line in between.
function newParagraph(tr, mode) {
  if (mode !== "markdown") return splitParagraph(tr, mode);
  const { $head } = tr.selection;
  const index = $head.index(0);
  const empty = (i) => i < 0 || !tr.doc.child(i).content.size;
  if (!$head.parent.content.size) {
    if (!empty(index - 1)) splitParagraph(tr, mode);
    return;
  }
  const first = !$head.parentOffset;
  splitParagraph(tr, mode);
  if (!first || !empty(index - 1)) splitParagraph(tr, mode);
}

// '\n' in the text is a line break and '\u2029' a new paragraph. Returns why
// nothing was written, or "".
export function insertDictated(session, state, text, commit) {
  text = text.replace(/^[ \t]+|[ \t]+$/g, "");
  if (!text) {
    wroteNothing(session);
    return "Nothing was written.";
  }
  const last = session.dictated.findLast((p) => !p.empty);
  const tr = state.tr;
  // Dictation never replaces a selection: it goes after it.
  tr.setSelection(TextSelection.near(state.doc.resolve(state.selection.to), -1));
  const marks = state.storedMarks;
  let from = tr.selection.head;
  const parts = text.split(/(\n|\u2029)/);
  parts.forEach((part, i) => {
    const track = tr.steps.length;
    if (part === "\n") {
      if (session.mode === "rich") tr.replaceSelectionWith(schema.nodes.hard_break.create());
      else splitParagraph(tr, session.mode);
    } else if (part === "\u2029") {
      newParagraph(tr, session.mode);
    } else {
      part = part.trim();
      if (!part) return;
      const $head = tr.selection.$head;
      let previous = before($head);
      const attaches = CLOSING.test(part) || part.startsWith("—");
      const spaces = attaches ? previous.length - previous.replace(/ +$/, "").length : 0;
      if (attaches) previous = previous.replace(/ +$/, "");
      // A spoken mark replaces the one the speech model ended the last passage
      // with, rather than doubling it.
      const mark = part.match(MARKS)?.[0];
      let [old = "", stops = "", closers = ""] = (mark && last?.after.eq(state.doc) && last.end === previous && previous.match(END_MARKS)) || [];
      if (old) {
        // "p.m." keeps its period, and "“Really?”" its question mark.
        const abbreviation = stops === "." && /\p{L}\.\p{L}\.$/u.test(previous);
        if ((closers && (/[?!]/.test(stops) || mark === ".")) || (abbreviation && mark === ".")) {
          part = part.slice(mark.length).trim();
          old = "";
        } else if (abbreviation) old = "";
        else part = mark + closers + part.slice(mark.length);
      }
      if (!part) return;
      const head = tr.selection.head;
      const remove = spaces + old.length;
      if (remove) tr.delete(head - remove, head);
      previous = previous.slice(0, previous.length - old.length);
      const space = previous && !CLOSING.test(part) && !part.startsWith("—") && !OPENING.test(previous) && !WIDE.test(previous);
      const glued = i === parts.length - 1 && !OPENING.test(part) && !WIDE.test(part) && /^[\p{L}\p{N}“]/u.test(after(tr.selection.$head));
      const at = tr.selection.head;
      from = Math.min(from, at);
      tr.insert(at, schema.text((space ? " " : "") + part + (glued ? " " : ""), marks || tr.doc.resolve(at).marks()));
    }
    for (const map of tr.mapping.maps.slice(track)) from = map.map(from, -1);
  });
  if (tr.doc.eq(state.doc)) {
    wroteNothing(session);
    return "Nothing was written.";
  }
  const passage = {
    before: state.doc, after: tr.doc, selection: state.selection.getBookmark(),
    end: before(tr.selection.$head).replace(/ +$/, ""), from, to: tr.selection.head,
  };
  commit(tr);
  session.dictated = [...session.dictated.slice(-19), passage];
  return "";
}

// What was said last left no text (noise, or words not understood). "Scratch
// that" must then not take the words before it without saying so.
export function wroteNothing(session) {
  if (session.dictated.length && !session.dictated.at(-1).empty) session.dictated.push({ empty: true });
}

// Takes back exactly the last dictated passage. Returns why not, if it cannot.
export function undoDictated(session, view) {
  const passage = session.dictated.at(-1);
  if (!passage) return "There are no dictated words that can be taken back.";
  if (passage.empty) {
    session.dictated.pop();
    return "Nothing was written from what you said last, so nothing was removed. Say it again to remove the words before that.";
  }
  if (!view.state.doc.eq(passage.after)) {
    return "The page was changed after your last dictated words, so they were not removed. Please delete them by hand.";
  }
  session.dictated.pop();
  const dispatch = (tr) => view.dispatch(tr);
  // Undo keeps ⌘Z working as usual. Should it give something else, take it back.
  if (undo(view.state, dispatch) && !view.state.doc.eq(passage.before)) redo(view.state, dispatch);
  const tr = view.state.tr;
  restore(tr, passage.before);
  dispatch(closeHistory(tr.setSelection(passage.selection.resolve(tr.doc))));
  return "";
}

// Makes the document of `tr` the same as `doc`, replacing only from the first
// difference to the last: all other places stay where they are.
export function restore(tr, doc) {
  const from = tr.doc.content.findDiffStart(doc.content);
  if (from === null) return tr;
  let { a, b } = tr.doc.content.findDiffEnd(doc.content);
  // Where text repeats, the two ends can cross.
  const over = from - Math.min(a, b);
  if (over > 0) [a, b] = [a + over, b + over];
  return tr.replace(from, a, doc.slice(from, b));
}

// The last passage was undone by other means: it is not the last any more.
export function forgetUndone(session, before, after) {
  const passage = session.dictated.at(-1);
  if (passage && !passage.empty && passage.before.eq(before) && passage.after.eq(after)) session.dictated.pop();
}

// Whether a quotation is still open where the next words will go.
export function quoteOpen(state) {
  const $pos = state.selection.$to;
  let text = before($pos);
  for (let i = $pos.index(0) - 1; i >= 0 && !/[“”]/.test(text); i--) text = state.doc.child(i).textContent;
  return text.lastIndexOf("“") > text.lastIndexOf("”");
}
