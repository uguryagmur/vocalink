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
//   history: true                       goes through the history itself, so it is never
//                                       made one Undo step with others
//   on: "text" | "document"             what revert needs: its document shown and
//                                       unchanged, or only shown
//   run(app, args, voice)               `voice`: set when spoken, {ticket} of the
//                                       passage. Then what did not happen is thrown,
//                                       so that the card says it
//
// And always both of these, or tests/ui/voice/reach.py fails:
//   effect: "view" | "text" | "document" | "outside"
//                                       outside: it leaves the app (print, export,
//                                       quit, links). The voice always asks first.
//   how the assistant may use it, in one of four ways:
//     voice: {description, parameters}  told to it with every instruction
//     ai: {does, parameters}            told only when the wish was none of those
//                                       (`others` below); one line
//     ai: {as, args}                    the same as that action with these arguments
//     ai: {never}                       why not: said to the user. For what changes
//                                       the network, services, keys and addresses, or
//                                       deletes for good
//
// The assistant was measured with the `voice` entries below, in this order:
// experiments/assistant/tools.json is made from them by
//   python tests/ui/voice.py --write-tools
// (others.json, of the second step, too)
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
import { options } from "./core/options.js";

// AI Editing brings its own; the page works without it.
const editing = await import("./actions/editing.js").then((m) => m.default, () => []);

import { stateOf } from "./actions/base.js";
export { openLink, reopen, sameAs, stateOf } from "./actions/base.js";

// The headings of the shortcut list, in its order, and what stands under each.
export const GROUPS = {
  "Documents": "new_document open_document save save_as export print close_document delete_document trash recordings move_tab next_tab previous_tab switch_document rename_document library versions",
  "Editing": "undo redo repeat find replace_text find_next go_to_place paste_plain move_up move_down delete select count_words insert_date nbsp nbhyphen",
  "Letters": "bold italic underline strikethrough subscript superscript grow_font shrink_font grow_font_point shrink_font_point letters clear_format all_caps change_case link copy_format paste_format format",
  "Paragraphs": "style align list indent_more indent_less line_spacing page_break",
  "Speaking and listening": "toggle_dictation undo_dictated write_down stop_dictating read_aloud stop_reading pause_reading read_next read_previous read_faster read_slower",
  "VocalInk": "palette sidebar settings models shortcuts setup theme focus_mode set_option own_command measure_model go_to_card quit",
  "AI Editing": "edit_with_ai next_change previous_change accept_change reject_change accept_all_changes reject_all_changes stop_editing rulesets make_rules copy_rules change_rules delete_rules",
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
  "settings models shortcuts setup theme focus_mode quit write_down go_to_card ",
  "delete_document trash recordings move_tab letters set_option own_command measure_model",
].join("").split(" ");
const entries = new Map([text, format, documents, speaking, app].flat().map((entry) => [entry.id, entry]));
for (const id of ORDER) action(entries.get(id));
for (const entry of editing) action(entry);

export const byId = (id) => actions.find((a) => a.id === id);

// The last tool of the first step: it asks the second.
export const OTHER = {
  name: "other_command",
  description: "Anything else the app can do: its look and settings, fonts and spacing, today's date, page breaks, save as or export another kind of file, print, rename, earlier versions, quit. what: the wish in the user's words.",
  parameters: { type: "object", properties: { what: { type: "string" } }, required: ["what"] },
};

// What the assistant may use, as it is told.
export const tools = (app) => [...actions.filter((a) => a.voice).map((a) => {
  const { description, parameters } = a.voice;
  return { name: a.id, description, parameters: typeof parameters === "function" ? parameters(app) : parameters };
}), OTHER];

// ------------------------------------------------------------------ the second step

const NOTHING = { type: "object", properties: {}, required: [] };
const SET = "set_";
// More values than this are left to the words of the user, and looked up.
const FEW = 13;

