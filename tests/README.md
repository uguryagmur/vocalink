# Tests

    ./test.sh

Runs everything and ends with PASS, FAIL or SKIP for each step.

- `VOCALINK_PYTHON`: a python3 that has Playwright with Chromium (default `python3`).
- `VOCALINK_MODELS`: a folder of downloaded models, only read (default: the
  developer's). Without a speech model and espeak-ng the dictation parts are
  skipped.
- `strace` and `unshare -rn` are used when they work, and skipped otherwise.

No test downloads anything or contacts the internet.

## Layers

| Where | What it covers |
|---|---|
| unit tests in `src/` | command rules, Word files, saving, judge and download handling |
| `tests/api.rs` | the server's HTTP API against the real program |
| `tests/ui/run.py` | the page in a browser; model, transcription and speech routes are faked |
| `tests/e2e/run.py` | the real page and server, a fake microphone, a real speech model: quotes, new paragraph, comma, scratch that, Word round trip, deleting a model, the page's content policy |
| `tests/security.rs`, `tests/security/` | nothing can leave the computer (below) |

## Security tests

| Test | Shows | Does not show |
|---|---|---|
| helper probes | after their own cut, both AI helpers are refused a TCP and a UDP socket | other ways out, such as asking another program through a local (unix) socket |
| socket watcher (Linux) | the speech and command helpers are filtered; the program and its children were never seen holding a non-local internet socket during a full use | a socket that lived for less than a sampling pause (about a millisecond or more) |
| only loopback (Linux) | everything still works with no network at all | that nothing tries: a failed attempt would be ignored |
| strace (Linux) | every `connect`, `sendto`, `sendmsg` of the whole process tree stays local, also failed attempts | paths the full use does not take |
| source checks | the one outside address is the model download, started only by the Download button's route; the page loads nothing external; no unreviewed dependency | what the libraries do inside (the three runtime tests look at that) |
| content policy (here and e2e) | the browser refuses a fetch and an image to outside | leaving by navigating the page somewhere else |

The server itself is not cut off from the network (it has to download models);
it is only watched. The command model part of the full use runs only when a
model in `src/command_models.rs` is in the models folder.

On a Mac the watcher, loopback and strace tests do not exist; the Mac build
checks the probes and the running program's sockets with `lsof`
(`.github/workflows/mac.yml`). Apple's dictation may ask macOS to fetch Apple's
language data; macOS does that itself, outside this program's sandbox.
