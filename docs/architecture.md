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
| `apple-dictation`, `say`, `espeak-ng`, `textutil`, `soffice` | one passage or file | started offline (`worker::offline_command`) |

The cut: a seccomp filter (Linux), a sandbox profile given as text (macOS), an
AppContainer without capabilities (Windows, `sandbox/windows.rs`: the helper
starts itself again inside it and may read only what `allow_read` opened).
`--probe` proves it. Voices on Windows are the system's own, in the main program.

On Linux `vocalink` starts `vocalink-window ORIGIN FOLDER` from its own folder
when there is a display, talking JSON lines over its standard streams
(`window/remote.rs`, `window/protocol.rs`); it answers `{"ready": true}` within
60 s, else the browser opens. Windows without WebView2 does the same.

Folders: documents `~/VocalInk` (Windows: `%USERPROFILE%\VocalInk`); models
`~/Library/Application Support/VocalInk/models`, `%LOCALAPPDATA%\VocalInk\models`,
`~/.local/share/vocalink/models` (the Linux launchers pass `--data`/`--models`).

## Documents

A document is a list of blocks (`src/doc.rs`), stored as JSON in the library
(`~/VocalInk/docs`). Every change is stored there within a second, whatever the
document's home is, so a crash loses nothing.

- `mode`: `rich` (paragraphs with styles), `markdown` or `text` (one block per
  line, style `p`, one run with the line's exact characters).
- `home`: `library` (kept by VocalInk, always saved), `draft` (new, no place
  yet), `file` (belongs to a file: `path`, `format`, `saved_rev`, `sum`). Only
  the server changes `home`; what the page sends for it is ignored.
- **Unsaved** means: a draft with text, or a file with `rev != saved_rev`.
- In a run, `\n` is a line break and `\f` a page break (rich mode only).
- Run, besides `b`, `i`, `u`, `font`, `size`: `s` (strikethrough), `v`
  (`"sub"`/`"sup"`), `link` (http, https, mailto only: `doc::safe_link`).
- Block, besides `style` and `align`: `list: {"kind": "bullet"|"number",
  "level": 0..8}`; `indent: 1..8` (steps of 1.27 cm, not with `list`); `line`
  (spacing; absent: the normal one). All are left out when empty. Numbers of a
  list are counted (`doc::Count`), never stored. Rich mode only.
- `fields` says which of these the version that stored the document knew
  (`doc::FIELDS`, now 1). The store upgrades an older document from its file
  (`formats::upgrade`), and writing Word never removes from a file what such a
  document could not know.
- A block's `rtl` is the direction its Word file gives it: the page shows it, and
  what it sends for it is ignored.

Recordings are `audio/DOC/N.wav`, renamed to `N.done.wav` once the page says that it
has dealt with it and the document is stored; silence at once, speech that came
back empty never. `running` in the data folder is locked while the app
runs and `port` holds its port; without `--port` a taken port means the next one. At the start and hourly, `*.done.wav` older than the setting
`recordings` (days; 1, 7, 30, or 0 for never) are deleted, any other `.wav`
after 30 days (never with 0), and empty folders.

## HTTP API

On `127.0.0.1`, for the page only (a page asked for under `localhost` is sent there,
without its query). Every request needs the cookie that the page
got when it was opened with `?k=`; every request that is not a GET
also needs the header `x-vocalink: 1`. Errors are
`{"error": text for the user, "code": null | "offline" | "conflict" | "changed_on_disk" | "file_gone" | "no_file"}`.

`?k=` takes the program's secret (new at every start, kept in the file `session`
of the data folder, readable by the user only; for scripts and tests) or a
one-time code, good once within ten minutes. A browser is only ever started with
a code, because other accounts can read its command line. On Linux a code also
counts only over a connection of the user who runs the program (`/proc/net/tcp`
says whose it is, by both full addresses); another account's try does not use it up. A Mac does not tell,
so there the code alone has to do; the app's own window is not affected.

A second start of the program writes nothing: with the secret as its cookie it
asks the running one.

| Request | Answer |
|---|---|
| `POST /api/code` | `{code}`, a new one-time code |
| `POST /api/files/hand` `[absolute path]` | `{}`; opens the files, which then wait in `pending` |

### Documents and files (`src/web/docs.rs`, `src/web/files.rs`)