async function valueOf(app, option, cloud) {
  if (option.kind === "number") {
    const [minimum, maximum] = await option.values(app);
    return { type: "integer", minimum, maximum };
  }
  const values = option.kind || option.lookup || (cloud && option.private) ? [] : await option.values(app);
  if (!values.length || values.length > FEW) return { type: "string" };
  // Words where the value is a code or an id; steps first, they are said most.
  return { enum: [...(option.steps || []), ...values.map(([v, words]) => (v.length > 1 || !Number.isNaN(+v) ? v : words))] };
}

// What the user alone may do, one name for each reason: [name, reason, titles].
function refusals() {
  const found = new Map();
  for (const { id, title, ai } of [...actions, ...options]) {
    if (!ai?.never) continue;
    const known = found.get(ai.never);
    if (known) known[2].push(title);
    else found.set(ai.never, ["cannot_" + id, ai.never, [title]]);
  }
  return [...found.values()];
}

// The other functions and settings, as the assistant is told in the second step.
// The same whatever is open, so that a model reads it once. `cloud`: told to a
// service, which gets no names the user has given and nothing about the computer.
export async function others(app, cloud = false) {
  const list = [];
  for (const { id, ai } of actions) {
    if (!ai?.does || id === "set_option") continue;
    const parameters = typeof ai.parameters === "function" ? await ai.parameters(app, cloud) : ai.parameters;
    list.push({ name: id, description: ai.does, parameters: parameters || NOTHING });
  }
  for (const option of options) {
    if (option.ai) continue;
    const { id, title, about } = option;
    list.push({ name: SET + id, description: about ? `${title}: ${about}.` : `${title}.`,
      parameters: { type: "object", properties: { value: await valueOf(app, option, cloud) }, required: ["value"] } });
  }
  for (const [name, , titles] of refusals()) {
    const network = name === "cannot_network" ? "Going online, services, API keys, addresses: " : "";
    list.push({ name, description: `${network}${titles.join("; ")}.`, parameters: NOTHING });
  }
  list.push({ name: "none_of_these", description: "Nothing in this list does what the user wants.", parameters: NOTHING });
  return list;
}

// The calls of the second step as calls of actions. Throws what is said to the
// user when it cannot be done.
export function understood(calls) {
  const reasons = new Map(refusals().map(([name, why]) => [name, why]));
  return calls.map(({ tool, args = {} }) => {
    if (reasons.has(tool)) throw new Error(reasons.get(tool));
    if (byId(tool)?.voice || byId(tool)?.ai?.does) return { tool, args };
    const id = tool.startsWith(SET) && tool.slice(SET.length);
    if (options.some((o) => o.id === id && !o.ai)) return { tool: "set_option", args: { option: id, value: args.value } };
    throw new Error("I do not know how to do that.");
  });
}

// Open documents, the kind of this one and what is chosen now, for the second step.
export function situation(app) {
  const { current, tabs } = app.docs;
  const chosen = options.filter((o) => !o.ai && !o.kind && (!o.when || o.when(app))).map((o) => `${o.id}=${o.get(app) || "default"}`);
  return [
    `documents open: ${tabs.map((d) => JSON.stringify((d.title || "Untitled").slice(0, 40))).slice(0, 8).join(", ") || "none"}`,
    current && `this one is ${current.mode === "rich" ? "rich text" : current.mode}`,
    current && `text selected: ${app.editor.textAround(1).selection ? "yes" : "no"}`,
    app.editing?.active && `suggested changes to decide on: ${app.editing.open}`,
    ...chosen,
  ].filter(Boolean).join("; ").slice(0, 1200);
}

// A wish that names a function or setting by its title needs no model: "focus
// mode", "turn on focus mode", "switch to the dark theme", "print". Null when it is
// not clear. The titles are English, so this only knows English.
const PLEASE = /^(?:(?:ok|okay|now|please|can you|could you) )+|(?: (?:please|now|for me))+$/g;
const VERB = /^(?:(open|show me|show|go to|switch on|switch off|switch to|turn on|turn off|change to|use|enable|disable|hide|start) )?(?:(?:the|my|your|this|a) )?/;
const words = (s) => s.toLowerCase().replace(/[^\p{L}\p{N}]+/gu, " ").trim();

