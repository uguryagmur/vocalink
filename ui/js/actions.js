// The one list of everything the user can do. Buttons, keys, the command
// palette, the voice assistant and its tests are all made from it.
//
// Beyond the contract an entry may have:
//   variants: [{ title, keys, args }]   more keys, each running it with arguments
//   base: false                         only the variants are listed: it needs one
//   mac: [...]                          keys on a Mac, where they differ
//   word, wordMac: [...]                keys with "Use Word's keys" switched on
//                                       (variants have the same four fields)
//   edits: true                         changes the text: its keys do nothing in a
//                                       field of the page
//   group                               its heading in the shortcut list
//   confirm(app, args) -> question      asked first when it comes from the voice
//   revert(app, args) -> fn             how the voice takes back what is not a change
//                                       of the text (those are taken back with Undo)
//   would(args)                         what the voice would do, in words: offered
//                                       when it is not sure it was meant
//   on: "text" | "document"             what revert needs: its document shown and
//                                       unchanged, or only shown
//   run(app, args, voice)               `voice`: set when spoken, {ticket} of the
//                                       passage. Then what did not happen is thrown,
//                                       so that the card says it
//
// The assistant was measured with the `voice` entries below, in this order:
// experiments/assistant/tools.json is made from them by
//   python tests/ui/voice.py --write-tools
// and a test says when the two differ. Change a description only with a new
// measurement (experiments/assistant).
//
// The entries are in actions/, by subject. A new one goes there and its id
// below: the order is that of the palette and of the assistant's tools.

import documents from "./actions/documents.js";
import format from "./actions/format.js";
import speaking from "./actions/speaking.js";
import app from "./actions/app.js";
import text from "./actions/text.js";

export { openLink, reopen, stateOf } from "./actions/base.js";

// The headings of the shortcut list, in its order, and what stands under each.
export const GROUPS = {
  "Documents": "new_document open_document save save_as export print close_document next_tab previous_tab switch_document rename_document library versions",
  "Editing": "undo redo repeat find replace_text find_next go_to_place paste_plain move_up move_down delete select count_words insert_date nbsp nbhyphen",
  "Letters": "bold italic underline strikethrough subscript superscript grow_font shrink_font grow_font_point shrink_font_point clear_format all_caps change_case link copy_format paste_format format",
  "Paragraphs": "style align list indent_more indent_less line_spacing page_break",
  "Speaking and listening": "toggle_dictation undo_dictated write_down stop_dictating read_aloud stop_reading pause_reading read_next read_previous read_faster read_slower",
  "VocalInk": "palette sidebar settings models shortcuts setup theme focus_mode go_to_card quit",
};
const groups = new Map(Object.entries(GROUPS).flatMap(([group, ids]) => ids.split(" ").map((id) => [id, group])));

export const actions = [];
export const action = (entry) => actions.push({ palette: false, group: groups.get(entry.id) || "VocalInk", ...entry });

// What the browser and the page do by themselves, for the shortcut list.
export const builtIn = [
  ["Editing", "Select everything", ["mod+A"]],
  ["Editing", "Copy", ["mod+C"]],
  ["Editing", "Cut", ["mod+X"]],
  ["Editing", "Paste", ["mod+V"]],
  ["Editing", "Delete the word before", ["mod+Backspace"], ["alt+Backspace"]],
  ["Editing", "Delete the word after", ["mod+Delete"], ["alt+Delete"]],
  ["Editing", "Non-breaking space", [], ["alt+Space"]],
  ["Editing", "Start of the document", ["mod+Home"], ["mod+ArrowUp"]],
  ["Editing", "End of the document", ["mod+End"], ["mod+ArrowDown"]],
  ["Editing", "Start of the line", ["Home"], ["mod+ArrowLeft"]],
  ["Editing", "End of the line", ["End"], ["mod+ArrowRight"]],
  ["Editing", "One screen up", ["PageUp"]],
  ["Editing", "One screen down", ["PageDown"]],
  ["Paragraphs", "New paragraph or list item", ["Enter"]],
  ["Paragraphs", "New line in the same paragraph", ["shift+Enter"]],
  ["Paragraphs", "In a list: one level in (Esc first to leave the page instead)", ["Tab"]],
  ["Paragraphs", "In a list: one level out", ["shift+Tab"]],
].map(([group, title, keys, mac = keys]) => ({ group, title, keys, mac }));

// Every action, in order.
const ORDER = [
  "delete replace rewrite compose diagram format style align list change_case move select go_to ",
  "insert_text undo redo read_aloud stop_reading stop_dictating new_document open_document save ",
  "close_document switch_document find set_language count_words answer save_as export print ",
  "rename_document next_tab previous_tab toggle_dictation undo_dictated bold italic underline ",
  "strikethrough subscript superscript grow_font shrink_font grow_font_point shrink_font_point ",
  "clear_format copy_format paste_format paste_plain indent_more indent_less line_spacing page_break ",
  "link repeat replace_text find_next go_to_place move_up move_down nbsp nbhyphen insert_date ",
  "pause_reading read_next read_previous read_faster read_slower palette library sidebar versions ",
  "settings models shortcuts setup theme focus_mode quit write_down go_to_card",
].join("").split(" ");
const entries = new Map([text, format, documents, speaking, app].flat().map((entry) => [entry.id, entry]));
for (const id of ORDER) action(entries.get(id));

export const byId = (id) => actions.find((a) => a.id === id);

// What the assistant may use, as it is told.
export const tools = (app) => actions.filter((a) => a.voice).map((a) => {
  const { description, parameters } = a.voice;
  return { name: a.id, description, parameters: typeof parameters === "function" ? parameters(app) : parameters };
});
