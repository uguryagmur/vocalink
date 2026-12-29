// English instructions: what makes a passage worth asking the model about, and
// those so plain that no model is needed.

// Starts of words that start or shape instructions. A passage without any of
// them is dictation.
export const stems = "delet|remov|eras|get rid|scratch|strike|chang|replac|rewrit|write|add|compos|make|put|turn|center|centre|align|move|select|go|take|jump|undo|redo|read|stop|save|open|close|start|new|switch|find|search|how|what|who|why|where|can|could|would|will|translat|fix|shorten|cut|bold|italic|underlin|count|show|cross|lose|drop|swap|type|rephras|sketch|draw|bullet|map|timeline|letters|paragraph|sentence|document|line|word|page|chapter".split("|");

export const filler = /^((ok|okay|now|please) )+|( (please|now))+$/g;

const NUMBERS = { one: 1, two: 2, three: 3, four: 4, five: 5, six: 6, seven: 7, eight: 8, nine: 9, ten: 10 };
const number = (word) => (word ? NUMBERS[word] || +word : 1);
const call = (tool, args = {}) => [{ tool, args }];
const MARKS = { bold: "bold", italic: "italic", italics: "italic", underline: "underline", underlined: "underline", strikethrough: "strikethrough" };
const KINDS = { bulleted: "bullets", bullet: "bullets", numbered: "numbers" };
const PIECES = { sentence: "sentence", paragraph: "paragraph", section: "section", chapter: "section", selection: "selection" };
const proofread = (target) => call("edit_with_ai", { ruleset: "proofreading", target });
const CASES = { uppercase: "capitals", capitals: "capitals", "all caps": "capitals", lowercase: "small", "title case": "title", "sentence case": "sentence" };

// Each must be the whole passage. `that` is what "that" means now.
export const fixed = [
  [/^undo( that)?$/, () => call("undo")],
  [/^redo( that)?$/, () => call("redo")],
  [/^scratch that$/, () => call("undo_dictated")],
  [/^stop (dictating|dictation|listening)$/, () => call("stop_dictating")],
  [/^stop reading$/, () => call("stop_reading")],
  [/^save( (the )?(file|document))?$/, () => call("save")],
  [/^(?:delete|remove|erase) (?:the )?last (?:(one|two|three|four|five|six|seven|eight|nine|ten|\d{1,2}) )?(sentence|word|paragraph)s?$/,
    (m) => call("delete", { target: { unit: m[2], which: "last", count: number(m[1]) } })],
  [/^read (it |that |this )?aloud$|^read (that|this) (back )?to me$|^read that back$/, () => call("read_aloud")],
  [/^(?:make (?:that|this|it) (bold|italic|italics|underlined)|(bold|italic|underline) that)$/,
    (m, that) => call("format", { target: that, mark: MARKS[m[1] || m[2]] })],
  [/^(?:strike (?:that|this|it) (?:out|through)|strikethrough (?:that|this))$/, (m, that) => call("format", { target: that, mark: "strikethrough" })],
  [/^(?:make|turn) (?:that|this|it) (?:into )?a (bulleted|bullet|numbered) list$/,
    (m, that) => call("list", { target: that, kind: KINDS[m[1]] })],
  [/^(?:make|put) (?:that|this|it) (?:in |into )?(uppercase|capitals|all caps|lowercase|title case|sentence case)$/,
    (m, that) => call("change_case", { target: that, to: CASES[m[1]] })],
  // Opens the dialog of AI Editing; nothing is changed by it.
  [/^proof ?read (?:that|this|it)(?: for me)?$/, (m, that) => proofread(that)],
  [/^proof ?read (?:(?:(?:this|the|my) )?(?:whole |entire )?(?:document|text|story)|everything)(?: for me)?$/, () => proofread({ unit: "document", which: "all" })],
  [/^proof ?read (?:this|the|my) (last )?(sentence|paragraph|section|chapter|selection)(?: for me)?$/,
    (m) => proofread({ unit: PIECES[m[2]], which: m[1] ? "last" : "current" })],
];

// Answers to what the page offers; each is a passage of its own.
export const answers = {
  use: /^((yes )?use it( please)?)$/, keep: /^(keep the old( one| text)?)$/, again: /^(try again)$/, yes: /^(yes do it|yes please do)$/,
};
