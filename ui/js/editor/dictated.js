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

// What stands where dictated words will go: `over` a range that they replace, or
// after the selection. `stopped`: the words dictated last end there with a full
// stop that only the speech model put. `fresh`: what goes there continues
// nothing. `around`: some of the text before.
export function seam(session, state, over) {
  const { doc, selection } = state;
  const $from = doc.resolve(over ? over.from : selection.to), $to = doc.resolve(over ? over.to : selection.to);
  if (!$from.parent.isTextblock || !$to.parent.isTextblock) return null;
  // A cough in between ends no sentence.
  const last = session.dictated.findLast((p) => !p.empty);
  const text = before($from);
  return {
    before: text, after: after($to), old: over ? doc.textBetween(over.from, over.to, " ", " ") : "",
    // A line of its own begins, or a title goes on.
    fresh: /\n\s*$/.test(text) || /^(title|h\d)$/.test($from.parent.attrs.style) || (session.mode === "markdown" && /^#{1,6} /.test(text)),
    stopped: Boolean(last?.stop && last.after.eq(doc) && last.end === text.trimEnd()),
    around: doc.textBetween(Math.max(0, $from.pos - 4000), $from.pos, "\n", " "),
  };
}

// '\n' in the text is a line break and '\u2029' a new paragraph. Returns why
// nothing was written, or "". `over`: the selection is replaced. `drop`: the full
// stop of the passage before goes. `stop`: the one at the end of `text` is the
// speech model's own.
export function insertDictated(session, state, text, commit, { over = false, drop = false, stop = false } = {}) {
  text = text.replace(/^[ \t]+|[ \t]+$/g, "");
  if (!text) {
    wroteNothing(session);
    return "Nothing was written.";
  }
  const last = session.dictated.findLast((p) => !p.empty);
  const tr = state.tr;
  let marks = state.storedMarks;
  if (over && !state.selection.empty) {
    // New words look like the first of those they replace.
    const { $from, $to } = state.selection;
    marks ||= $from.parent.isTextblock ? $from.marksAcross($to) : null;
    tr.deleteSelection();
    if (!tr.selection.empty || !tr.selection.$head.parent.isTextblock) tr.setSelection(TextSelection.near(tr.selection.$from));
  } else {
    // A selection made while the words were on their way is not replaced.
    tr.setSelection(TextSelection.near(state.doc.resolve(state.selection.to), -1));
  }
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
      const goesOn = drop && !i;
      let [old = "", stops = "", closers = ""] = ((mark || goesOn) && last?.after.eq(state.doc) && last.end === previous && previous.match(END_MARKS)) || [];
      if (goesOn && old && !mark) {
        if (closers || !/^(?:\.{1,3}|…)$/.test(stops) || /\p{L}\.\p{L}\.$/u.test(previous)) old = "";
      } else if (old) {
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
    end: before(tr.selection.$head).replace(/ +$/, ""), from, to: tr.selection.head, stop,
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
