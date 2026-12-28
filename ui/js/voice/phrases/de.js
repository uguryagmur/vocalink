// German: only what makes a passage worth asking the model about; see en.js.

export const stems = "lösch|entfern|streich|mach|schreib|ersetz|änder|setz|lies|lese|hör|speicher|öffne|schließ|füg|verschieb|markier|formulier|wie|was|wer|zentrier|übersetz|kürz|korrigier|satz|absatz|absätz|wort|wörter|zeile|dokument|zurück".split("|");

export const filler = /^((ok|okay|jetzt|bitte) )+|( bitte)+$/g;

const call = (tool, args = {}) => [{ tool, args }];

export const fixed = [
  [/^(?:mach (?:das|dies) durchgestrichen|streich (?:das|dies) durch)$/, (m, that) => call("format", { target: that, mark: "strikethrough" })],
  [/^mach (?:daraus|aus dem) eine (aufzählung|nummerierte liste)$/, (m, that) => call("list", { target: that, kind: m[1] === "aufzählung" ? "bullets" : "numbers" })],
  [/^(?:mach|schreib) (?:das|dies) in (groß|klein)buchstaben$/, (m, that) => call("change_case", { target: that, to: m[1] === "groß" ? "capitals" : "small" })],
];

// Answers to what the page offers; each is a passage of its own.
export const answers = {
  use: /^(nimm das|übernimm das)$/, keep: /^(behalte das alte|lass das alte)$/, again: /^(versuch es noch einmal|noch einmal versuchen)$/, yes: /^(ja mach das)$/,
};
