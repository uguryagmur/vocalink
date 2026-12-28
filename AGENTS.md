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
2. **AI models cannot reach the internet.** They run in child processes that are
   cut off before loading anything (on Windows: an AppContainer without network
   rights), prove it, and do not start if that fails.
3. **No word is lost.** Recordings are stored before they are transcribed, changes
   within a second, files with an untouched copy of the original. Delete means
   trash. A recording is deleted a day after its words were delivered (a
   setting), one that failed after 30 days.
4. **A word of the text is never removed on weak evidence**, and everything a
   voice command or the AI did is one Undo away, with "Write it instead" next to it.
5. **AI changes text only when told to.** Dictation is never "improved" silently.
6. **It stays free**: no servers, no paid services, GPL-3.0-or-later.

## Structure

    src/web/         HTTP: one file per area, each with its own routes()
    src/formats/     file formats: one file each, one line in FORMATS
    src/models/      catalog.rs (what exists), fit.rs (what suits), download.rs
    src/speech/      stt.rs, tts.rs, commands.rs (spoken punctuation)
    src/doc.rs       what a document is; diagram.rs: a filled form to Mermaid
    src/net.rs       the only door to the internet; gives out permits
    src/cloud.rs     AI services with the user's own key, through net.rs
    src/worker.rs    child processes; sandbox.rs, sandbox/ cut their network
    src/window.rs    the app's window; window/ per system, bin/: Linux's own program
    src/assistant.rs client of the language model process (crate llm/)
    src/store.rs     the library on disk; settings.rs; dialogs.rs; hardware.rs
    ui/js/           the page: core/, editor/, voice/, shell/, actions.js + actions/
    site/            the website (GitHub Pages)
    linux/, mac/,    packages, installers, the app bundle, Apple's dictation helper
    windows/
    .github/         builds and releases (docs/releasing.md)
    experiments/     measurements behind decisions, with their data
    tests/           see tests/README.md

Dependencies point one way: `web` → everything else → `doc`, `fault`. Nothing
below `web` knows HTTP; nothing outside `formats` knows a format; nothing outside
`net.rs` uses an HTTP client; in the page only `core/api.js` calls `fetch`, and
nothing in `editor/` knows the server.

## Patterns

- **One list, many uses.** Formats, models, languages and actions are tables.
  Buttons, keys, palette, voice, tests and docs are made from them. Adding a thing
  means adding an entry. If you need an `if id == "…"` elsewhere, the table lacks
  a field.
- **Fail closed, and say so.** No permit, no sandbox, a wrong checksum: refuse, with
  one plain sentence that says what to do next.
- **Errors**: `anyhow` everywhere; a `Fault` with a code only when the page must act
  on it. No `unwrap` outside tests, except on locks and things checked just above.
- **Blocking work** (models, files, programs) runs in `spawn_blocking` or a thread.
- **New dependency**: only if writing it ourselves is worse. It must be free, run
  without network, and be added to the reviewed list in `tests/security/code.rs`.
- **Old data keeps opening.** New fields get `#[serde(default)]` with the old
  meaning. Ids of formats, models and actions never change.
- **Text for the user** is short, plain English, without jargon. Never "she" or
  "her": the users are everybody.
- Comments explain why, not what. Small files; split one near 600 lines.

## The page

- Plain modules, no framework, no build step, nothing loaded from outside.
- All changes to a document go through `editor.edit()`: one call, one Undo step.
- Colours, sizes and spacing come from the variables in `ui/css/base.css`. Light,
  dark and sepia must all work; so must keyboard only and reduced motion.
- The writing comes first: controls stay out of the way until they are needed.

## Adding a file format

1. `src/formats/NAME.rs` with `pub const FORMAT: Format`. Choose the `mode`: `rich`
   if it has styles, `markdown`/`text` if the characters are the document.
2. One line in `FORMATS`. Dialogs, "save as", the website list and the general
   round-trip tests pick it up from there.
3. If another program does the work, go through `formats/convert.rs` (offline, with
   a time limit) and explain in `available` what is missing.
4. `save` returns notes for everything the format cannot hold. Tests: a real sample
   file, a damaged one, and an empty one.

A format that is only text needs just an extension in `formats/text.rs`.

## Adding an action, also for the voice

