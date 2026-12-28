<p align="center"><img src="assets/brand/logo.png" alt="VocalInk" width="240"></p>

Talk to write, then have any sentence, paragraph or chapter read back to you. For
authors, lawyers and everybody else who thinks faster than they type. Free and
open source; the writing and listening happen on your own computer.

## Put it on the Mac

Needs macOS 26 or later (Golden Gate is fine) on Apple Silicon.

1. In Terminal: `xcode-select --install` (Apple's free command line tools).
2. Install Rust from <https://rustup.rs>.
3. `git clone https://github.com/uguryagmur/vocalink.git && cd vocalink`
4. `./mac/build-app.sh`
5. Drag `dist/VocalInk.app` to Applications and double-click it.

The first time, macOS asks for the microphone, and maybe for speech recognition
(Apple dictation). In **Settings → AI models** download:

- *Cohere Transcribe 2* to dictate in English (2.4 GB, once),
- *Qwen 3.5 4B* so that spoken commands are understood well (2.7 GB, once),
- *Whisper large v3 turbo* (0.9 GB) if you write in Turkish or want names
  spelled right.

The same place deletes a model again and shows the disk space they use.

## Privacy

What the app does:

- Speech is turned into text, and text into speech, on this computer.
- The only connections it makes are to download a model **when you press
  Download** (from huggingface.co; nothing about your writing is sent).
- **The AI models cannot reach the internet.** Each runs in its own process that
  switches networking off for itself before it loads anything; the operating
  system then refuses any connection. Automated tests check this.
- It has its own window, not a web browser, so no browser extension or browser
  spell-checking service can see the text. The page is not allowed to contact
  anything but the app, and other accounts on the Mac cannot read through it.
- Books are kept in `~/VocalInk`, which iCloud Drive does not sync.

Where the app's word is not enough:

- **Apple dictation and the Mac's voices** are Apple's. VocalInk starts them
  without network access, but macOS may do the actual listening and speaking in
  its own system services, which the app cannot fence in. Apple dictation may
  also have macOS fetch Apple's language data the first time. If that matters,
  dictate with a local model.

After the models are downloaded you can prove it: turn Wi-Fi off and everything
still works. A free firewall such as [LuLu](https://objective-see.org/products/lulu.html)
will show what tries to connect.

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

The tabs: **File** (documents, Word, print, history), **Style** (headings, fonts,
page), **Voice & AI** (language, model, read aloud), **Settings** (dark theme,
spoken commands, AI models, shortcut list). **Dictate** is always at the top.

| To | Do |
|---|---|
| Dictate | **Dictate**. Text appears each time you pause. |
| Hear it | **Sentence**, **Paragraph**, **Chapter**, **From cursor**, **Selection** |
| Fix what you heard | **Stop** (Esc) leaves the cursor at that sentence |
| Make a chapter | Style **Heading 1**; chapters are listed on the left |
| Get names spelled right | Type them in **Names to recognise** (greyed out if the model ignores them) |
| Go back | **History** (a version is kept every 10 minutes of writing) |

### Spoken commands

| Say | Get |
|---|---|
| begin quote … end quote (also “open quote”, “close quote”, “quote … unquote”) | “…” |
| comma, period, question mark, exclamation mark, colon, semicolon, dash, dot dot dot | , . ? ! : ; — … |
| open parenthesis … close parenthesis | (…) |
| new line, new paragraph | a new line or paragraph |
| scratch that (on its own) | takes back what you said last |
| tırnak aç … tırnak kapat, virgül, nokta, soru işareti, yeni satır, yeni paragraf, bunu sil | the same in Turkish |

“He gave me a quote” or “a long probation period” stay as words: a word of your
story is not removed unless it was clearly a command. With the *Qwen 3.5 4B*
model you can usually speak without stopping around commands. If a command shows
up as words, pause briefly before and after it. Without a command model, pause
around every command. Turkish commands are recognised less well than English.

### Keyboard

| Keys (⌘ on the Mac, Ctrl elsewhere) | Does |
|---|---|
| ⌘D, or Control+Space | start or stop dictating |
| ⌘1 ⌘2 ⌘3 ⌘4 ⌘5 | read sentence, paragraph, chapter, from cursor, selection |
| ⌘⇧Space | pause or resume reading |
| Esc or ⌘. | stop reading |
| ⌥↑ ⌥↓ | previous or next sentence while reading |
| ⌘⇧, ⌘⇧. | slower or faster voice |
| ⌘⌥0, ⌘⌥1–3, ⌘⌥T | normal text, heading 1–3, title |
| ⌘⇧L E R J | align left, centre, right, justify |
| ⌘S, ⌘⇧S, ⌘O, ⌘P | save, save as Word, open Word file, print |
| ⌘, ⌘/ | settings, shortcut list |
| ⌘⇧D | change theme |

⌘Space belongs to Spotlight on a Mac, and Control+Space may switch the keyboard
language if you have more than one. ⌘D always works.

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
on screen for new pages; iPhone.

## Development

    ./run.sh       # builds and opens the editor in the browser (Linux or Mac)
    ./test.sh      # every check, see tests/README.md

Documents and models then stay in `./data`; reading aloud on Linux uses
`espeak-ng`, a robotic stand-in. `cmake` must be on the path (see `run.sh`).
`vocalink transcribe MODEL LANG file.wav…` transcribes files, for comparing
models. The AI uses 70 % of the processor's cores, at most 8; set
`VOCALINK_THREADS` to change it. How the command model was chosen:
`experiments/commands/RESULTS.md`.

    src/     the program: documents, Word files, speech, commands, the Mac window
    llm/     the small program that runs the command model
    ui/      the editor page (plain HTML/JS, built into the program)
    mac/     app bundle script and the Swift helper for Apple dictation
    assets/  logo, icon, and the small Silero speech detector (MIT)
