<p align="center"><img src="assets/brand/logo.png" alt="VocalInk" width="240"></p>

Talk to write, then have any sentence, paragraph or chapter read back to you. For
authors, lawyers and everybody else who thinks faster than they type. Free and
open source; the writing and listening happen on your own computer.

**Download: <https://uguryagmur.github.io/vocalink/>** (macOS on Apple Silicon, Linux x86_64)

- **Speak and it writes**, in 24 languages, with the AI model that suits your
  language and your computer.
- **Say what to change**: “Remove the last three sentences”, “Make this a
  heading”, “Rewrite this paragraph more politely”. It is done, not written down,
  and one Undo takes it back.
- **Your files**: Word, old Word, OpenDocument, RTF, Markdown, plain text and
  HTML, in tabs, saved back to the file.
- **Markdown looks finished while you write it**; only the line with the cursor
  shows its marks.
- **Private**: the AI runs on your computer. The network switch is off by default.

## Install

**Mac** (macOS 26 or later, Apple Silicon): unpack the zip and drag VocalInk to
Applications. The app is not signed with a paid Apple certificate, so macOS stops
it the first time: open it once, then press **Open Anyway** in System Settings →
Privacy & Security.

**Linux**: unpack and run `./install.sh`; it installs for you only, into
`~/.local`. Reading aloud needs `espeak-ng`, old Word and OpenDocument files need
LibreOffice.

At the first start VocalInk asks for your language, looks at your computer and
suggests a speech model and an assistant. Nothing is downloaded before you say
so. Settings → Language and AI models shows all that suit, and deletes them again.

### Build it yourself

1. Mac: `xcode-select --install`. Everywhere: Rust from <https://rustup.rs> and `cmake`
   (`mac/build-app.sh` brings its own).
2. `git clone https://github.com/uguryagmur/vocalink.git && cd vocalink`
3. Mac: `./mac/build-app.sh`, then drag `dist/VocalInk.app` to Applications.
   Linux: `./run.sh`

## Privacy

What the app does:

- Speech is turned into text, and text into speech, on this computer.
- **The network switch is off by default.** While it is off, the program makes no
  connection, unless you allow a single one: it asks, and says who would see your
  IP address. That is huggingface.co when you download a model (nothing about your
  writing is sent). There is no telemetry and no update check.
- **Cloud AI is optional**, with your own key: any service that speaks OpenAI's or
  Anthropic's protocol, for dictation, for instructions, or both. What you say, and
  for instructions the text around the cursor, then goes to that service. The key
  is kept in a file only you can read and never shown again.
- **The AI models cannot reach the internet.** Each runs in its own process that
  switches networking off for itself before it loads anything; the operating
  system then refuses any connection. Automated tests check this.
- It has its own window, not a web browser, so no browser extension or browser
  spell-checking service can see the text. The page is not allowed to contact
  anything but the app, and other accounts on the Mac cannot read through it.
- Documents are kept in `~/VocalInk`, which iCloud Drive does not sync.

Where the app's word is not enough:

- **Apple dictation and the Mac's voices** are Apple's. VocalInk starts them
  without network access, but macOS may do the actual listening and speaking in
  its own system services, which the app cannot fence in. Apple's language data
  is fetched only after VocalInk has asked you. If that matters, dictate with a
  local model.