| Request | Answer |
|---|---|
| `GET /api/docs` | `[{id, title, mode, home, unsaved, modified}]`, newest change first; `modified` in ms |
| `POST /api/docs` `{title, mode?, settings?, blocks?}` | the new document, a draft |
| `GET /api/docs/{id}` | the document |
| `PUT /api/docs/{id}` document | `{rev}`; 409 `conflict` when based on an older revision |
| `DELETE /api/docs/{id}` | `{}`; moves it to the trash |
| `POST /api/docs/{id}/untrash` | the document, back from the trash as it was |
| `POST /api/docs/{id}/keep` | `{home}`; a draft becomes a library document |
| `GET /api/docs/{id}/versions`, `POST /api/docs/{id}/versions/{v}` | timestamps, newest first; restore one |
| `GET /api/formats` | `[{id, name, extensions, mode, available, reason}]` |
| `POST /api/files/open` | shows the computer's dialog: `{docs, notes, about: {id: [note]}}` (`notes`: files that did not open; `about`: what a document could not keep), `{cancelled: true}` or `{dialog: false}` when there is none |
| `GET /api/files/pending` | `{docs: [id], notes, about?}`: what was opened from outside the page, each told once |
| `POST /api/files/upload?name=x.md` file | `{docs: [doc], notes}`; a draft, because the page cannot know the path |
| `POST /api/import?title=` .docx | `{doc, kept}` |
| `POST /api/docs/{id}/save` `{force?}` | `{home, notes}`; writes the document's file. `no_file` without one; `changed_on_disk` when another program changed it and `file_gone` when it is not there any more, unless `force`. Refused, saying to use Save As, when the file cannot be built on without losing parts of it |
| `POST /api/docs/{id}/reload` | `{doc, notes}`; takes over what another program wrote into the file, the text here becomes a version |
| `POST /api/docs/{id}/save-as` `{format}` | shows the dialog: `{home, notes}`, `{cancelled: true}` or `{dialog: false}` |
| `POST /api/docs/{id}/export?format=md` | `{path, notes}`; a new file in Downloads, the document keeps its home |

Opening a file that already belongs to a document returns that document; if the
file changed on disk, its new content becomes a new revision and the old one a
version.

### Settings, computer, models (`src/web/settings.rs`, `src/web/models.rs`)

| Request | Answer |
|---|---|
| `GET /api/settings` | `{network, language, setup_done, recordings, phrases: [{say, write}], cloud: {speech: {kind, url, model, has_key}, assistant: {...}}, services}` |
| `PATCH /api/settings` any part of it | the same, changed. `cloud.*.key` can be set (empty removes it) but is never sent back. `phrases` replaces the whole list (at most 100; `say` 100 characters, `write` 5000) |
| `GET /api/hardware` | `{memory, cpu, cores, gpu, budget, summary}`; sizes in bytes |
| `GET /api/languages` | `[{code, name, native, rtl}]`, only those with a good speech model |
| `GET /api/docs/{id}/state` | `{rev, home, gone}`; asked when a window comes back to a document |
| `GET`, `PATCH /api/prefs` `{key: text or null}` | the page's looks and habits, at most 100 KB (`prefs.json`) |
| `GET /api/engines?lang=tr` | `{speech: [model], assistant: [model], recommended: {speech, assistant}, apple: {available, reason}, helper: {available, reason}, hidden}`; a model has `right` (an assistant: per cent of our test passages handled wholly right, or null) and `retired` (no longer offered, still usable) |
| `POST /api/models/{id}?once=1` | `{}`, starts the download. 403 `offline` when the network is off and `once` is not 1 |
| `DELETE /api/models/{id}` | `{}`, cancels or deletes |

`model` = `{id, name, bytes, memory, licence, names, note, error_rate, fit, downloaded, partial, progress, error}`.
`partial`: the bytes on disk of a model that is not complete.
`fit` is `good`, `tight` (fits only without a recommended partner) or `too_big`; the
list holds only `good` and `tight` ones that know the language, best first, plus
anything downloaded so that it can be deleted. `hidden` counts the rest.

### Voice (`src/web/speech.rs`, `src/web/assistant.rs`)