export async function titled(app, heard) {
  const [, verb = ""] = VERB.exec(words(heard).replace(PLEASE, "")) || [];
  const rest = words(heard).replace(PLEASE, "").replace(VERB, "");
  if (!rest) return null;
  const on = /^(switch on|turn on|enable|use|show|show me)$/.test(verb) ? "on" : /^(switch off|turn off|disable|hide)$/.test(verb) ? "off" : null;
  for (const option of options) {
    const names = [words(option.title), words(option.id)];
    // What the user alone may change is answered the same way whoever understood it.
    if (option.ai?.never && names.includes(words(heard).replace(PLEASE, ""))) return [{ tool: "cannot_" + option.id }];
    if (option.ai || option.kind || option.lookup) continue;
    const values = await option.values(app);
    const isSwitch = values.length === 2 && values[0][0] === "on";
    if (isSwitch && on && names.includes(rest)) return [{ tool: SET + option.id, args: { value: on } }];
    if (isSwitch) continue;
    const said = values.find(([v, name]) => names.some((n) => [v, name].map(words).some((w) => rest === `${w} ${n}` || rest === `${n} ${w}` || rest === `${n} to ${w}`)));
    if (said) return [{ tool: SET + option.id, args: { value: said[0] } }];
  }
  if (on === "off") return null;
  // Its whole title, or whole words that only one title has.
  const runs = actions.filter((a) => a.id !== "set_option" && a.base !== false && !a.ai?.never && !needs(a).some((n) => n !== "target" || a.effect === "text"));
  const exact = runs.filter((a) => words(a.title) === rest);
  const part = exact.length ? exact : runs.filter((a) => ` ${words(a.title)} `.includes(` ${rest} `));
  if (part.length !== 1) return null;
  const [{ id, ai }] = part;
  return [ai?.as ? { tool: ai.as, args: { ...ai.args } } : { tool: id, args: {} }];
}

// ------------------------------------------------------------------ the one runner

// Whether "that" is meant when an instruction names no part of the text. Only for
// what another action is the same as ("bold"): nothing is deleted on a guess.
export const wantsTarget = (id) => needs(byId(id) || {}).includes("target") && actions.some((a) => a.ai?.as === id && !a.ai.args?.target);

// What an action cannot do without. A tool's parameters may depend on the app.
function needs({ voice, ai }) {
  const { parameters } = voice || ai || {};
  return (typeof parameters === "object" && parameters.required) || [];
}

// Runs an action: for a key or button, or, with `voice`, for a spoken instruction,
// which is asked about where it leaves the app or changes much. Returns {said,
// revert}; `cancelled` when the user said no.
export async function perform(app, id, args = {}, voice) {
  const entry = byId(id);
  if (!entry) throw new Error(voice ? "I cannot do that." : "That cannot be done right now.");
  if (voice && entry.ai?.never) throw new Error(entry.ai.never);
  if (entry.when && !entry.when(app)) throw new Error(voice ? `“${entry.title}” is not possible right now.` : "That cannot be done right now.");
  if (!voice) return { said: await entry.run(app, args) };
  // The editor would take the piece at the cursor.
  if (needs(entry).some((name) => args[name] === undefined)) throw new Error("Say which part of the text you mean, or what it should be.");
  const question = await (entry.confirm ? entry.confirm(app, args) : entry.effect === "outside" && `${entry.title.replace("…", "")}?`);
  if (question && !await app.ask({
    title: question, text: "You asked for this by voice.",
    buttons: [{ label: "Cancel", value: false }, { label: "Yes", value: true, kind: "primary" }],
  })) return { cancelled: true };
  const was = app.docs.current && stateOf(app).doc;
  const revert = entry.revert?.(app, args);
  let said = await entry.run(app, args, voice);
  // Of the 28 each says what it did. The others were made for keys and buttons.
  if (!said && entry.ai) {
    if (entry.effect === "text" && was && app.docs.current && stateOf(app).doc.eq(was)) {
      throw new Error("Nothing changed. Select the words it is for first, or put the cursor there.");
    }
    said = entry.title.replace(/…$/, "");
  }
  return { said, revert };
}
