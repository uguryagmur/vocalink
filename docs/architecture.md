# How the parts talk to each other

The contract between the parts of VocalInk. `AGENTS.md` has the rules; this file
has the details. Change it in the same commit as the code.

## Processes

| Process | Holds | Network |
|---|---|---|
| `vocalink` | the documents, the local server, the window (Mac, Windows) | only through `src/net.rs`, only with a permit |
| `vocalink-window` (Linux) | the window: WebKitGTK showing the server's page | the page's content policy: this program only |
| `vocalink stt-worker` | the speech model | cut off by the operating system before anything loads |
| `vocalink-assistant` | the language model | same |
| `apple-dictation`, `say`, `espeak-ng`, `textutil`, `soffice` | one passage or file | started offline (`worker::offline_command`, `offline_command_in`) |

`--probe` of a helper proves its cut. Each start checks it again and stops if the
system does not refuse a connection. What a helper may do (`src/sandbox.rs`):

| Helper | Linux (seccomp, Landlock) | macOS (profile text) | Windows (AppContainer) |
|---|---|---|---|
| speech | no sockets; reads system folders, its models, the recordings; writes nothing, starts nothing | no network, no programs; writes nothing below the home folder; of the data folders reads only models and recordings | no network; reads what `allow_read` opened; one process |
| assistant | the same, its model only | the same, no recordings | the same |
| `soffice`, `textutil` | no internet; reads system and program folders, writes its scratch folder (and may delete in `/tmp`) | no network | not used |

A kernel without Landlock, or a Mac that refuses the stricter profile, keeps the
network cut only and says so in the log. So does LibreOffice where it does not
start shut in (Snap, Flatpak). Before Landlock 9 LibreOffice can still reach the
session bus: its address is only taken out of the environment. Voices on Windows are the system's own, in the
main program.

On Linux `vocalink` starts `vocalink-window ORIGIN FOLDER` when there is a
display, talking JSON lines over its standard streams (`window/remote.rs`,
`window/protocol.rs`); without an answer in 60 s the browser opens, as on Windows
without WebView2. Quit ends the program within seconds, whatever a model or
converter does; SIGTERM first asks the page to save.

Folders: documents `~/VocalInk` (Windows: `%USERPROFILE%\VocalInk`); models
`~/Library/Application Support/VocalInk/models`, `%LOCALAPPDATA%\VocalInk\models`,
`~/.local/share/vocalink/models` (the Linux launchers pass `--data`/`--models`).

## Documents

A document is a list of blocks (`src/doc.rs`), stored as JSON in the library
(`docs/` of the data folder). Every change is stored there within a second,
whatever the document's home is, so a crash loses nothing.