After the models are downloaded you can prove it: turn Wi-Fi off and everything
still works. A free firewall such as [LuLu](https://objective-see.org/products/lulu.html)
will show what tries to connect.

What no app can promise, so look after these yourself:

- Backups and copies: Time Machine, or a Word file you email or put in iCloud.
- Other software on the Mac with access to the screen, the keyboard or your files.
- Apple features you invoke on selected text (Look Up, Translate, Writing Tools)
  and Handoff's shared clipboard are Apple's, not the app's.
- Turn on FileVault, so a lost MacBook does not give away what you wrote. The voice
  recordings are kept too (see below).

On Linux, or with `--browser`, the page opens in your web browser. Other accounts
on the computer cannot open it: the address holds a code that works once, and on
Linux only for you. (With `--browser` on a Mac, another account that is quicker than
your browser could use the code; the normal app window has no such gap.) Your
browser's extensions can read the page, so use a profile without extensions for
confidential work.

## Using it

| To | Do |
|---|---|
| Dictate | The round microphone button. Text appears each time you pause. |
| Give an instruction | Just say it. To be sure it is never written: start with “VocalInk, …” or hold ⌥⇧Space (Alt+Shift+Space) while you speak |
| Take it back | **Undo** on the card, or **Write it instead** if it was part of your story |
| Hear it | The loudspeaker button; ⌘1 to ⌘5 for sentence, paragraph, chapter, from here, selection |
| Find any function | ⌘K (Ctrl+K), then type a few letters |
| See your chapters and documents | The sidebar, ⌘\ |
| Get names spelled right | Settings → Document → names (not every model uses them) |
| Go back | Earlier versions (one is kept every 10 minutes of writing) |

Closing a tab with unsaved changes asks. Quitting (⌘Q, or the red button) asks
and saves too; logging out or quitting from the Dock does not wait, so the last
second of typing can be missing. Recordings are always kept.

### Instructions

Some work without an assistant model (“undo”, “delete the last sentence”, “save”,
“read it to me”; English and Turkish). With one you can use your own words, in any
language the model knows: delete, replace, rewrite, translate, shorten, write
something new, bold, headings, align, move, select, go to, find, read aloud, open,
save, switch documents, count words, change the language.

A sentence of your story that sounds like an instruction (“Remove the last three
sentences, said the editor”) is written. In our test no recommended model carried
out one of 47 such sentences; the lighter the model, the more real instructions it
misses (`experiments/assistant/RESULTS.md`).

### Spoken punctuation

| Say | Get |
|---|---|
| begin quote … end quote (also “open quote”, “close quote”, “quote … unquote”) | “…” |
| comma, period, question mark, exclamation mark, colon, semicolon, dash, dot dot dot | , . ? ! : ; — … |
| open parenthesis … close parenthesis | (…) |
| new line, new paragraph | a new line or paragraph |
| scratch that (on its own) | takes back what you said last |
| tırnak aç … tırnak kapat, virgül, nokta, soru işareti, yeni satır, yeni paragraf, bunu sil | the same in Turkish |

“He gave me a quote” or “a long probation period” stay as words: a word of your
story is not removed unless it was clearly a command. With an assistant model you
can usually speak without stopping around commands; without one, pause around each.
This table exists for English and Turkish. The speech models put in punctuation by
themselves in every language.

### Keyboard

⌘/ (Ctrl+/) shows them all. The ones worth learning (Ctrl instead of ⌘ on Linux):

| Keys | Does |
|---|---|
| ⌘D, or Control+Space | start or stop dictating |
| ⌥⇧Space, held | what you say is an instruction |
| ⌘K | every function, document and heading |
| ⌘1 to ⌘5, ⌘⇧Space, Esc | read aloud; pause; stop |
| ⌥↑ ⌥↓, ⌘⇧, ⌘⇧. | previous or next sentence; slower or faster |
| ⌘⌥0 to ⌘⌥3, ⌘⌥T | normal text, headings, title |
| ⌘N ⌘O ⌘S ⌘⇧S ⌘W | new, open, save, save as, close |
| ⌘F, ⌘\, ⌘⇧F | find and replace, sidebar, focus mode |

⌘Space belongs to Spotlight on a Mac, and Control+Space may switch the keyboard
language if you have more than one. ⌘D always works.

Nicer Mac voices: System Settings → Accessibility → Read & Speak → System
voice → manage voices, then download an *Enhanced* or *Premium* one.

## Files

**Save** writes to the file you opened. An untouched copy of the original stays in
`~/VocalInk/originals`. If another program changed the file meanwhile, VocalInk
asks. A document without a file is a draft; it can also simply stay in VocalInk.

| Format | Kept when saving |
|---|---|
| Word (.docx) | everything, also what is not shown (see below) |
| Markdown, plain text | every character |
| Old Word (.doc), OpenDocument, RTF, HTML | text, headings, bold, italic; some layout, footnotes or pictures may be lost, and saving says so |

### Word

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

VocalInk suggests the best pair for your language and memory. In short:

| Memory | Speech | Assistant |
|---|---|---|
| 8 GB | a light one (0.3 to 1 GB) | Qwen 3.5 2B |
| 16 GB | the best for the language (1 to 3 GB) | Qwen 3.5 4B |
| 24 to 128 GB | the best for the language | Qwen 3.5 9B; larger ones as further choices |

Error rates per language are in the app. How the models were compared:
`experiments/speech/RESULTS.md`, `experiments/assistant/RESULTS.md`.

## Where things are

- `~/VocalInk/docs`: the documents; `versions`, `trash` and `originals` (the files
  as you first opened them) beside it. Delete only moves a document to `trash`.
- `~/VocalInk/audio`: every dictated recording (about 115 MB per hour of
  speech; safe to delete)
- Mac: `~/Library/Application Support/VocalInk/models` holds the models,
  `~/Library/Logs/VocalInk.log` says what went wrong. Linux: the models
  are in `~/.local/share/vocalink/models`.

Back up `~/VocalInk`.

## Not in this version

Editing tables, pictures, footnotes, headers or page numbers in Word files; iPhone;
Windows.

## Development

    ./run.sh       # builds and opens the editor in the browser (Linux or Mac)
    ./test.sh      # every check, see tests/README.md

`AGENTS.md` has the rules and how to add a format, an action, a language or a
model; `docs/architecture.md` how the parts talk to each other;
`docs/releasing.md` how a release is made. The AI uses 70 % of the processor's
cores, at most 8; `VOCALINK_THREADS` changes it.

## Licence

GPL-3.0-or-later: use it, change it, share it; what is built on it stays open.
`assets/` contains the Silero speech detector (MIT), `ui/vendor/` ProseMirror (MIT).
The downloads list everything built in, with its licence, in `THIRD-PARTY.txt`. The
AI models have their own licences, shown before you download them.
