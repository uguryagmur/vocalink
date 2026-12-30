// Every setting, in one list: what the settings page shows and what the
// assistant may change with `set_option`. An entry has
//   id, title           `title` is also what a spoken instruction may call it
//   section, fields     where the settings page has it, and the ids of its fields;
//                       "context-*": one for each model
//   values(app)         [[value, words]], or [LEAST, MOST] with `kind` "number",
//                       or nothing for `kind` "text"
//   get(app), set(app, value)   always one of the values, as text
//   lookup              its values are asked from the server: not told, only checked
//   private: true       its values say something about this user or computer: a
//                       service on the internet is told their type, never them
//   steps               [down, up]: words for the value before and after this one
//   effect              as in actions.js
//   about               what the assistant is told besides the title
//   confirm(app, value) -> question     as in actions.js
//   ai: { never }       why the assistant cannot reach it; it is told only that
//   ai: { as }          an action that does the same
// A new setting needs an entry here: tests/ui/voice/reach.py looks for its field.

import { assistantInUse } from "./engines.js";

export const THEMES = [["auto", "Match the computer"], ["light", "Light"], ["dark", "Dark"], ["sepia", "Sepia"]];
export const FONTS = ["Times New Roman", "Georgia", "Garamond", "Palatino", "Calibri", "Arial", "Helvetica", "Verdana", "Courier New"];
export const SIZES = [9, 10, 11, 12, 13, 14, 16, 18, 20, 24, 28, 36];
export const PAPERS = [["a4", "A4"], ["letter", "US Letter"], ["a5", "A5"], ["b5", "B5"], ["6x9", "6 × 9 in"]];
export const RECORDINGS = [["1", "1 day"], ["7", "7 days"], ["30", "30 days"], ["0", "Always"]];
const percent = (z) => [z, Math.round(z * 100) + " %"];
export const LARGER = ["1", "1.25", "1.5", "1.75", "2"].map(percent);
export const ZOOMS = ["0.5", "0.7", "0.85", "1", "1.15", "1.3", "1.5", "2", "2.5", "3"].map(percent);
// With the one set in the status bar, which goes in smaller steps.
export const zoomsWith = (own) => (ZOOMS.some(([z]) => +z === +own) ? ZOOMS : [...ZOOMS, percent(own)].sort((a, b) => a[0] - b[0]));
export const READS = [["old", "Old words"], ["new", "New words"]];
const SWITCH = [["on", "On"], ["off", "Off"]];
const plain = (list) => list.map((v) => [String(v), String(v)]);
// With the one in use, which a file can bring along.
const plus = (list, own) => [...new Set([...list, own])];
export const fontsWith = (own) => plus(FONTS, own || FONTS[0]);
export const sizesWith = (own) => plus(SIZES, own || 12).sort((a, b) => a - b);

// The network, its services, keys and addresses belong to the user alone.
const NETWORK = "I cannot change network settings or keys. You find them under Settings, “Network & cloud”.";
const never = { never: NETWORK };

function pref(app, key, value) {
  app.prefs.set(key, value);
  app.emit("settings");
}

const choice = (id, title, section, fields, key, usual, values, more = {}) => ({
  id, title, section, fields, effect: "view", values: () => values,
  get: (app) => app.prefs.get(key) || usual,
  set: (app, value) => pref(app, key, value),
  ...more,
});
// On or off; `usual`: what it is until somebody chooses.
const toggle = (id, title, section, field, key, usual, more = {}) => ({
  id, title, section, fields: [field], effect: "view", values: () => SWITCH,
  get: (app) => ((app.prefs.get(key) ?? usual) === "1" ? "on" : "off"),
  set: (app, value) => pref(app, key, value === "on" ? "1" : "0"),
  ...more,
});
const ofDocument = (id, title, field, key, values, more = {}) => ({
  id, title, section: "document", fields: [field], effect: "document", values,
  when: (app) => Boolean(app.docs.current),
  get: (app) => String(app.docs.current.settings[key] ?? ""),
  set: (app, value) => app.docs.change({ [key]: value }),
  ...more,
});
const isRich = (app) => app.docs.current?.mode === "rich";
const settingOf = (app, key) => app.docs.current?.settings[key];

// The assistant model on this computer that answers, if one does.
export const inUse = (app) => (app.engines?.assistant || []).find((m) => m.downloaded && m.id === assistantInUse(app));
const named = (list) => (list || []).filter((m) => m.downloaded).map((m) => [m.id, m.name || m.id]);