One `action({...})` in a file of `ui/js/actions/` (by subject), its id in `ORDER`
in `ui/js/actions.js` and in `GROUPS` there. After a key changes, run
`python tests/site/run.py --write-shortcuts`. With `voice`, the
assistant may use it: write the description for a small model (what it does, when
to use it, one example) and keep the parameters few and typed. Give common
instructions a pattern in `ui/js/voice/phrases/` so they work without a model. Add
cases to `experiments/assistant/`: instructions that must run it, and story
sentences that must not.

Actions that reach outside the document (close, delete, save elsewhere) ask first
when they come from the voice.

## Adding a formatting field

A new property of a run or block: in `src/doc.rs` (left out when it has no
effect), and raise `doc::FIELDS`, so that documents stored by an older version
are upgraded from their file (`formats::upgrade`) and saving never removes what
they did not know. Then `editor/schema.js` and `convert.js`, and every format;
paragraphs nobody changed stay byte for byte.

## Adding a diagram kind

`Kind` in `src/diagram.rs`: its instruction, the schema of the form and the
Mermaid text written from it, with hostile names in the tests. The model only
fills the form; it never writes Mermaid. Then the `diagram` tool in `ui/js/actions/`
and the template in `voice/diagram.js`. `ui/vendor/mermaid.min.js` has its
checksum in a test; pictures are shown as `<img>` only.

## Adding a system

A network cut with proof in `sandbox.rs` first: without it no helper starts. Then
folders in `main.rs`, window, dialogs and voice, a package script in its own
folder, a job in `release.yml` with the security tests, its file names in
`docs/releasing.md`, the website and `tests/site/run.py`.

## Adding a language

`src/languages.rs`, only if a catalog model has an error rate of **10 % or less** on
FLEURS for it. Add the rates to the catalog, a phrase file for the voice, and test
the segmentation of sentences. Spoken punctuation (`speech/commands.rs`) exists for
English and Turkish; other languages rely on the speech model's own punctuation.

## Choosing and adding AI models

The app shows only what suits the user's language **and** computer, best first.
A model earns a place by being the best at something for someone: a language, a
memory size, names, speed. Otherwise leave it out: a short list is a feature.

**Where facts come from.** Speech: the `transcribe_cpp` block in the model cards of
`huggingface.co/handy-computer` (FLEURS error rates measured on the converted file,
not the vendor's own numbers). Assistant: our own cases in `experiments/`; published
scores only choose what to try. Exact bytes and sha256: the `tree/main` API. Never
from memory.

**Must hold:** free licence that allows commercial use; its architecture exists in
the bundled `transcribe-cpp` / `llama-cpp-2`; thinking can be switched off. To be
recommended it was measured here. Its margins (`llm/src/decide.rs`) are set so that
it carries out no story passage of ours; then **new** cases, written by someone who
saw no result, check them: the first check of 2026 found 7 of 107 where the old
cases had said none. In doubt words are written and the instruction is offered.

**Memory.** A Mac's graphics chip may use about 2/3 of the memory (3/4 above
36 GB); on other computers we use half. Speech model + assistant must fit into that
together. Measure `memory`: for an assistant what it touches while it answers +
1 GB (`run.py` prints it), else the peak (`VmHWM` / `footprint`); if you cannot, use
file size + 0.5 GB for speech, file size + KV cache + 1 GB for the assistant.

| Memory | Speech | Assistant |
|---|---|---|
| 8 GB | light one of the language | Gemma 4 E2B |
| 16-128 GB | best one of the language | Gemma 4 E4B; bigger ones as further choices |

**Bigger is not better by itself.** The order in the catalog is the order of
recommendation. A bigger model goes first only when, on the same new cases (`run.py
compare`), it is at least 3 points better, carried out no more of the story, and
answers in about two seconds where it is recommended. So prefer mixture-of-experts
models among big ones, and offer nothing above 9B without a graphics chip. A model
nobody could try says so in its `note`.

**Weight quantization.** Speech models: `Q8_0` (Whisper large v3: `Q5_K_M`, for its
size). It equals F16 (within 0.02 points); `Q4_K_M` costs up to 0.6 points and is
not faster. Assistant: `Q4_K_M` or, better, a quantization-aware (QAT) or
`UD-Q4_K_XL` file. Below 4 bits instructions suffer; Q6 or Q8 only where memory is
plentiful and our cases show a gain.