| Request | Answer |
|---|---|
| `POST /api/transcribe?doc=&engine=local\|apple\|cloud&model=&lang=&names=&commands=0\|1&smart=&quote=0\|1&once=` WAV | `{text, raw, action: null\|"undo", warning, recording: N}`; `raw` is what was heard, before spoken punctuation was applied |
| `POST /api/docs/{id}/recordings` `{done: [N]}` | what came of these recordings is stored; they go after the time the user chose |
| `POST /api/assistant` `{utterance, lang, model, tools, context, sure?, once?}` | `{parts, calls, warning}`. `parts` is the utterance in order, each part `{text}` (to write), `{heard, calls}` (to do) or `{heard, maybe}` (write it and offer the calls); together they are every word of it, otherwise the server drops them. `calls` is all calls in one list. `sure: true`: the user made clear that this is an instruction |
| `POST /api/assistant/prepare` `{model, tools}` | `{}`; loads the model and reads the tools, which takes up to 45 s without a graphics chip. The page asks for it when dictation starts |
| `POST /api/assistant/write` `{instruction, text, lang, model, context, once?}` | `{text}`; new text for a passage the user asked to change |
| `GET /api/voices?lang=`, `POST /api/speak` `{text, lang, voice, rate}` | voices; a WAV |
| `POST /api/assistant/diagram` `{kind, about, text, title, lang, model, once?}` (`src/web/diagram.rs`) | `{title, mermaid, note}`; `kind` is `characters`, `story`, `timeline` or `mindmap`; `note` when only part of a long text was read. `DELETE` cancels |
| `POST /api/diagram/save?name=&kind=svg\|png` picture | `{path}`, a file in Downloads |

With `engine=apple`, Apple's language data may be missing. It is downloaded only
with the network switch on or `once=1`; otherwise 403 `offline`, and the page
asks, naming the host `Apple`.

`model` is a model id or `cloud`. `tools` is `[{name, description, parameters}]`
with `parameters` as a JSON schema, made by the page from its actions. `context`
is `{title, mode, before, after, selection}`, each text cut to 600 characters.

## Assistant helper protocol

`vocalink-assistant MODEL.gguf [--kv f16|q8]`: one JSON object per line. It says
`{"ready": true}` or `{"error"}` first.

| op | in | out |
|---|---|---|
| `judge` | `lang, before, phrase, after, meaning` | `{"command": bool}` |
| `decide` | `lang, utterance, tools, context, sure?` | `{"parts", "leads", "scores"}`: the parts as above, and per sentence how far "instruction" was ahead at the first question and in all. Calls are forced into shape by a grammar made from `tools` |
| `prepare` | `tools` | `{"prepared": true}`; the next `decide` with these tools is quick |
| `write` | `lang, instruction, text, context` | `{"text"}` |
| `fill` | `instruction, text, schema` | `{"value"}`, forced into the schema by a grammar |

## The page (`ui/js`)

Plain JavaScript modules, no build step. `ui/vendor` holds ProseMirror and Mermaid.

