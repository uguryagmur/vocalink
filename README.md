<p align="center"><img src="assets/brand/logo.png" alt="VocalInk" width="240"></p>

Talk to write, then have any sentence, paragraph or chapter read back to you. For authors, lawyers
and everybody else who thinks faster than they type. Free and open source; the writing and listening
happen on your own computer.

**Download: <https://uguryagmur.github.io/vocalink/>** (Mac with Apple Silicon,
Windows 10 and 11, Linux x86_64)

- **Speak and it writes**, in 24 languages, with the AI model that suits your
  language and your computer. Drop a sound file to have it written down.
- **Say what to change**: “Remove the last three sentences”, “Make these a
  numbered list”, “Draw the characters”. One Undo takes it back. Text and an
  instruction can come in one breath; in doubt the words are written and **Do it
  instead** is offered. A rewrite is shown first, old words beside new (can be switched off).
- **AI Editing**: a model on your computer suggests corrections, like tracked
  changes. You accept or reject each one.
- **Commands of your own**: “When I say *my sign-off*, write …”.
- **The keys and tools you know from Word**: lists, links, styles, find and replace.
- **Your files**: Word, old Word, OpenDocument, RTF, Markdown, plain text and
  HTML, in tabs, saved back to the file. Arabic and Hebrew run right to left.
- **Markdown looks finished while you write it**, diagrams included.
- **Private**: the AI runs on your computer. The network switch is off by default.

## Install

The downloads are not signed with a paid certificate, so your computer asks
whether you trust them; a Mac may ask again after an update, also for the
microphone. Only go on with a file from this project's releases.

| System | Download | First start |
|---|---|---|
| **Mac**, macOS 26 or later, Apple Silicon | `VocalInk-macos-arm64.zip`; drag VocalInk to Applications | macOS stops it: press **Done**, then **Open Anyway** in System Settings → Privacy & Security |
| **Windows** 10 or 11, 64-bit | `…-windows-x64-setup.exe` (no administrator needed), or `…-windows-x64.zip` to unpack and run `vocalink.exe` | “Windows protected your PC”: **More info**, then **Run anyway** |
| **Linux** x86_64, glibc 2.35 or later | `.deb` (`sudo apt install ./FILE`), `.rpm` (`sudo dnf install ./FILE`), or `.tar.gz` and `./install.sh` (for you only) | the system may say the package is not from its store |

On a Windows 11 computer with Smart App Control on, Windows may block VocalInk and offer no
**Run anyway**; VocalInk cannot run there then.

Windows and Linux need a processor with AVX2 (from about 2013 or later). On Linux, reading aloud
needs `espeak-ng`; old Word, OpenDocument, RTF and HTML files need LibreOffice; and the app's own
window needs WebKitGTK 4.1 (else it opens in your browser) and, for the microphone, GStreamer's
“good” plugins. If you refused the microphone on a Mac or Windows, allow it in the system's privacy
settings, under Microphone.

At the first start VocalInk asks for your language, looks at your computer and suggests a speech
model and an assistant. Nothing is downloaded before you say so. Settings → Language & models shows
all that suit, and deletes them again.

