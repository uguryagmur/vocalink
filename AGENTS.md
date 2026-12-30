# VocalInk: rules for everyone who changes it, people and AI agents

VocalInk is a free, offline writing app: talk to write, listen to what you wrote.
A Rust program serves a page to its own window (the browser where it cannot
make one). It runs on macOS, Windows and Linux.
Users are not technical: authors, lawyers, anybody. `docs/architecture.md` has
the exact interfaces between the parts; read it before touching one.

## Promises to the user

These win over every feature. Each has a test; a change that needs to weaken one
of those tests is wrong until the owner says otherwise.

1. **Nothing leaves the computer unasked**: no text, no voice, no IP address. The
   network switch is off by default. Whoever would see the IP address is named
   before the first connection. No telemetry, no update check, no web fonts.
   (`tests/security.rs`, `tests/security/`, content policy in `tests/e2e`)
2. **AI models cannot reach the internet.** They run in child processes that are
   cut off and shut in before loading anything, prove it, and do not start if the
   network cut fails. (probes in `tests/security.rs` and each system's workflow)
3. **No word is lost.** Recordings are stored before they are transcribed, changes
   within a second, files with an untouched copy of the original. Delete means
   trash. A recording is deleted a day after its words were delivered (a
   setting), one that was not after 30 days of use. (`tests/server.rs`,
   `trash.rs`, `files.rs`, `fuzz.rs`)
4. **A word of the text is never removed on weak evidence**, and everything a
   voice command or the AI did is one Undo away, with "Write it instead" next to
   it. (`speech/commands.rs`, `tests/ui/voice.py`, `joined.py`)
5. **AI changes text only when told to.** Dictation is never "improved" silently;
   AI Editing only suggests. (`tests/editing.rs`, `tests/ui/editing.py`)
6. **It stays free**: no servers, no paid services, GPL-3.0-or-later.

## Structure

    src/web/         HTTP: one file per area, each with its own routes()
    src/formats/     file formats: one line each in FORMATS; docx/ is Word
    src/models/      catalog.rs (what exists), fit.rs, context.rs, speeds.rs, download.rs
    src/speech/      stt.rs, tts.rs, commands.rs (spoken punctuation)
    src/editing/     AI Editing: pieces, checks, notes, story, rulesets (words/), the loop
    src/doc.rs       what a document is; diagram.rs: a filled form to Mermaid
    src/net.rs       the only door to the internet; gives out permits
    src/cloud.rs     AI services with the user's own key, through net.rs
    src/worker.rs    child processes; sandbox.rs, sandbox/ shut them in
    src/window.rs    the app's window; window/ per system, bin/: Linux's own program
    src/assistant.rs client of the language model process (crate llm/); prompts.rs
    src/store.rs     the library; store/: documents, versions, files, trash
    src/             recordings, settings, dialogs, hardware, languages, threads, single
    ui/js/           the page: core/, editor/, voice/, shell/, actions.js + actions/
    site/            the website (GitHub Pages)
    linux/, mac/,    packages, installers, the app bundle, Apple's dictation helper
    windows/, tools/ builds and checks (.github/, docs/releasing.md)
    experiments/     measurements behind decisions, with their data
    tests/           see tests/README.md

Dependencies point one way: `web` → everything else → `doc`, `fault`. Nothing
below `web` knows HTTP; nothing outside `formats` knows a format; nothing outside
`net.rs` uses an HTTP client; in the page only `core/api.js` calls `fetch`, and
nothing in `editor/` knows the server.

## Patterns

- **One list, many uses.** Formats, models, languages, actions and settings are
  tables; buttons, keys, palette, voice, tests and docs are made from them. If you
  need an `if id == "…"` elsewhere, the table lacks a field.
- **Fail closed, and say so.** No permit, no sandbox, a wrong checksum: refuse,
  with one plain sentence that says what to do next.
- **Errors**: `anyhow` everywhere; a `Fault` with a code only when the page must
  act on it. No `unwrap` outside tests, except on locks and things checked above.
- **Blocking work** (files, programs, the store, settings) runs in `blocking()` or
  a thread. No converter or model runs under the store's lock.
- **New dependency**: only if writing it ourselves is worse. Free, runs without
  network, and added to the reviewed list in `tests/security/code.rs`.
- **Old data keeps opening.** New fields get `#[serde(default)]` with the old
  meaning. Ids of formats, models and actions never change.
- **Text for the user** is short, plain English, without jargon. Never "she" or
  "her": the users are everybody.
- Comments explain why, not what. Small files; split one near 600 lines.

## Rules learned from mistakes

Words and files:
- What is kept for the user (recording, version, export) gets its name only when
  complete and synced, and can be found and brought back inside the app. The page
  says "kept" only when the server said it stored it.
- After the last `await` before something is closed or replaced, check again that
  nothing is unsaved.
- What the page reads from a file has a size limit: tabs reopen at every start.
- A comparison cut short by its time limit refuses; it never saves a rough result.
  Words the user typed never carry another author's name. What a file holds that
  the page does not show is told in a full sentence on opening.

Privacy and safety:
- A cookie on 127.0.0.1 is seen by every port: never the proof of who asks.
- Every `/api/` answer is `no-store`. Logs never hold the text or the session key;
  what a user wrote never goes on a command line.
- Text from a file or the clipboard is cleaned before it goes into a `style`.
- A helper writes nothing: the server puts what it needs there first, and a new
  file it must read goes into `sandbox.rs`. Every program given the user's text
  starts through `worker::offline_command`.
- The browser fallback keeps the window's promises, or the page says which not.
- A change to what is sent to a service changes README "Privacy" and the text in
  Settings in the same commit.

Models and child processes:
- Every job of a helper can be cancelled; a refusal never unloads the model.
  A child process has a time limit and ends with its pipe; Quit never waits for it.
- Limits on text for a model are counted in tokens, before it starts. Every question
  starts from an empty context; what must be remembered is notes that code bounds.
- Memory is what a model holds (`own`) and file pages (`cached`); a peak that
  includes the mapped file is not a need.

The page:
- Never replace the whole document to make one Undo step: positions must survive.
- What grows with the document (find, highlights, sound) gets a limit and a line
  in `editor.py speed`.
- A redraw never moves the focus or clears a field; progress updates its own row.
- State is never shown by colour, background or shadow alone (forced colours).
  Text the user wrote gets `dir="auto"` wherever the interface shows it.
- All changes to a document go through `editor.edit()`: one call, one Undo step.
- Plain modules, no framework, no build step, nothing loaded from outside.
- Colours, sizes and spacing come from `ui/css/base.css`. Light, dark and sepia
  must work; so must keyboard only, reduced motion, 200 % size and 360 px.
- The writing comes first: controls stay out of the way until they are needed.

## Adding a file format

1. `src/formats/NAME.rs` with `pub const FORMAT: Format`. `mode`: `rich` if it has
   styles, `markdown`/`text` if the characters are the document. A format that is
   only text needs just an extension in `formats/text.rs`.
2. One line in `FORMATS`. Dialogs, "save as", the website and round trips follow.
3. If another program does the work, go through `formats/convert.rs` (offline,
   shut in, time limit) and explain in `available` what is missing.
4. `save` returns notes for everything the format cannot hold. Tests: a real
   sample file, a damaged one, an empty one.

## Adding an action

One `action({...})` in a file of `ui/js/actions/`, its id in `GROUPS` and `ORDER`
in `ui/js/actions.js`. **Every action says its `effect` and how the assistant may
use it**: `voice`, `ai.does`, `ai.as` or `ai.never` (`docs/architecture.md`, "The
harness"). Whatever changes the network, services, keys or addresses, or deletes
for good, is `never`; what leaves the app is `outside` and asks first. After a key
changes, run `python tests/site/run.py --write-shortcuts`.

Prefer `ai` to `voice`: a new `voice` tool, or new words in one, changes what the
model was measured with. Then write the description for a small model (what it
does, when to use it, one example), keep parameters few and typed, run
`tests/ui/voice.py --write-tools` and add cases to `experiments/assistant/`:
instructions that must run it, story sentences that must not. Common instructions
get a pattern in `ui/js/voice/phrases/` so they work without a model.

## Adding a setting

One entry in `ui/js/core/options.js`, with the id of its field on the settings
page; that makes the assistant reach it. Network, services, keys and addresses are
`ai: never`. `tests/ui/voice/reach.py` fails for a field without an entry.

## Adding or changing a ruleset

A text in `src/editing/words/` and a line in `SHIPPED` (`editing/rules.rs`):
id (never changes), name, one-line `about`, `level`. Write it like a brief for a
human editor: what to change, what to leave alone, when in doubt leave it, at most
4,000 characters. Measure needless changes on clean text with `experiments/editing`
before you say what it does.

## Adding a formatting field

A new property of a run or block: in `src/doc.rs` (left out when it has no
effect), and raise `doc::FIELDS`, so that older documents are upgraded from their
file and saving never removes what they did not know. Then `editor/schema.js` and
`convert.js`, and every format; paragraphs nobody changed stay byte for byte.

## Adding a diagram kind, a language, a system

- Diagram: `Kind` in `src/diagram.rs` (instruction, form schema, Mermaid written
  from it, hostile names in the tests): the model never writes Mermaid. Then the
  `diagram` tool and `voice/diagram.js`. Pictures are shown as `<img>` only;
  Mermaid is updated by `tools/vendor-mermaid.sh`.
- Language: `src/languages.rs`, only if a catalog model has an error rate of
  **10 % or less** on FLEURS for it. Rates into the catalog, a test of sentence
  segmentation; a phrase file for the voice is optional (spoken punctuation is
  English and Turkish only).
- System: a network cut with proof in `sandbox.rs` first: without it no helper
  starts. Then folders in `main.rs`, window, dialogs and voice, a package script,
  a job in `release.yml` with the security tests, file names in
  `docs/releasing.md`, the website and `tests/site/run.py`.

## Choosing and adding AI models

Read `docs/models.md` first. A model earns a place by being the best at something
for someone; it was measured here; its margins let it carry out at most 1 in 100
of our story passages; bytes and checksums come from the source, never from memory.

## Working on it

- `./run.sh` starts it, `./test.sh` runs every check. Run it before every commit to
  `main`; new behaviour comes with a test that fails without it. "No failures"
  counts only if no browser suite was skipped (`VOCALINK_PYTHON`).
- One subject per commit; the message says why. `main` always works.
- Work goes to `next`; `main` is what the next release is made from; `release`
  publishes. A test for one system only says in a comment what covers the others.
- What loads a model runs under `flock /tmp/vocalink-heavy.lock`. Timing checks run
  alone. Several agents at once: one git worktree and own files each, contract first.
- Moving or renaming a source file: `git grep` its old name, also in
  `experiments/` and `docs/`.
- Releases (`docs/releasing.md`): notes go under `## Next` in `CHANGELOG.md`.
  Rust is pinned in `rust-toolchain.toml`, builds use `--locked`, CI gets models
  with `tools/get-models.sh`. Vendored code comes from a script in `tools/`, and
  what is built in is checked weekly (`tools/audit.py`). Sign the Mac bundle inside
  out, never `--deep`; Windows links the C++ runtime statically.

## Traps

- macOS 27 kills a process that asks for a named sandbox profile ("no-network").
  Only profile text is allowed; CI cannot see this (no macOS 27 machine yet).
- This is a SHA-256 git repository: `actions/checkout` cannot read it. The
  workflows fetch it with `git` themselves.
- ggml's Metal backend can crash at exit; workers free the model, then `_exit`.
- On Windows only one byte of `data/running` is locked, so that others can read it.
- macOS menus take ⌘Z first (undo is wired in `window.rs`); keys let go with ⌘ are not reported.
- Open `http://127.0.0.1:PORT`, never `localhost`: `::1` comes first, and anyone
  may listen there. What the page remembers is the server's (`prefs.json`); tests
  reset it.
- `llama-cpp-2` comes from git, because no release knows Qwen4 yet. Its paths are
  too long for Windows without `git config --global core.longpaths true` and a
  short `CARGO_HOME`.
- `textutil` on a Mac drops named styles: `formats/looks.rs` knows headings by their look.
- Windows: an AppContainer may read almost nothing, so each file a helper needs is
  opened to it (`sandbox::allow_read`). A UDP "send" succeeds there: the proof is
  that nothing comes back.
- Linux: WebKitGTK is only in `vocalink-window` (cargo feature `window`), so that
  `vocalink` starts without it. The microphone needs GStreamer's "good" plugins.
- A moved or copied folder keeps old absolute paths: `cargo clean --release -p
  llama-cpp-sys-2` (or the crate that fails), and touch the test files.
- The app's window has no `confirm()`, `prompt()` or `alert()`: use `app.ask`.
- The speech engine is built for the build machine's processor by default;
  `linux/package.sh` switches that off, else packages crash elsewhere.
- Every download carries the licences of what is built in: `tools/third-party.py`
  fails for a new dependency without one. Add vendored code to `OURS`.
- `tests/mac-types.sh` and `windows-types.sh` check that Mac and Windows code compiles.
- GitHub's test machine is slow: a browser test waits for what it needs (`p.wait`),
  never for a time. It closes every page it opens: one left open takes the files of
  later tests. The page is built into the program: `cargo build` before testing it.

## Keeping this file true

Change it in the same commit when you add a module, a pattern, a promise, a step or
a trap. Remove what no longer holds. If code and this file disagree, find out which
is wrong and fix that one. Keep it under 250 lines; details go to `docs/`.
