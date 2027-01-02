# What is new in VocalInk

Each release takes its notes from its section here.

## 0.4.1

A small repair. Your texts and settings stay as they are: install this version over
the old one.

**Fixed**

- The button for the settings was drawn as a sun, so it looked like the one for
  light and dark, and opened all the settings instead. The sun is now a button of
  its own that changes the theme: like the computer, light, dark, sepia. The
  settings have a gear.

## 0.4.0

You can stop to think while you dictate, review suggestions in the text itself, and
have a whole book edited. Your texts and settings stay as they are: install this
version over the old one. The website is now <https://vocalink.uguryagmur.com>.

If you use VocalInk in a web browser, save your text and close its tab before you
update.

**New**

- A pause no longer ends the sentence. When you go on speaking after thinking,
  the full stop and the capital go if the sentence went on. An assistant model on
  your computer decides; without one, only the plain cases are joined. You can
  switch this off in Settings, “Voice”.
- What you say replaces the text you had selected. One Undo brings it back.
- Page zoom in the status bar: minus, a slider, plus. Ctrl with the mouse wheel
  works too.
- Suggestions look like tracked changes: a bar above the page goes from one to the
  next, and a small window at each says why. Show all changes, only the new or only
  your old text, and choose which of them is read aloud.
- “Publishing house”, a way to edit whole books, with Qwen4 35B only: it reads the
  text first and keeps notes, edits, proofreads, goes over what changed, and asks
  you where the text contradicts itself. It is slow (about 10 minutes for 1,000
  words without a graphics chip) and misses mistakes: in our small test, half.
- Two rulesets: “Fiction, last edit before print” and “Legal text”.
- Find has “Whole words”; the outline shows the words of each chapter; the status bar
  counts the words you selected; a text opens where you stopped writing.

**Changed**

- What you rejected is not suggested again the next time.
- The AI programs start afresh after long use, so that they do not get worse or
  larger over a long day. No question to a model carries over an earlier one.

## 0.3.0

VocalInk now suggests corrections you accept or reject, its assistant reaches the
whole app, and much was done so that no word is lost. Your texts and settings from
0.2.0 stay as they are: install this version over the old one.

If you use VocalInk in a web browser, save your text and close its tab before you
update.

**New**

- AI Editing: a model on your computer suggests changes, like tracked changes.
  You accept or reject each one. It misses mistakes; read your text yourself too.
  Six rulesets, and your own.
- The assistant reaches the functions and settings of the app, but never the
  network, online services, keys or the browser's spelling check.
- Settings shows for every model how good it is, how fast it is on your computer
  and what it needs. You can measure the speed and choose how much it reads.
- “Recently deleted”, to put documents back or delete them for good, and
  “Recordings not written down”, to play them or try again.
- Interface size from 100 to 200 %. The version is shown in Settings.
- A rewrite or diagram can be cancelled.

**Changed**

- In a web browser, a new tab with a typed address no longer works: start
  VocalInk again. Spell checking is off there until you switch it on.
- Older versions of a document are thinned out: all of the last day stay, then
  one an hour, one a day, one a week, and always those from which much text was
  removed.
- The assistant's model is let go after 15 minutes without use and loaded again
  when needed.
- A recording that was not written down is kept until VocalInk has been used on
  more than 30 days.
- Some computers are offered bigger models, for example Qwen4 35B with 32 GB and
  no graphics chip.

**Fixed**

- Saving a Word file after large changes could drop tables; words typed inside
  another person's tracked change could get that person's name.
- Word tables: text stays in its cell far more often when you edit, add or delete
  lines in and around tables. Where VocalInk is not sure, it nearly always asks you
  to check.
- Words typed while a document was closing could be lost.
- A recording could be called kept when it was not stored.
- Find no longer stalls in a long book.
- If VocalInk was started again, a browser tab left open saves its text as soon as
  VocalInk is opened again in that browser. If its message stays, copy your text
  into the new window. A tab still open from 0.2.0 cannot do this: copy its text
  before you close it.
- Undo on a card takes back only what that instruction did.
- A document damaged on the disk while it is open is saved as a copy.
- A full disk no longer leaves half an export.
- Exporting says when something is left out, as saving does.
- Deleting much text bit by bit makes an earlier version too.
- Word: a changed box in a table keeps your words; a cross-reference whose words
  you deleted is mentioned.
- A muted microphone and faults inside the page are said.
- A key typed in Settings stays until you save or close.
- The bar at selected text works by keyboard on Mac and Linux too.
- The AI models and LibreOffice are shut in more tightly. The page no longer
  signs in with a cookie, which other programs on the computer could see.

## 0.2.0

The first public release. VocalInk is a free writing app: talk to write, and hear
what you wrote. The AI runs on your computer.

**What it does**

- Writes what you say, in 24 languages, with a model chosen for your computer.
- Follows instructions such as “delete the last sentence”, “make these a
  numbered list” or “draw the characters”. Everything can be undone; in doubt
  your words are written and “Do it instead” is offered.
- Shows a rewrite before it counts, and learns commands of your own.
- Reads your text aloud.
- Opens and saves Word, Markdown, text and more, with lists, links and the keys
  you know from Word.
- Draws character maps, story flows, timelines and mind maps.
- Turns sound files into text, and counts the words you write each day.

**What you need**

- Mac: Apple Silicon, macOS 26 or later.
- Windows: 10 or 11, 64-bit.
- Linux: x86_64 with glibc 2.35 or later (Ubuntu 22.04, Debian 12, Fedora 36).
- Windows and Linux: a processor from about 2013 or later (AVX2).
- 8 GB of memory for light models; 16 GB for the best ones of your language.
- The downloads are not signed, so your computer asks once whether to trust them.

**Known limits**

- A model can mishear you or misunderstand. Read, or listen, before you send.
- Windows cannot open .doc, OpenDocument, RTF or web page files yet.
- On Windows and Linux the AI uses the processor only.
- No phone or tablet version.