- `mode`: `rich` (paragraphs with styles), `markdown` or `text` (one block per
  line, style `p`, one run with the line's exact characters).
- `home`: `library` (kept by VocalInk), `draft` (new, no place yet), `file`
  (`path`, `format`, `saved_rev`, `sum`). Only the server changes it.
- **Unsaved** means: a draft with text, or a file with `rev != saved_rev`.
- In a run, `\n` is a line break and `\f` a page break (rich mode only). Run,
  besides `b`, `i`, `u`, `font`, `size`: `s`, `v` (`"sub"`/`"sup"`), `link`
  (http, https, mailto only: `doc::safe_link`).
- Block, besides `style` and `align`: `list: {kind: "bullet"|"number", level:
  0..8}`; `indent: 1..8` (steps of 1.27 cm, not with `list`); `line` (spacing).
  Rich mode only. Numbers of a list are counted (`doc::Count`), never stored.
- `fields` says which of these the storing version knew (`doc::FIELDS`). The store
  upgrades an older document from its file (`formats::upgrade`); what a newer
  program stored is kept as a version before it is saved over.
- A block's `rtl` comes from its Word file; what the page sends for it is ignored.

**Versions** (`store/versions.rs`): at most one every 10 minutes, and one before a
save with which 1,000 letters or more (or a quarter of the text, from 100 letters)
have gone since the newest version. All of the last day stay, then one an hour for a
week, one a day for three months, one a week after that; the first and last
always, and those from which much text is gone in the next one kept. A damaged document stays listed; restoring sets the damaged file aside.

**Trash** (`store/trash.rs`): never emptied by the program. "Delete for good"
removes the document, its versions, copies in `originals/`, recordings, editing
job, and its untouched original unless another document came from it.

**Recordings** (`src/recordings.rs`): `audio/DOC/N.wav`, synced to disk before
transcribing; renamed `.done.wav` when the page says its words are stored (silence
at once), `.failed.wav` or `.empty.wav` otherwise. At the start and hourly,
delivered ones older than the setting `recordings` (1, 7, 30 days, 0: never) are
deleted; others once the program has run on more than 30 days since it first saw
them (`audio/seen.json`; never with 0).

Also in the data folder: `settings.json`, `prefs.json` (looks and habits),
`speeds.json`, `rulesets.json`, `secrets.json` (keys), `editing/`; `running` is
locked while the app runs and `port` holds its port.

## HTTP API

On `127.0.0.1`, for the page only (a page asked for under `localhost` is sent
there, without its query). Every `/api/` request but `ping` carries
`x-vocalink: SECRET`; there is no cookie, because every port of the computer would
see it. `/?k=` takes the secret (new at every start, in the file `session`, for
scripts and tests) or a one-time code, good once within ten minutes, and
redirects to `/#s=SECRET`; the page keeps it in `sessionStorage` and clears the
address. Once it has worked, it is passed to the other tabs of the address over a
`BroadcastChannel`; a tab refused with 403 asks there and sends again. A browser is only ever started with a code, because other accounts can
read its command line; on Linux a code counts only over a connection of the same
user. Requests with `Sec-Fetch-Site: cross-site` are refused except a top-level
visit. `/api/` answers are `no-store`; everything is `nosniff`, `same-origin`,
`no-referrer`, with a content policy.

Errors are `{"error": text for the user, "code": null | "offline" | "conflict" |
"changed_on_disk" | "file_gone" | "no_file" | "cancelled" | "too_long" | "other_job" |
"editing" | "internal", "stored"?: true}`.

A second start writes nothing: with the secret it asks the running one.
`GET /api/ping`, `POST /api/quit`, `POST /api/code` → `{code}`,
`POST /api/files/hand` `[path]` (opens files, which wait in `pending`).

### Documents and files (`src/web/{docs,files,trash}.rs`)

| Request | Answer |
|---|---|
| `GET /api/docs` | `[{id, title, mode, home, unsaved, modified}]`, newest first; an unreadable one has `damaged: true, versions` |
| `POST /api/docs` `{title, mode?, settings?, blocks?}` | the new draft |
| `GET`, `PUT`, `DELETE /api/docs/{id}` | the document; `{rev}` (409 `conflict` on an older revision); to the trash |
| `POST /api/docs/{id}/untrash`, `/keep` | the document back; a draft becomes a library document |
| `GET /api/trash`, `DELETE /api/trash`, `DELETE /api/trash/{id}` | `[{id, title, words, deleted, damaged?, versions?}]`; delete for good |
| `GET /api/docs/{id}/versions`, `POST …/versions/{v}` | times, newest first; restore one |
| `GET /api/docs/{id}/state` | `{rev, home, gone}` |
| `GET /api/formats` | `[{id, name, extensions, mode, available, reason}]` |
| `POST /api/files/open` | the computer's dialog: `{docs, notes, about: {id: [note]}}`, `{cancelled}` or `{dialog: false}` |
| `GET /api/files/pending`, `POST /api/files/upload?name=` file, `POST /api/import?title=` .docx | files from outside the page |
| `POST /api/docs/{id}/save` `{force?}` | `{home, notes}`. `changed_on_disk`, `file_gone` unless `force`; refused, saying to use Save As, when the file cannot be built on without losing parts of it |
| `POST /api/docs/{id}/reload` | `{doc, notes}`; takes over the file, the text here becomes a version |
| `POST /api/docs/{id}/save-as` `{format}`, `…/export?format=` | the dialog; a new file in Downloads |

### Settings and models (`src/web/{settings,models}.rs`)

| Request | Answer |
|---|---|
| `GET`, `PATCH /api/settings` | `{network, language, setup_done, recordings, context, phrases, cloud, services, window, version}`. A key can be set, never read back. `context`: `{model id: 4096\|8192\|16384\|32768}`. `window`: shown in the app's window |
| `GET`, `PATCH /api/prefs` `{key: text or null}` | the page's looks and habits |
| `GET /api/hardware`, `GET /api/languages` | `{memory, reserved, cpu, cores, gpu, budget, summary}`; `[{code, name, native, rtl}]` |
| `GET /api/engines?lang=` | `{speech: [model], assistant: [model], others: [model], recommended, apple, helper, hidden}`; `others`: too big for this computer, with `reason` |
| `POST /api/models/{id}?once=1`, `DELETE` | download (403 `offline` with the network off and no `once`); unload and delete |
| `POST /api/models/{id}/measure?lang=`, `DELETE` | `{read, write}` in words per second; cancel |

`model`: `{id, name, purpose, bytes, memory, own, cached, fit, reason, licence,
names, note, error_rate, right, retired, context, context_max, contexts:
[{tokens, words, memory, wait}], words, speed: {read, write, measured, tokens},
quality: {at_once, offered, of, story, story_of}, downloaded, partial, progress,
error}`; unknown is null. `own` is held in memory, `cached` is file pages the
system can take back, `memory` both (`models/fit.rs`). Speeds: what was measured
last (`speeds.json`), else a guess from the catalog scaled by cores.

### Voice, assistant, diagrams

| Request | Answer |
|---|---|
| `POST /api/docs/{id}/recordings` WAV | `{n, stored: true}`; only then is the sound safe |
| `POST /api/transcribe?doc&n&engine=local\|apple\|cloud&model&lang&names&commands&smart&quote&once` | `{text, raw, action: null\|"undo", warning, recording}`, or `empty: true`; errors carry `stored: true` |
| `POST /api/docs/{id}/recordings/done` `{done: [n]}` | their words are stored |
| `GET /api/recordings`, `GET`, `DELETE /api/recordings/{doc}/{n}` | those not delivered `[{doc, n, title, at, seconds, state: waiting\|failed\|empty}]`; the WAV |
| `GET /api/voices?lang=`, `POST /api/speak` `{text, lang, voice, rate}` | voices; a WAV |
| `POST /api/assistant` `{utterance, lang, model, tools, context, sure?, other?, what?, state?, once?}` | `{parts, calls, warning}`; see below |
| `POST /api/assistant/join` `{model, before, options, job}` | `{scores}`: how probable each way to go on after a pause is; only a model on this computer |
| `POST /api/assistant/prepare` `{model, tools}` | loads the model and reads the tools (up to a minute) |
| `POST /api/assistant/write` `{instruction, text, lang, model, context, job?, attempt?, once?}` | `{text}`; `attempt` 2 and up gives another wording |
| `DELETE /api/assistant/jobs/{job}` | cancels |
| `POST /api/assistant/diagram` `{kind, about, text, title, lang, model, job?, once?}`, `DELETE` | `{title, mermaid, note}`; `kind`: `characters`, `story`, `timeline`, `mindmap` |
| `POST /api/diagram/save?name=&kind=svg\|png` | `{path}` in Downloads |

`parts` is the utterance in order, each `{text}` (write it), `{heard, calls}` (do
it) or `{heard, maybe}` (write it and offer the calls); together they are every
word, else the server drops them. `sure`: the user made clear that this is an
instruction. `model` is a model id or `cloud`. `context` is `{title, mode, before,
after, selection}`, each cut to 600 characters. With Apple dictation, missing
language data is downloaded only with the network on or `once=1`.

The assistant's process serves one question at a time (`src/assistant.rs`): spoken
instructions go ahead of waiting writes, what has no room is refused before it
starts (`too_long`), and after 15 idle minutes the model is let go. The
helper keeps the state after six fixed prompts of 200 tokens or more; the one unused
longest is read again.

## The harness: what the assistant can reach

Every action (`ui/js/actions/`) has `effect` (`view`, `text`, `document`,
`outside`) and exactly one of:

- `voice: {description, parameters}`: a tool of the first step, measured in
  `experiments/assistant`;
- `ai: {does, parameters?}`: offered in the second step;
- `ai: {as, args?}`: the same as another action;
- `ai: {never: reason}`: the user's alone, and the reason is what is said.

`ui/js/core/options.js` lists every setting (`id, title, section, fields, values,
get, set, effect`, `confirm?`, `ai?`); the action `set_option {option, value}`
reaches it. The network switch, services, keys, addresses and spell checking are
`never`. `tests/ui/voice/reach.py` fails for an entry or a settings field that
breaks this.

**Two steps.** The first question has the `voice` tools and `other_command
{what}`. When chosen, a second request (`other: true`) lists the other actions and
`set_…` options, with what is open (not sent to a cloud service, which also gets
only the type of an option marked `private` in `options.js`); a grammar allows
only those. A wish that says a title plainly ("focus mode") needs no model. The
server only returns calls: the page runs them (`perform` in `actions.js`), and
asks first for `effect: "outside"` or an entry's `confirm`.

## Assistant helper protocol

`vocalink-assistant MODEL.gguf [--kv f16|q8] [--context N]`: one JSON object per
line. It says `{"ready": true}` or `{"error"}` first.

| op | in | out |
|---|---|---|
| `judge` | `lang, before, phrase, after, meaning` | `{command}` |
| `decide` | `lang, utterance, tools, context, sure?, other?, what?, state?` | `{parts, leads, scores}`; calls forced into shape by a grammar made from `tools` |
| `prepare` | `tools` | `{prepared}` |
| `write` | `lang, instruction, text, context, attempt?` | `{text}` |
| `fill` | `instruction, text, schema` | `{value}` in the schema |
| `edit` | `instruction, examples, text, schema` | `{value}` |
| `choose` | `instruction, examples, texts, options` | `{scores}`: for each text, logarithms |
| `likely` | `before, options` | `{scores}`: how probable each text is after `before`, logarithms; nothing is written |
| `count` | `text` | `{tokens}` |
| `measure` | | `{read, write}` in tokens per second |
| `cancel` | | every question sent before it answers `{cancelled: true}` |

A refusal is `{error, refused: true, too_long?}` and the model stays loaded; any
other error or silence drops the process. Answers may carry `speed: {read,
write}`. Closed stdin ends it.

## AI Editing

`src/editing/`, one job at a time, on a model of this computer only. Code reads
the text and writes notes (names, spelling, quotes); the text is cut at
paragraphs into pieces of at most 350 words; the model returns a list of changes
`{p, old, new, kind, why}`; `check.rs` drops what is not safe (no exact place,
too large for the level, a name, number or link lost, rejected before, typical AI
wording, decided before at this place); every strategy but `quick` shows both versions to the model in both orders
and keeps only clear wins. It waits while the user dictates or gives an
instruction. `editing/DOC/{prompt.md, memory.md, progress.json}` is written after
each piece, so a job goes on after a crash; the files go when the last change is
decided, the job is stopped or the document deleted for good. `settled.json` stays
with the document: what was accepted or refused, with two words on each side, so
that nobody is asked twice. Strategies and
shipped rulesets: `editing/rules.rs`, `editing/words/`.

**`house`, for books** (`editing/story.rs`, `queries.rs`), only with the model
that the strategy `needs` (Qwen4 35B):

1. *Read*: a note of 30 words on each piece and facts about people. Six notes become
   one digest, six digests one more; each is made once, from the notes, so that no
   summary is summarised again and again.
2. *Edit*: the ruleset with the brief of a publishing house. The model is told what
   came before (digests and the last notes, at most 500 words), the facts and earlier
   lines about whoever is in the piece. It may also ask the author about a
   contradiction: a change of the kind `question`, whose `new` is its `old`.
3. *Proofread*: everything once more, only for mistakes.
4. Up to three rounds over what was changed, until a round finds nothing.

**No context grows with the book.** Every question to a model starts from an empty
context (`tests/assistant.rs`): the fixed instruction and this question. What lasts is
in files that code keeps short. The model's program is started anew after 500
answers, as soon as it is idle for a minute, and the speech program after 300 passages
at a pause; both only guard against leaks and slow decay in the libraries below.

| Request | Answer |
|---|---|
| `GET /api/editing` | `{strategies: [{id, name, about, needs?: {id, name, downloaded}}], rulesets: [{id, name, about, text, level, shipped, changed}], jobs: [{doc, title, state, open}]}` |
| `POST /api/rulesets` `{id?, name, about, text, level}`, `PUT`, `DELETE /api/rulesets/{id}` | the ruleset; `level`: `mistakes`, `light`, `free`; text at most 4,000 characters. Deleting a changed shipped one puts it back |
| `POST /api/docs/{id}/editing/estimate` `{strategy, model, from?, to?}` | `{words, seconds, measured}` |
| `POST /api/docs/{id}/editing` `{ruleset, strategy, model, wish?, from?, to?}` | as GET; block numbers, `to` included; 409 `editing` when a job is open |
| `GET /api/docs/{id}/editing?after=N`, `DELETE` | `{state: none\|waiting\|running\|paused\|done\|failed, ruleset, strategy, model, words, done, seconds_left, notes, error, began, changes}`; stop |
| `GET …/editing/notes` | `{title, markdown}`: names, spelling, what happens, who is who |
| `POST …/editing/decide` `{began?, changes: [{id, state: open\|accepted\|rejected}]}`; 409 `other_job` when `began` is another job's, `…/pause`, `…/resume` | |

A piece that fails twice, or on which our own code stumbles, is skipped and named
in `notes`; a job that cannot go on is `failed`, and the others run.

A change is `{id, p, old, new, before, after, kind, why, state}`. On the page
`editor/changes.js` shows changes as decorations, never part of the document;
accept and reject are history steps. `shell/review.js` is the bar above the page and the
window at the chosen change: all changes, only the new or only the old text, and
which of them is read aloud (`read_changes`). `shell/editing.js` asks for progress once a
second only while a job runs and the page is visible, and reports every decision,
also Undo.

## The page (`ui/js`)

Plain JavaScript modules, no build step. `ui/vendor` holds ProseMirror and Mermaid.

| Module | Job |
|---|---|
| `main.js` | starts everything; owns nothing |
| `core/api.js` | the only `fetch`; `core/prefs.js`, `dialogs.js`, `options.js`, `engines.js` (`assistantInUse`) |
| `editor/editor.js` | the `Editor`: one ProseMirror view, one session (state with its own undo) per open document |
| `editor/schema.js`, `convert.js` | document JSON to ProseMirror and back |
| `editor/{markdown,format,lists,diagram,targets,dictated,highlights,changes}.js` | rendered Markdown lines, formatting, lists, Mermaid pictures (`<img>`), targets, spoken text, marks for find and reading, suggestions |
| `actions.js`, `actions/*.js` | **the one list of everything the user can do**: used by buttons, keys, palette and voice |
| `voice/dictation.js`, `reading.js`, `recordings.js`, `quiet.js` | microphone, read aloud, sound files (2 h, 1 GB), where to cut |
| `voice/join.js` | whether a pause ended the sentence: takes away the full stop and the capital that only the speech model put (`experiments/joins`) |
| `shell/zoom.js`, `place.js` | the size of the page, in the status bar; where the cursor was (numbers only) |
| `voice/{assistant,intent,parts,review,own,names,diagram}.js`, `phrases/` | instructions with and without a model, rewrites shown first, own commands, diagrams |
| `shell/*.js` | tabs, sidebar, palette, find, settings, setup, models; `saving.js`, `kept.js` (trash, recordings), `editing.js`, `review.js`, `rulesets.js` |

What is selected when somebody begins to speak is what the words replace
(`editor.selected()`, given back to `insertDictated` as `over`); a selection made
later is left alone.

A passage is stored as soon as it is cut, then transcribed; sound that could not be
stored stays in the page with "Try again". Interface size is CSS zoom on the root.
In a browser spell checking is off until the user switches it on.

### Editor

```js
const editor = new Editor(mountElement, { onChange(id), onSelect(), onFocus() });
editor.open(doc); editor.show(id); editor.close(id); editor.current; editor.replace(doc); editor.blocks(id?);
editor.resolve(target);         // -> [{from, to}] or throws a message for the user
editor.edit(fn);                // fn(tr) builds ONE undoable step
editor.gather();                // -> done(): what is changed in between is one Undo step
editor.follow({ from, to });    // a range that stays on its words
editor.restore(doc);            // changes only what differs; nothing replaces the whole document
editor.textAround(n); editor.sentences(scope); editor.highlightAll({ name: ranges });
// Toolbar: false when the mode cannot do it; active() says what applies at the cursor.
editor.toggleMark("b"|"i"|"u"|"s"|"sub"|"sup"); editor.setStyle("h1"); editor.toggleList("bullet"|"number"); …
// For actions: one undo step each, takes a target, says what it changed ("3 sentences").
editor.deleteTarget(t); editor.setTarget(t, text); editor.moveTarget(t, to); editor.replaceText({ find, with, all, target }); …
```

A target is `{unit: "word"|"sentence"|"paragraph"|"line"|"section"|"document"|
"selection"|"dictated", which: "current"|"last"|"next"|"first"|"final"|"all"|number,
count: 1, containing: "text"}`. "last" counts back from the cursor, "final" from
the end of the document.

### The app object

`main.js` makes one `app` and gives it to every module. Modules reach each other
only through it, so each can be tested with a small fake.

```js
app.editor; app.lang;            // "en" without a document
app.api(path, { method, json, body })   // parsed JSON or an ArrayBuffer; throws Error with .code, .status, .stored
app.prefs.get(key); app.prefs.set(key, value);   // kept by the server (prefs.json)
app.settings; app.changeSettings(part); app.engines; app.languages;
app.on(event, fn); app.emit(event, detail);   // "document", "documents", "settings", "engines", "dictation", "reading", "changed", "changes", "instruction", "selection", "editing", "renewed", "pick"
app.message(text, { kind, actions: [{ label, run, keep }], sticky, dismissed })   // toast; returns { close() }
app.ask({ title, text, buttons: [{ label, value, kind }], input })   // the value, null when dismissed
app.allowNetwork(host, why); app.withNetwork(host, why, fn);   // says who sees the IP address
app.docs.current; app.docs.tabs; app.docs.{create,open,show,close,openFile,save,saveAs,export,flush,setTitle,change}
app.dictation; app.reading; app.assistant; app.editing;   // voice/*, shell/editing.js
await app.quietVoice(id, own)    // stops listening, waits until the words are written; false: the user stays
app.show(panel); app.run(id, args);   // "palette", "find", "settings/models", …; an action, saying its result
```

`actions.js` exports `actions`, `byId`, `tools(app)`, `others(app)` and `perform`.
Ids never change.

### Actions

```js
action({
  id: "delete",                       // stable; the tool's name for the assistant
  title: "Delete text",               // palette, shortcut list, and what may be said
  keys: ["mod+shift+K"],              // optional; also mac, word, wordMac
  effect: "text",                     // view, text, document or outside
  voice: { description, parameters }, // or ai: {does} | {as, args} | {never}
  palette: true,                      // can run without arguments
  edits: true, when: (app) => true, variants: [{ title, keys, args }], base: false,
  on: "text",                         // or "document": what the voice's Undo has to check
  confirm: (app, args) => "Close it?",   // asked first when spoken; "" for no question
  revert: (app, args) => () => {},    // how the voice takes back what is no change of the text
  would: (args) => "Remove …",        // what the voice offers when in doubt
  run: async (app, args) => "Removed 3 sentences",   // says what happened; throws a message
});
```

The heading of an action in the shortcut list comes from `GROUPS`, its place from
`ORDER`, both in `actions.js`.
