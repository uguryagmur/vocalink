# Tests

    ./test.sh

Runs everything and ends with PASS, FAIL or SKIP for each step.

- `VOCALINK_PYTHON`: a python3 that has Playwright with Chromium (default `python3`).
- `VOCALINK_MODELS`: a folder of downloaded models, only read (default: the
  developer's). Without a speech model and espeak-ng the dictation parts are
  skipped.
- `strace` and `unshare -rn` are used when they work, and skipped otherwise.

No test downloads anything. One security test looks up example.com to see that
names can be looked up at all, so that one question leaves the computer.

Without Playwright the browser suites are not run, and the summary says so; do
not read "no failures" as their passing. In CI (`linux.yml`) every `SKIPPED` or
`SKIP` that its short list does not name fails the run.

The release scripts are checked against stand-ins by `.github/release/test.sh`,
the licences of what is built in by `tools/third-party.py OUT.txt [TARGET]`.
Both are part of `./test.sh`. The workflows get their models with
`tools/get-models.sh`, at the catalog's revision and checksum.

## One test

    cargo test --release --test files NAME    # one Rust test; NAME: part of its name
    cargo build --release --workspace         # first, before a page test
    python3 tests/ui/run.py NAME              # one page test

## Layers

| Where | What it covers |
|---|---|
| unit tests in `src/` | spoken punctuation, every file format, saving, model choice, downloads, settings |
| `tests/mac-types.sh` | on Linux: the Mac code of the program still compiles (types only; not the assistant helper). Needs `rustup target add aarch64-apple-darwin` once |
| `tests/windows-types.sh` | on Linux: the Windows code still compiles (types only) |
| `mac/check-page.sh` | on a Mac, by `mac.yml`: the page in the app's window has loaded and opens a file |
| `tests/api.rs`, `files.rs`, `models.rs`, `cloud.rs` | the HTTP API of the real program; files on disk with a fake dialog; what other computers are offered; cloud services played by a local server |
| `tests/assistant.rs` | the assistant's routes, and the real model when it is there |
| `tests/server.rs`, `trash.rs`, `fuzz.rs` | sign-in, recordings and quitting; versions and delete for good; random edits and damaged files |
| `tests/editing.rs` | AI Editing with a fake model: a kill, no answer, hard texts, no files left |
| `tests/ui/editing.py` | suggestions in the page against a stand-in server |
| `tests/ui/voice/reach.py` | every action and setting can be reached by the assistant, the network never |
| `tests/ui/session.py` | the page signs in with the secret and keeps it over a reload |
| `tests/ui/run.py` | the page in a browser with the real server; models and voice are faked |
| `tests/ui/editor.py` | the editor alone; `editor.py speed` measures it and runs alone |
| `tests/ui/voice.py` | every action by voice, dictation, reading, with the real editor and faked models. `--write-tools` rewrites `experiments/assistant/tools.json` from `ui/js/actions/` |
| `tests/ui/diagram.py` | diagrams: the pictures, the commands, the templates, hostile text |
| `tests/ui/joined.py` | the real page with the real voice modules, only the models faked: closing while words are on their way, cards, the network question |
| `tests/e2e/run.py` | nothing faked but the microphone: dictation, a spoken instruction done and undone, a story sentence that only sounds like one, Word round trip, deleting a model, the content policy |
| `tests/site/run.py` | the website: loads nothing from outside, works without JavaScript, each system's downloads, suggests the same models as the program; the documents' links and `docs/shortcuts.md` against the actions (`--write-shortcuts` writes it) |
| `tests/security.rs`, `tests/security/` | nothing can leave the computer (below) |

Each browser suite takes names of tests and `i/n` for one of n parts. Tests that
load a model share one lock, so they never run at the same time.
`VOCALINK_BROWSER=webkit` runs a page suite in the engine of the Mac and Linux
windows; what only Chromium can do is printed as SKIPPED.
`VOCALINK_DELAY=250` lets every answer of the server come 250 ms later in
`run.py`, `joined.py`, `editing.py` and `reach.py`, as on GitHub's slow disks: a
test that fails only then waits for a time instead of for what it needs.

## Security tests

| Test | Shows | Does not show |
|---|---|---|
| helper probes | after their own cut, both AI helpers are refused TCP and UDP, can read or write no data file and start no program (the last two need Landlock on Linux) | other ways out, such as asking another program. On Linux every socket is refused, unix ones too, but the probes do not try one |
| socket watcher (Linux) | the speech and command helpers are filtered; the program and its children were never seen holding a non-local internet socket during a full use | a socket that lived for less than a sampling pause (about a millisecond or more) |
| only loopback (Linux) | everything still works with no network at all | that nothing tries: a failed attempt would be ignored |
| strace (Linux) | every `connect`, `sendto`, `sendmsg` of the whole process tree stays local, also failed attempts | paths the full use does not take |
| source checks | connections are made in `src/net.rs` only, and only with a permit; the page loads nothing external; no unreviewed dependency | what the libraries do inside (the three runtime tests look at that) |
| content policy (here and e2e) | the browser refuses a fetch and an image to outside | leaving by navigating the page somewhere else |

The server itself is not cut off from the network (it has to download models);
it is only watched. The assistant part of the full use runs only when an
assistant of the catalog is in the models folder.

On a Mac the watcher, loopback and strace tests do not exist; the Mac build
checks the probes and the running program's sockets with `lsof`
(`.github/workflows/mac.yml`). Apple's language data is fetched by macOS
itself, outside this program's sandbox, and only after the user agreed.