export const options = [
  // ---------------------------------------------------------------- language and models
  { id: "language", title: "Language you speak", section: "models", fields: ["lang", "doclang"], effect: "document", ai: { as: "set_language" },
    values: (app) => (app.languages || []).map((l) => [l.code, l.name]),
    get: (app) => app.lang, set: (app, lang) => app.docs.change({ lang }) },
  // A service on the internet is chosen by hand only: it is not among the values.
  { id: "engine", title: "Speech recognition", section: "models", fields: ["engine"], effect: "view", private: true,
    values: (app) => [["local", "A model on this computer"], ...(app.engines?.apple?.available ? [["apple", "Apple dictation"]] : [])],
    get: (app) => app.prefs.get("engine") || "local", set: (app, value) => pref(app, "engine", value) },
  { id: "speech_model", title: "Speech model", section: "models", fields: [], effect: "view", private: true, about: "the model that writes down what is said",
    values: (app) => named(app.engines?.speech),
    get: (app) => app.prefs.get("model." + app.lang) || "", set: (app, value) => pref(app, "model." + app.lang, value || null) },
  { id: "assistant_model", title: "Assistant model", section: "models", fields: ["assistant-other"], effect: "view", private: true, about: "the model that understands instructions",
    values: (app) => [...named(app.engines?.assistant), ["off", "No assistant"]],
    get: (app) => app.prefs.get("assistant") || "", set: (app, value) => pref(app, "assistant", value || null) },
  { id: "context", title: "How much the assistant reads at once", section: "models", fields: ["context-*"], effect: "view", private: true,
    about: "in tokens; more needs memory and time", steps: ["less", "more"], when: (app) => Boolean(inUse(app)?.contexts?.length),
    values: (app) => (inUse(app)?.contexts || []).map((c) => [String(c.tokens), `${c.tokens.toLocaleString("en-US")} tokens`]),
    get: (app) => String(inUse(app)?.context ?? ""),
    set: async (app, value) => {
      await app.changeSettings({ context: { [inUse(app).id]: +value } });
      await app.refreshEngines();
    } },
  { id: "measure", title: "Speed of the assistant here", section: "models", fields: ["measure-*"], effect: "view", ai: { as: "measure_model" } },

  // ---------------------------------------------------------------- voice
  toggle("punctuation", "Spoken punctuation", "voice", "commands", "commands", "1"),
  toggle("join", "Go on with a sentence after a pause", "voice", "join", "join", "1", { about: "takes away the full stop and the capital that speech recognition puts at a pause" }),
  toggle("instructions", "Instructions by voice", "voice", "instructions", "instructions", "1"),
  toggle("review", "Show changes before using them", "voice", "review", "review", "1", { about: "ask before new wording is used" }),
  { id: "recordings", title: "Keep recordings", section: "voice", fields: ["recordings"], effect: "document", about: "for how many days; 0 is always",
    values: () => RECORDINGS,
    // Those that are older then go soon, and no Undo brings them back.
    confirm: (app, value) => (+value && (+value < app.settings.recordings || !app.settings.recordings)
      ? `Delete recordings after ${value === "1" ? "1 day" : value + " days"}?` : ""),
    get: (app) => String(app.settings.recordings ?? 1), set: (app, value) => app.changeSettings({ recordings: +value }) },
  { id: "phrases", title: "When I say … write …", section: "voice", fields: ["phrase-say", "phrase-write"], effect: "view", ai: { as: "own_command" } },
  { id: "voice", title: "Voice for reading aloud", section: "voice", fields: ["voice"], effect: "view",
    lookup: true, private: true, values: async (app) => [["", "Default"], ...(await app.api(`/api/voices?lang=${app.lang}`)).map((v) => [v.name, v.name])],
    get: (app) => app.prefs.get("voice." + app.lang) || "", set: (app, value) => pref(app, "voice." + app.lang, value || null) },
  choice("rate", "Speed of the voice", "voice", ["rate"], "rate", "1", plain(["0.6", "0.7", "0.8", "0.9", "1", "1.1", "1.2", "1.3", "1.4", "1.5", "1.6"]),
    { steps: ["slower", "faster"], about: "how fast text is read aloud" }),
  choice("read_changes", "Read suggestions aloud", "voice", ["read_changes"], "read_changes", "old", READS,
    { about: "whether reading aloud says the old words or the suggested new ones" }),

  // ---------------------------------------------------------------- network and cloud
  { id: "network", title: "Allow the internet", section: "network", fields: ["network-switch"], effect: "outside", ai: never },
  ...["speech", "assistant"].map((which) => ({
    id: which + "_service", title: `${which === "speech" ? "Writing down speech" : "Instructions"} in the cloud`, section: "network", effect: "outside", ai: never,
    fields: ["service", "kind", "url", "model", "key"].map((part) => `${which}-${part}`),
  })),

  // ---------------------------------------------------------------- look
  choice("theme", "Theme", "look", ["theme"], "theme", "auto", THEMES),
  choice("interface_size", "Interface size", "look", ["size"], "size", "1", LARGER,
    { steps: ["smaller", "larger"], about: "buttons and menus" }),
  choice("zoom", "Page zoom", "look", ["zoom"], "zoom", "1", ZOOMS,
    { steps: ["smaller", "larger"], about: "how big the page and its text look on the screen" }),
  { ...toggle("spelling", "Check spelling", "look", "spelling", "spelling", "0"),
    // Some browsers send what is written to their maker for it.
    ai: { never: "I cannot switch this on or off, because some browsers send what you write to their maker to check it. You find it under Settings, “Look”." } },
  toggle("selection_bar", "Bar at selected text", "look", "selection-bar", "selbar", "1"),
  toggle("focus", "Focus mode", "look", "focus", "focus", "0", { about: "only the paragraph being written is clear, the bars are hidden" }),
  toggle("typewriter", "Typewriter scrolling", "look", "typewriter", "typewriter", "0", { about: "the line being written stays in the middle" }),
  toggle("monospace", "Monospace for plain text", "look", "mono", "mono", "0"),
  toggle("sidebar", "Sidebar", "", undefined, "sidebar", "0", { fields: [], about: "the library and the headings at the side" }),
  { id: "goal", title: "Words to write today", section: "", fields: [], effect: "view", kind: "number", about: "a goal; 0 for none", values: () => [0, 100000],
    get: (app) => app.prefs.get("goal") || "0", set: (app, value) => pref(app, "goal", +value || null) },

  // ---------------------------------------------------------------- the document
  ofDocument("font", "Font of the document", "docfont", "font", (app) => plain(fontsWith(settingOf(app, "font"))), { when: isRich, private: true }),
  ofDocument("text_size", "Size of normal text", "docsize", "size", (app) => plain(sizesWith(settingOf(app, "size"))),
    { when: isRich, private: true, about: "in points, for the whole document", set: (app, value) => app.docs.change({ size: +value }) }),
  ofDocument("paper", "Paper", "page-size", "page", () => PAPERS),
  ofDocument("orientation", "Direction of the paper", "orientation", "landscape", () => [["p", "Portrait"], ["l", "Landscape"]], {
    get: (app) => (settingOf(app, "landscape") ? "l" : "p"), set: (app, value) => app.docs.change({ landscape: value === "l" }) }),
  ofDocument("names", "Names to spell right", "names", "names", undefined, { kind: "text", about: "character and place names, comma separated; replaces the list" }),

  // ---------------------------------------------------------------- keys
  toggle("word_keys", "Use Word's keys", "shortcuts", "wordkeys", "word_keys", "0"),
];