| Module | Job |
|---|---|
| `main.js` | starts everything; owns nothing |
| `core/api.js` | the only `fetch`; `core/prefs.js`: looks and habits, kept by the server; `core/dialogs.js`: messages, questions |
| `editor/editor.js` | the `Editor`: one ProseMirror view, one session (state with its own undo) per open document |
| `editor/schema.js`, `convert.js` | document JSON to ProseMirror and back |
| `editor/markdown.js` | shows Markdown lines rendered, except the one with the cursor |
| `editor/format.js`, `lists.js` | formatting commands; lists, their numbers and keys |
| `editor/diagram.js` | shows ```` ```mermaid ```` blocks as pictures (`<img>`), loading Mermaid only then; asks for saving with events |
| `editor/targets.js` | turns a target ("last 3 sentences") into ranges |
| `editor/dictated.js` | puts spoken text in place, takes it back |
| `actions.js`, `actions/*.js` | **the one list of everything the user can do**: entries by subject, joined in one order; used by buttons, keys, the palette and the voice |
| `voice/dictation.js`, `reading.js` | microphone, read aloud. A passage is sent to `/api/transcribe`, and so stored, as soon as it is cut; what is done with its words, and every button of a card, waits its turn in one queue |
| `voice/intent.js`, `voice/phrases/*.js` | instructions recognised without a model |
| `voice/assistant.js` | asks the model, runs its calls, offers Undo and "Write it instead" |
| `voice/parts.js` | places the `parts` of an assistant answer in the punctuated text |
| `voice/review.js`, `diff.js` | a rewrite shown before it counts |
| `voice/own.js`, `names.js` | the user's own commands; offers to remember a corrected name |
| `voice/diagram.js`, `recordings.js`, `wav.js` | makes and saves diagrams; writes down sound files (2 h, 1 GB) |
| `shell/*.js` | tabs, sidebar, palette, find, settings, setup |
| `shell/empty.js`, `templates.js`, `preview.js` | the start page |
| `shell/selbar.js`, `progress.js`, `mic.js` | the bar at selected text; words a day; the microphone |

### Editor

```js
const editor = new Editor(mountElement, { onChange(id), onSelect(), onFocus() });
editor.open(doc); editor.show(id); editor.close(id); editor.current;   // current session id or null
editor.replace(doc);            // new content from the server (restore): keeps the session, clears undo
editor.blocks(id?);             // document JSON blocks
editor.setSettings(settings);   // page size, font, language
editor.textAround(n);           // {before, after, selection} for the assistant
editor.resolve(target);         // -> [{from, to}] or throws a message for the user
editor.sentences(scope);        // -> {list: [{from, to, text}], from, to}; text as it is shown, without Markdown marks
editor.highlight(name, ranges); // "reading" or "find"; [] clears
editor.edit(fn);                // fn(tr) builds ONE undoable step
editor.insertDictated(text);    // -> "" or why nothing was written
editor.undoDictated();          // -> "" or why not
editor.outline(); editor.stats(); editor.undo(); editor.redo(); editor.focus();
// Toolbar: false when the mode cannot do it; active() says what applies at the cursor.
editor.toggleMark("b"|"i"|"u"|"s"|"sub"|"sup"); editor.setStyle("h1"); editor.setAlign("center"); editor.setFont(""); editor.setSize(0);
editor.toggleList("bullet"|"number"); editor.indent(1|-1); editor.setLine(1.5); editor.setLink(url|null); editor.link();
editor.changeCase("upper"|"lower"|"title"|"sentence"|undefined); editor.insertBreak("page"|"line");
editor.clearFormat(); editor.growFont(1|-1, onePoint); editor.copyFormat(); editor.pasteFormat(); editor.repeat();
editor.listTarget(t, "bullet"|"number"|null); editor.caseTarget(t, to); editor.pasteText(text);
editor.active();                // {style, align, font, size, b, i, u, s, sub, sup, list, line, link, indent, can: {…}}
// For actions. Each is one undo step, takes a target and says what it changed ("3 sentences").
editor.deleteTarget(t); editor.setTarget(t, text); editor.formatTarget(t, mark, on); editor.styleTarget(t, style);
editor.moveTarget(t, to); editor.selectTarget(t); editor.replaceText({ find, with, all, target });
editor.find(query, { matchCase }); editor.select({ from, to }); editor.quoteOpen(); editor.forgetDictated();
```

A target is
`{unit: "word"|"sentence"|"paragraph"|"line"|"section"|"document"|"selection"|"dictated", which: "current"|"last"|"next"|"first"|"final"|"all"|number, count: 1, containing: "text"}`.
"last" is counted back from the cursor, "final" from the end of the document.

### The app object

`main.js` makes one `app` and gives it to every module. Modules reach each other
only through it, so each can be tested with a small fake.

```js
app.editor                       // the Editor
app.api(path, { method, json, body })   // -> parsed answer, an ArrayBuffer when it is not JSON; throws Error with .code and .status (core/api.js)
app.prefs.get(key); app.prefs.set(key, value);   // kept in the browser
app.settings                     // the last answer of GET /api/settings
app.changeSettings(part)         // PATCH, then app.settings is new
app.engines                      // the last answer of GET /api/engines for app.lang
app.languages                    // the answer of GET /api/languages
app.lang                         // language of the current document, "en" without one
app.on(event, fn); app.emit(event, detail);   // "document" (another is shown), "documents", "settings", "engines", "dictation", "reading", "changed"

// "instruction": true | false, the instruction key is held. "selection": the selection moved.
// "dictation": {state: "idle" | "listening" | "thinking", level: 0..1, heard}; level comes often while
// listening, heard is the last passage. "reading": {on, paused}. Fields without news are left out.

app.message(text, { kind, actions: [{ label, run, keep }], sticky, dismissed })   // toast; `keep`: it stays after the button; kind: "info" | "done" | "error"; returns { close() }
app.ask({ title, text, buttons: [{ label, value, kind }], input })   // -> value (or {value, input}), null when dismissed
app.allowNetwork(host, why)      // -> "once" | "always" | null; says that the service sees the IP address
app.withNetwork(host, why, fn)   // fn(once); on the error "offline" asks, then runs fn again

app.docs.current                 // {id, title, mode, home, unsaved, settings, rev} or null
app.docs.tabs                    // the open ones, in order
await app.docs.create({ title, mode, blocks }); app.docs.open(id); app.docs.show(id); app.docs.close(id);
app.docs.openFile(); app.docs.save(id); app.docs.saveAs(id, format); app.docs.export(id, format);
app.docs.flush(id)               // what was typed is stored by the server
app.docs.setTitle(id, title); app.docs.change({ font, size, page, landscape, lang, names });

app.dictation.on; app.dictation.start(); app.dictation.stop(); app.dictation.toggle();
app.reading.on; app.reading.start(scopeOrRanges); app.reading.pause(); app.reading.skip(by); app.reading.stop();
app.dictation.pending(id, except); app.dictation.finished(id);   // passages of a document on their way; wait for them
app.assistant.model              // a model id, "cloud", or "" when there is none
app.assistant.write(instruction, text)   // -> new text
await app.quietVoice(id, own)    // stops listening and waits until the words of document `id` (or all) are written;
                                 // false: the user stays. `own` is the passage that asks for it, which is not waited for
app.show(panel)                  // "palette", "find", "settings", "settings/models", "library", "versions", "shortcuts", "setup"
app.run(id, args)                // runs an action, shows what it says, or its error
```

`core/*`, `shell/*` and `main.js` provide everything except `dictation`,
`reading` and `assistant` (`voice/*`), each made by
`create…(app)`: `createDictation`, `createReading`, `createAssistant`.
`actions.js` exports `actions`, `tools(app)` (those with `voice`, for the
model) and `byId(id)`.

The ids. For the voice too: `delete replace rewrite compose diagram format style
align list change_case move select go_to insert_text undo redo read_aloud stop_reading stop_dictating
new_document open_document save close_document switch_document find set_language
count_words answer`. For keys, buttons and the palette only: `save_as export
print rename_document next_tab previous_tab toggle_dictation undo_dictated bold
italic underline strikethrough subscript superscript grow_font shrink_font
grow_font_point shrink_font_point clear_format copy_format paste_format
paste_plain indent_more indent_less line_spacing page_break link repeat
replace_text find_next go_to_place move_up move_down nbsp nbhyphen insert_date
pause_reading read_next read_previous read_faster read_slower palette library
sidebar versions settings models shortcuts setup theme focus_mode quit
write_down`.

Choices kept in the browser that more than one module reads (`app.prefs`, all
strings): `engine` local, apple or cloud; `model.<lang>` speech model, empty for
the recommended one; `assistant` model id, `cloud` or `off`, empty for the
recommended one; `commands` 1 or 0, spoken punctuation; `instructions` 1 or 0;
`voice.<lang>` reading voice; `rate` 0.6 to 1.6; `word_keys` 1 or 0, Word's
meaning for keys that differ; `review` 1 or 0, show a rewrite before using it;
`selbar` 1 or 0; `goal` words a day; `progress` JSON `{"YYYY-MM-DD": words}`,
the last 60 days. A change emits "settings".

### Actions

```js
action({
  id: "delete",                       // stable; the tool's name for the assistant
  title: "Delete text",               // palette and shortcut list
  keys: ["mod+shift+K"],              // optional; also mac, word, wordMac (see actions.js)
  group: "Editing",                   // given by GROUPS in actions.js
  edits: true,                        // its keys do nothing in a field of the page
  base: false,                        // only its variants are listed
  would: (args) => "Remove …",        // what the voice offers when in doubt
  palette: true,                      // can run without arguments
  voice: { description: "...", parameters: { /* JSON schema */ } },  // optional: the assistant may use it
  when: (app) => true,                // optional: available now?
  variants: [{ title, keys, args }],  // optional: more keys, each running it with arguments
  on: "text",                         // or "document": what the voice's Undo has to check
  confirm: (app, args) => "Close it?",   // optional: asked first when it comes from the voice; "" for no question
  revert: (app, args) => () => {},    // optional: how the voice takes back what is no change of the text
  run: async (app, args) => "Removed 3 sentences",   // says what happened; throws a message for the user
});
```