**KV-cache quantization.** Contexts here are short (4096 tokens), so `Q8_0` saves
only 20-60 MB on the Qwen models, and the default is `F16`. Use `Q8` (keys and
values, needs flash attention) only for a model whose cache is over 500 MB, after
our cases gave the same score. Never `Q4`: it breaks reasoning. For models with
sliding-window attention set `swa_full` to false. Speech models manage their own
cache.

**Steps:** add the entry to `src/models/catalog.rs` with a comment naming the
source; run `experiments/assistant` (assistant) or `vocalink transcribe` on a few
sentences (speech); write the numbers down in the experiment's RESULTS.md; run
`experiments/speech/check_catalog.py` (sizes and checksums, needs the internet),
`tests/site/models.py` (the website's list) and `./test.sh`.

## Working on it

- `./run.sh` starts it, `./test.sh` runs every check. Run it before every commit to
  `main`; new behaviour comes with a test that fails without it.
- One subject per commit; the message says why. `main` always works.
- What loads a model runs under `flock /tmp/vocalink-heavy.lock`; what does not may
  run side by side. Timing checks run alone, at the end of `test.sh`.
- Several agents at once: one git worktree each, files owned by one of them, the
  contract in `docs/architecture.md` agreed first.
- Release: raise the version in `Cargo.toml`, write its `CHANGELOG.md` section and
  merge `main` into `release` (`docs/releasing.md`); the website links the latest.

## Traps

- macOS 27 kills a process that asks for a named sandbox profile ("no-network"). Only
  profile text is allowed; CI cannot see this (no macOS 27 machine yet).
- This is a SHA-256 git repository: `actions/checkout` cannot read it. The workflows
  use `git clone`.
- ggml's Metal backend can crash at exit; workers free the model, then `_exit`.
- A release is "latest" only with every system the one before had; it runs each
  system's own workflow first (`.github/release/`).
- `data/running` is locked while the app runs, `data/port` holds its port. On
  Windows only one byte of `running` is locked, so that others can read it.
- macOS menus take ⌘Z before the page sees it: undo is wired in `window.rs`.
- Cookies are shared between ports; ours has the port in its name. Open
  `http://127.0.0.1:PORT`, never `localhost`: `::1` comes first, and anyone may
  listen there. What the page remembers is the server's (`prefs.json`); tests reset it.
- A git dependency in `Cargo.toml` can have paths too long for Windows: use releases.
- `textutil` on a Mac drops named styles: `formats/looks.rs` writes headings by
  their look and recognises them again.
- Windows: an AppContainer may read almost nothing, so each file a helper needs
  is opened to it (`sandbox::allow_read`) before it starts; it cannot write. A
  UDP "send" succeeds there: the proof is that nothing comes back.
- Linux: WebKitGTK is only in the second program `vocalink-window` (cargo feature
  `window`), so that `vocalink` starts without it. The microphone needs
  GStreamer's "good" plugins.
- CMake caches keep old absolute paths when the folder is moved or copied:
  `cargo clean --release -p llama-cpp-sys-2` (or the crate that fails).
- Sub-agents stop after 90 minutes: cut their work to 70.
- The app's window has no `confirm()`, `prompt()` or `alert()`: use `app.ask`.
- A Mac does not report the release of a key pressed together with ⌘.
- The speech engine is built for the processor of the build machine by default. For
  packages `linux/package.sh` switches that off; else it crashes elsewhere.
- Cargo keeps test programs with old absolute paths when the folder is moved: touch
  the test files.
- Every download carries the licences of what is built in: `tools/third-party.py`
  collects them and fails for a new dependency without one. Add vendored code to `OURS`.
- GitHub's Macs are scarce and can take a day to get; releases do not wait for
  them. `tests/mac-types.sh` checks on Linux whether the Mac code
  compiles (part of `./test.sh`, once `rustup target add aarch64-apple-darwin`).
- GitHub's test machine has 2 cores: a browser test must wait for what it needs
  (`p.wait`), never for a time. Try it with `taskset -c 0-2`.

## Keeping this file true

Change it in the same commit when you add a module, a pattern, a promise, a step or
a trap. Remove what no longer holds. If code and this file disagree, find out which
is wrong and fix that one. Keep it under 250 lines; details go to `docs/`.