**A new version:** VocalInk does not look for one by itself. Your version is at the end of every page
of Settings; compare it with the [releases page](https://github.com/uguryagmur/vocalink/releases) and
install the new one over the old. Your writing and your models stay.

### Build it yourself

1. Everywhere: Rust from <https://rustup.rs>, `cmake`, a C++ compiler and libclang.
   Mac: `xcode-select --install` (the script fetches `cmake`). Linux packages:
   the WebKitGTK 4.1 and GTK 3 development files, and Python 3. Windows: Visual
   Studio's C++ tools, Python 3 and Inno Setup 6, and once `git config --global
   core.longpaths true`. If it still complains about long names, set `CARGO_HOME`
   to a short folder such as `C:\c`.
2. `git clone https://github.com/uguryagmur/vocalink.git && cd vocalink`
3. Mac: `./mac/build-app.sh`. Linux: `./run.sh`, or `./linux/package.sh` for the
   packages. Windows: `windows\package.ps1` (PowerShell).

## Privacy

What the app does:

- Speech is turned into text, and text into speech, on this computer.
- **The network switch is off by default.** While it is off, the program makes no
  connection, unless you allow a single one: it asks, and says who would see your
  IP address. That is huggingface.co and its download servers (hf.co) when you
  download a model (nothing about your writing is sent). There is no telemetry and no update check.
- **Cloud AI is optional**, with your own key: for dictation a service that speaks
  OpenAI's protocol, for instructions OpenAI's or Anthropic's. Dictation then sends
  your recordings and your list of names; instructions send what you say, the text
  to change and around the cursor, and the title; names of your other documents and
  of your rules are not sent; a diagram sends the whole
  document, or the part you selected. The key is kept in a file only you can read
  and never shown again. AI Editing never uses a cloud service.
  What you accepted or rejected is kept with the document, on this computer, so that
  you are not asked again; it goes when the document is deleted for good.
- **The AI models cannot reach the internet.** Each runs in its own process that
  switches networking off for itself before it loads anything; the operating
  system then refuses any connection. It is also kept from your documents and
  from writing files (on Linux this needs a kernel with Landlock; a Mac that refuses
  these stricter rules keeps the network cut alone, and the log says so). Automated
  tests check this.
- It has its own window, not a web browser, so no browser extension or browser
  spell-checking service can see the text. The page is not allowed to contact
  anything but the app. In a browser, spell checking is off until you switch it
  on in Settings, because some browsers send what you write to their maker.
- Documents are kept in a folder `VocalInk` in your home folder, which iCloud
  Drive does not sync.
- Voice recordings are deleted a day after their words were written (Settings:
  1, 7 or 30 days, or never). One that could not be written down stays until
  VocalInk has been used on more than 30 days; you find it under **Recordings not
  written down**, to play, try again or delete.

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
- On Windows, clipboard history can keep what you copy, and Recall, where it is on,
  keeps pictures of your screen.
- Turn on disk encryption (FileVault, BitLocker), so a lost laptop does not give
  away what you wrote.

Where VocalInk cannot open its own window (Linux without WebKitGTK, Windows
without WebView2), or with `--browser`, the page opens in your web browser.
VocalInk listens and opens its page at `127.0.0.1` only, not `localhost`, where
another program on the computer could answer in its place. So a new tab where you
type the address does not work: start VocalInk again instead. Other accounts on
the computer cannot open it: the address it is opened with holds a code that
works once, and on Linux only for you. (On Mac and Windows, another account that
is quicker than your browser could use the code; the app's own window has no
such gap.) Your browser's extensions can read the page, so use a profile without
extensions for confidential work.

## Using it

| To | Do |
|---|---|
| Dictate | The round microphone button. Text appears each time you pause. |
| Give an instruction | Just say it. To be sure it is never written: start with “VocalInk, …” or hold ⌥⇧Space (Alt+Shift+Space) while you speak |
| Take it back | **Undo** on the card, or **Write it instead** if it was part of your story |
| Accept a rewrite | **Use it**, **Keep the old** or **Try again**, by click or voice |
| Make your own command | Settings → Voice: “When I say … write …” |
| Draw a diagram | Say “draw the characters”, or choose **Insert a diagram**: character map, story flow, timeline, mind map. From a Word or text document you get a new Markdown document |
| Replace words | Select them and speak. |
| Hear it | The loudspeaker button; ⌘1 to ⌘5 for sentence, paragraph, chapter, from here, selection |
| Write down a recording | Drop the sound file on the window (at most 2 hours and 1 GB). If you stop it, the document marks what is missing |
| Let it correct your text | **Suggest changes** (see [AI Editing](#ai-editing)) |
| Bring back a deleted document | ⌘K, **Recently deleted documents**: put back, or delete for good |
| Make buttons and menus bigger | Settings → Look → Interface size, 100 to 200 % |
| See today's words | Click the word count: today and the last two weeks |
| Get names spelled right | Correct one and VocalInk offers to remember it (not every model uses names) |
| Find any function | ⌘K (Ctrl+K), then type a few letters |
| Go back | Earlier versions (one every 10 minutes of writing and before much is deleted, at once or bit by bit; older ones are thinned out) |

Closing a tab with unsaved changes asks, and so does quitting. On a Mac, logging out or quitting
from the Dock waits two seconds at most, so the last words you typed or dictated can still be
missing.

### Instructions

Some work without an assistant model (“undo”, “delete the last sentence”, “save”,
“read it to me”; English and Turkish). With one you can use your own words, in any
language the model knows: delete, replace, rewrite, translate, shorten, write
something new, bold, headings, lists, change case, align, move, select, find,
read aloud, draw a diagram, open, save, switch documents, count words.

The assistant reaches the other functions and settings too (“switch to the dark
theme”, “show me earlier versions”, “save this as a Word file”), but never the
network settings, services or keys, nor the browser's spelling check. It asks before anything that leaves the app,
such as printing, exporting or quitting. It can also pick the wrong function; the
card says what it did.

A sentence of your story that sounds like an instruction (“Remove the last three
sentences, said the editor”) is written. In our last test the model for 16 GB
(Gemma 4 E4B) acted on none of 65 passages of ordinary dictation, and on 3 of 66 written to
sound like orders to the app. It did 6 of 10 real instructions at once and offered
2 more on a card. The light one for 8 GB does 1 of 10 at once and offers 6: one
click more (`experiments/assistant/RESULTS.md`). A model can also get a diagram
wrong, so read it.

### AI Editing

**Suggest changes** lets a model on your computer read your document, a selection
or the text from the cursor on. Old words are struck through and new ones stand
beside them, each with a reason. Nothing changes until you accept; accept or
reject them one by one or all at once, and Undo takes a decision back. A bar above
the page goes from one to the next, shows all changes, only the new or only your old
text, and says which of the two is read aloud. You can go on writing meanwhile. A long text takes a long time on a computer without a
graphics chip; the start dialog estimates it.

- **Rulesets** say what to change: Proofreading, Article, Fiction, Non-fiction,
  Letters and e-mail, Plain language, Fiction before print, Legal text. Copy, rename, change or write your own in
  Settings → AI Editing.
- **Four ways to work:** Careful (recommended) looks at every change twice; Quick
  once, and shows some changes that are not needed; Thorough takes about twice as
  long, and in our one small test found no more than Careful.
- **Publishing house** is for books and needs Qwen4 35B. It reads the whole text
  first and keeps notes on people and events, then edits, proofreads, and goes over
  what changed until nothing is found. Where the text contradicts itself it asks you
  and changes nothing. It takes about 10 minutes for 1,000 words on a
  laptop without a graphics chip, so a novel takes several nights; you can pause
  it, and it goes on where it was.
- **It misses mistakes**, and it can suggest wrong changes. Read your text
  yourself too. In our tests Qwen4 35B missed more than a third and Gemma 4 E4B
  more than half; in Turkish Gemma found almost none, so take Qwen4 there. What was measured: `experiments/editing/RESULTS.md`.

### Spoken punctuation

| Say | Get |
|---|---|
| begin quote … end quote (also “open quote”, “close quote”, “quote … unquote”) | “…” |
| comma, period, question mark, exclamation mark, colon, semicolon, dash, dot dot dot | , . ? ! : ; — … |
| open parenthesis … close parenthesis | (…) |
| new line, new paragraph | a new line or paragraph |
| scratch that (on its own) | takes back what you said last |
| tırnak aç … tırnak kapat, virgül, nokta, soru işareti, yeni satır, yeni paragraf, bunu sil | the same in Turkish |

“He gave me a quote” stays as words: a word of your story is not removed unless
it was clearly a command. This table exists for English and Turkish; the speech
models put in punctuation by themselves in every language.

### Keyboard

The main ones, with Ctrl instead of ⌘ on Windows and Linux. All of them, and what
**Use Word's keys** changes: [docs/shortcuts.md](docs/shortcuts.md), or ⌘/ in the app.

| Keys | Does |
|---|---|
| ⌘D, or Control+Space | start or stop dictating |
| ⌥⇧Space, held | what you say is an instruction |
| ⌘K | every function, document and heading |
| ⌘1 to ⌘5, ⌘⇧Space, Esc | read aloud; pause; stop |
| ⌘B ⌘I ⌘U, ⌘⇧8, ⌘⇧7, ⌘⇧K | bold, italic, underline; bullets; numbers; link |
| ⌘⌥0 to ⌘⌥3, ⌘⌥T | normal text, headings, title |
| ⌘N ⌘O ⌘S ⌘⇧S ⌘W | new, open, save, save as, close |
| ⌘F, ⌘\, ⌘⇧F | find and replace, sidebar, focus mode |

⌘Space belongs to Spotlight on a Mac, and Control+Space may switch the keyboard
language; ⌘D (Ctrl+D) always works. Nicer voices: System Settings → Accessibility →
Read & Speak (Mac), or Settings → Time & language → Speech (Windows).

## Files

**Save** writes to the file you opened. An untouched copy of the original stays in
`VocalInk/originals`. If another program changed the file meanwhile, VocalInk asks. A document
without a file is a draft; it can also simply stay in VocalInk.

| Saved as | Bold, italic | Strike, sub/superscript, links | Lists | Underline, indent, line spacing |
|---|---|---|---|---|
| Word (.docx) | yes | yes | yes | yes |
| OpenDocument, .doc, RTF, HTML (Linux, with LibreOffice) | yes | yes | yes | yes |
| Markdown | yes | yes (sub and superscript as tags) | yes | no |
| Plain text | no | a link's address in brackets | as `- ` and `1. ` | no |

On a Mac the four older formats go through Apple's converter, which may keep
less. On Windows they cannot be opened yet: save them as .docx first. Saving says
when something is left out.

### Word

The screen shows paragraphs, headings, lists, links, fonts, sizes, indents and line spacing. The
rest of your file (margins, page numbers, headers, footnotes, tables, pictures, comments) is not
shown but is kept in the saved file. Paragraphs you did not touch are saved exactly as they were.
Where you did change something, the words you left alone keep their formatting, and footnote marks,
pictures, fields and comments stay in the file. If you delete all the text around a footnote or
picture, the mark stays and saving tells you.

This was checked with test documents and thousands of random edits, not with
Microsoft Word itself. Open the first few saved files in Word and look.

## Which model

VocalInk suggests the best pair for your language, memory and processor:

| Memory | Speech | Assistant |
|---|---|---|
| 8 GB | a small one where the language has one (0.5 to 2.4 GB download) | Gemma 4 E2B |
| 16 GB and more | the best for the language (0.5 to 2.4 GB) | Gemma 4 E4B (4 GB); larger ones as further choices |
| 32 GB and more without a graphics chip, 48 GB and more on a Mac | the same | Qwen4 35B (27 GB), the best in our tests |

On 8 GB Windows and Linux computers, Arabic and Hindi get dictation but no
assistant: the two do not fit together.

Settings shows for every assistant how many of our test instructions it
understood, how fast it is on your computer (expected, until you press **Measure**),
what memory it needs and how much text it reads at once: usually about 5,000
words, fewer where memory is short. The experienced can choose more; it needs
memory and time. How the models were compared:
`experiments/speech/RESULTS.md`, `experiments/assistant/RESULTS.md`.

## Where things are

| | Mac | Windows | Linux |
|---|---|---|---|
| Your writing and recordings | `~/VocalInk` | `VocalInk` in your user folder | `~/VocalInk` |
| AI models | `~/Library/Application Support/VocalInk/models` | `%LOCALAPPDATA%\VocalInk\models` | `~/.local/share/vocalink/models` |
| What went wrong | `~/Library/Logs/VocalInk.log` | `%LOCALAPPDATA%\VocalInk\VocalInk.log` | the terminal, if started from one |

In the folder: `docs` (the documents), `versions`, `trash` (Delete only moves a
document there, until you delete it for good), `originals` and `audio`. Back up the whole folder. If you use
cloud AI, it also holds your key, readable, in `secrets.json`.

## Remove it

**`VocalInk` in your home (user) folder is your writing**: keep or copy it first. Quit, then:

- **Mac:** move VocalInk to the Trash; delete `~/Library/Application Support/VocalInk`,
  `~/Library/Logs/VocalInk.log` and, for your writing, `~/VocalInk`. What stays:
  files you saved or exported elsewhere, the microphone permission in System
  Settings, and perhaps small folders macOS keeps for the window under
  `~/Library` (we have not checked which).
- **Windows:** uninstall it in Settings → Apps (zip: delete its folder); delete
  `%LOCALAPPDATA%\VocalInk` and `VocalInk` in your user folder. A small empty folder of the AI
  helpers stays, `%LOCALAPPDATA%\Packages\VocalInk.helpers`; you may delete it.
- **Linux:** `sudo apt remove vocalink`, `sudo dnf remove vocalink` or
  `~/.local/share/vocalink/uninstall.sh`; delete `~/.local/share/vocalink` and `~/VocalInk`.

## Limits

No phone or tablet version, and no Mac with an Intel processor. On Windows and Linux the AI uses
the processor, not the graphics chip; on Linux the reading voice sounds robotic. For files, see
[Files](#files).

## Development

    ./run.sh       # builds and starts it (Mac: its own window; Linux: the browser)
    ./test.sh      # every check, see tests/README.md

`AGENTS.md` has the rules and how to add a format, an action, a language or a
model; `docs/architecture.md` how the parts talk to each other;
`docs/releasing.md` how a release is made. The AI uses one thread per fast core
(70 % of the cores where all are alike), at most 8; `VOCALINK_THREADS` changes it.

## Licence

GPL-3.0-or-later: use it, change it, share it; what is built on it stays open.
`assets/` contains the Silero speech detector (MIT), `ui/vendor/` ProseMirror and
Mermaid (MIT).
The downloads list everything built in, with its licence, in `THIRD-PARTY.txt`. The
AI models have their own licences, shown before you download them.
