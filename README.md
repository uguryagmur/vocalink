<p align="center"><img src="assets/brand/logo.png" alt="VocalInk — AI for authors" width="240"></p>

A writing app for a book author: talk to write, then have any sentence,
paragraph or chapter read back. Free, and the writing and listening happen
entirely on her own computer — no account, no API.

## Put it on the Mac

Needs macOS 26 or later (Golden Gate is fine) on Apple Silicon.

1. In Terminal: `xcode-select --install` (Apple's free command line tools).
2. Install Rust from <https://rustup.rs>.
3. `git clone https://github.com/uguryagmur/vocalink.git && cd vocalink`
4. `./mac/build-app.sh`
5. Drag `dist/VocalInk.app` to Applications and double-click it.

The first time, macOS asks for the microphone, and maybe for speech recognition
(Apple dictation). Press **Models…** and download *Cohere Transcribe 2* for
English (2.4 GB, once), and *Whisper large v3 turbo* (0.9 GB) if you write in
Turkish or want names spelled right.

## Privacy

What the app does:

- Speech is turned into text, and text into speech, on this computer.
- The only connections it makes are to download a model **when you press
  Download** (from huggingface.co; nothing about your writing is sent). Apple
  dictation may also have macOS fetch Apple's language data the first time.
- It has its own window, not a web browser, so no browser extension or browser
  spell-checking service can see the text. The page is not allowed to contact
  anything but the app, and other accounts on the Mac cannot read through it.
- Books are kept in `~/VocalInk`, which iCloud Drive does not sync.

After the models are downloaded you can prove it: turn Wi-Fi off and everything
still works. A free firewall such as [LuLu](https://objective-see.org/products/lulu.html)
will show that VocalInk asks for nothing.

What no app can promise, so look after these yourself:

- Backups and copies: Time Machine, or a Word file you email or put in iCloud.
- Other software on the Mac with access to the screen, the keyboard or your files.
- Apple features you invoke on selected text (Look Up, Translate, Writing Tools)
  and Handoff's shared clipboard are Apple's, not the app's.
- Turn on FileVault, so a lost MacBook does not give away the book. The voice
  recordings are kept too (see below).

Run on Linux, or with `--browser`, the editor opens in a web browser. Then that
browser's extensions can read it, and so can other accounts on the computer,
through the local port. Use the app for the real book.

## Quitting

Use ⌘Q, **Quit** or the red window button: the app saves first. Quitting from
the Dock, logging out or restarting does not wait, so the last second of typing
and words still being transcribed can be missing (their recordings are kept).

## Using it

| To | Do |
|---|---|
| Dictate | **Dictate** (⌘ ⇧ D). Text appears each time you pause. |
| New paragraph or line by voice | Say only “new paragraph” / “new line” (“yeni paragraf” / “yeni satır”) |
| Hear it | **Sentence**, **Paragraph** (⌘ ⇧ R), **Chapter**, **From cursor**, **Selection** |
| Fix what you heard | **Stop** (Esc) leaves the cursor at that sentence |
| Make a chapter | Style **Heading 1**; chapters are listed on the left |
| Get names spelled right | Type them in **Names to recognise** (greyed out if the model ignores them) |
| Go back | **History** (a version is kept every 10 minutes of writing) |

Nicer Mac voices: System Settings → Accessibility → Read & Speak → System
voice → manage voices, then download an *Enhanced* or *Premium* one.

## Word files

**Open Word file…** takes a copy; your file is never changed. **Save as Word**
writes a new file to Downloads.

The screen shows paragraphs, headings, bold, italic, underline, fonts and sizes.
The rest of your file — indents, margins, line spacing, page numbers, headers,
footnotes, tables, pictures, comments — is not shown but is kept in the saved
file. Paragraphs you did not touch are saved exactly as they were. Where you did
change something, the words you left alone keep their formatting, and footnote
marks, pictures, fields and comments stay in the file, also when you split or
merge paragraphs. If you delete all the text around a footnote or picture, the
mark stays and saving tells you.

This was checked with 96 test documents and thousands of random edits, not with
Microsoft Word itself. Open the first few saved files in Word and look.

## Which model

Word errors on 60 read-aloud sentences per language (FLEURS test set), so free
dictation in her own voice will differ. Lower is better.

| Model | English | Turkish | Uses the names box | Size |
|---|---|---|---|---|
| Cohere Transcribe 2 | **3.4%** | — | no | 2.4 GB |
| Qwen3-ASR 1.7B | 4.3% | 9.4% | yes | 2.2 GB |
| Whisper large v3 | 5.2% | 8.8% | yes | 1.2 GB |
| Whisper large v3 turbo | 5.7% | **8.7%** | yes | 0.9 GB |
| Nemotron 3.5 | 10.2% | 16.4% | yes | 0.8 GB |

For a novel with unusual names, try Qwen3-ASR with the names typed in.

## Where things are (Mac)

- `~/VocalInk/docs` — the books; `versions`, `trash` and `originals` (imported
  Word files) beside it. Delete only moves a book to `trash`.
- `~/VocalInk/audio` — every dictated recording (about 115 MB per hour of
  speech; safe to delete)
- `~/Library/Application Support/VocalInk/models` — downloaded models
- `~/Library/Logs/VocalInk.log` — look here if the app seems to do nothing

Back up `~/VocalInk`.

## Not in this version

Editing tables, pictures, lists, footnotes, headers or page numbers; page breaks
on screen for new pages; voice commands other than new paragraph/line; iPhone.

## Development

    ./run.sh       # builds and opens the editor in the browser (Linux or Mac)

Documents and models then stay in `./data`; reading aloud on Linux uses
`espeak-ng`, a robotic stand-in. `cargo test --release` runs the tests (`cmake`
must be on the path, see `run.sh`). `vocalink transcribe MODEL LANG file.wav…`
transcribes files, for comparing models.

    src/     the program: documents, Word files, speech, the Mac window
    ui/      the editor page (plain HTML/JS, built into the program)
    mac/     app bundle script and the Swift helper for Apple dictation
    assets/  logo, icon, and the small Silero speech detector (MIT)