export const optionOf = (id) => options.find((o) => o.id === id);

// The value `asked` for as one of the option's own: itself, or the next one for
// "larger". Throws for anything else, whoever asks.
export async function valueFor(app, option, asked) {
  const value = String(asked ?? "").trim();
  if (option.kind === "text") return value.slice(0, 1000);
  const values = await option.values(app);
  if (option.kind === "number") {
    if (/^\d+$/.test(value) && +value >= values[0] && +value <= values[1]) return String(+value);
  } else {
    const all = values.map(([v]) => v);
    const step = option.steps?.indexOf(value) ?? -1;
    if (step >= 0) {
      const own = option.get(app);
      const here = all.indexOf(own);
      // A size set in the status bar can lie between two of the list.
      const next = step ? all.findIndex((v) => +v > +own) : all.findLastIndex((v) => +v < +own);
      const at = here >= 0 ? here + (step ? 1 : -1) : next;
      if (at < 0 || at >= all.length) throw new Error(`${option.title} is already ${step ? "at its largest" : "at its smallest"}.`);
      return all[at];
    }
    const low = value.toLocaleLowerCase();
    const found = values.find(([v]) => v === value) || values.find(([v, words]) => [v, words].some((w) => w.toLocaleLowerCase() === low));
    if (found) return found[0];
  }
  throw new Error(`${option.title} cannot be “${value}”.`);
}
