# How the parts talk to each other

The contract between the parts of VocalInk. `AGENTS.md` has the rules; this file
has the details. Change it in the same commit as the code.

## Processes

| Process | Holds | Network |
|---|---|---|
| `vocalink` | the documents, the local server, the window | only through `src/net.rs`, only with a permit |
| `vocalink stt-worker` | the speech model | cut off by the operating system before anything loads |
| `vocalink-assistant` | the language model | same |
| `apple-dictation`, `say`, `espeak-ng`, `textutil`, `soffice` | one passage or file | started offline on a Mac (`worker::offline_command`) |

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

## HTTP API

On `localhost`, for the page only. Every request needs the cookie that the page
got when it was opened with `?k=`; every request that is not a GET
also needs the header `x-vocalink: 1`. Errors are
`{"error": text for the user, "code": null | "offline" | "conflict" | "changed_on_disk" | "no_file"}`.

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
| `POST /api/files/open` | shows the computer's dialog: `{docs, notes}`, `{cancelled: true}` or `{dialog: false}` when there is none |
| `GET /api/files/pending` | `{docs: [id], notes}`: what was opened from outside the page, each told once |
| `POST /api/files/upload?name=x.md` file | `{docs: [doc], notes}`; a draft, because the page cannot know the path |
| `POST /api/docs/{id}/save` `{force?}` | `{home, notes}`; writes the document's file. `no_file` without one; `changed_on_disk` when another program changed it, unless `force`. Refused, saying to use Save As, when the file cannot be built on without losing parts of it |
| `POST /api/docs/{id}/reload` | `{doc, notes}`; takes over what another program wrote into the file, the text here becomes a version |
| `POST /api/docs/{id}/save-as` `{format}` | shows the dialog: `{home, notes}`, `{cancelled: true}` or `{dialog: false}` |
| `POST /api/docs/{id}/export?format=md` | `{path, notes}`; a new file in Downloads, the document keeps its home |

Opening a file that already belongs to a document returns that document; if the
file changed on disk, its new content becomes a new revision and the old one a
version.

### Settings, computer, models (`src/web/settings.rs`, `src/web/models.rs`)

| Request | Answer |
|---|---|
| `GET /api/settings` | `{network, language, setup_done, cloud: {speech: {kind, url, model, has_key}, assistant: {...}}}` |
| `PATCH /api/settings` any part of it | the same, changed. `cloud.*.key` can be set (empty removes it) but is never sent back |
| `GET /api/hardware` | `{memory, cpu, cores, gpu, budget, summary}`; sizes in bytes |
| `GET /api/languages` | `[{code, name, native, rtl}]`, only those with a good speech model |
| `GET /api/engines?lang=tr` | `{speech: [model], assistant: [model], recommended: {speech, assistant}, apple: {available, reason}, helper: {available, reason}, hidden}` |
| `POST /api/models/{id}?once=1` | `{}`, starts the download. 403 `offline` when the network is off and `once` is not 1 |
| `DELETE /api/models/{id}` | `{}`, cancels or deletes |

`model` = `{id, name, bytes, memory, licence, names, note, error_rate, fit, downloaded, progress, error}`.
`fit` is `good`, `tight` (fits only without a recommended partner) or `too_big`; the
list holds only `good` and `tight` ones that know the language, best first, plus
anything downloaded so that it can be deleted. `hidden` counts the rest.

### Voice (`src/web/speech.rs`, `src/web/assistant.rs`)

| Request | Answer |
|---|---|
| `POST /api/transcribe?doc=&engine=local\|apple\|cloud&model=&lang=&names=&commands=0\|1&smart=&quote=0\|1&once=` WAV | `{text, raw, action: null\|"undo", warning}`; `raw` is what was heard, before spoken punctuation was applied |
| `POST /api/assistant` `{utterance, lang, model, tools, context, once?}` | `{calls: [{tool, args}], warning}`; no calls means: this was dictation |
| `POST /api/assistant/prepare` `{model, tools}` | `{}`; loads the model and reads the tools, which takes up to 45 s without a graphics chip. The page asks for it when dictation starts |
| `POST /api/assistant/write` `{instruction, text, lang, model, context, once?}` | `{text}`; new text for a passage the user asked to change |
| `GET /api/voices?lang=`, `POST /api/speak` `{text, lang, voice, rate}` | voices; a WAV |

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
| `decide` | `lang, utterance, tools, context` | `{"calls": [{"tool", "args"}]}`, forced into shape by a grammar made from `tools` |
| `prepare` | `tools` | `{"prepared": true}`; the next `decide` with these tools is quick |
| `write` | `lang, instruction, text, context` | `{"text"}` |

## The page (`ui/js`)

Plain JavaScript modules, no build step. `ui/vendor` holds ProseMirror.

| Module | Job |
|---|---|
| `main.js` | starts everything; owns nothing |
| `core/api.js` | the only `fetch`; `core/prefs.js`: looks and habits kept in the browser; `core/dialogs.js`: messages, questions |
| `editor/editor.js` | the `Editor`: one ProseMirror view, one session (state with its own undo) per open document |
| `editor/schema.js`, `convert.js` | document JSON to ProseMirror and back |
| `editor/markdown.js` | shows Markdown lines rendered, except the one with the cursor |
| `editor/targets.js` | turns a target ("last 3 sentences") into ranges |
| `editor/dictated.js` | puts spoken text in place, takes it back |
| `actions.js` | **the one list of everything the user can do**: used by buttons, keys, the command palette and the voice assistant |
| `voice/dictation.js`, `reading.js` | microphone, read aloud |
| `voice/intent.js`, `voice/phrases/*.js` | instructions recognised without a model |
| `voice/assistant.js` | asks the model, runs its calls, offers Undo and "Write it instead" |
| `shell/*.js` | tabs, sidebar, palette, find, settings, setup |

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
editor.toggleMark("b"); editor.setStyle("h1"); editor.setAlign("center"); editor.setFont(""); editor.setSize(0);
editor.active();                // {style, align, font, size, b, i, u, can: {b, i, u, style, align, font, size}}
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

The ids. For the voice too: `delete replace rewrite compose format style align
move select go_to insert_text undo redo read_aloud stop_reading stop_dictating
new_document open_document save close_document switch_document find set_language
count_words answer`. For keys, buttons and the palette only: `save_as export
print rename_document next_tab previous_tab toggle_dictation undo_dictated bold
italic underline pause_reading read_next read_previous read_faster read_slower
palette library sidebar versions settings models shortcuts setup theme
focus_mode quit`.

Choices kept in the browser that more than one module reads (`app.prefs`, all
strings): `engine` local, apple or cloud; `model.<lang>` speech model, empty for
the recommended one; `assistant` model id, `cloud` or `off`, empty for the
recommended one; `commands` 1 or 0, spoken punctuation; `instructions` 1 or 0;
`voice.<lang>` reading voice; `rate` 0.6 to 1.6. A change emits "settings".

### Actions

```js
action({
  id: "delete",                       // stable; the tool's name for the assistant
  title: "Delete text",               // palette and shortcut list
  keys: ["mod+shift+K"],              // optional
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
