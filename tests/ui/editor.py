#!/usr/bin/env python3
"""Browser tests of the new editor (ui/js/editor), on a bare page. Needs Python
Playwright (with Chromium) and a built target/release/vocalink:
  python tests/ui/editor.py [name...] [part/parts]

It starts its own server with temporary folders and answers the test page
itself; nothing but the program's own files is loaded."""

import json, random, shutil, sys, tempfile, traceback
from pathlib import Path

from playwright.sync_api import sync_playwright

sys.path.insert(0, str(Path(__file__).resolve().parent))
import session  # noqa: E402

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from run import BINARY, SCREENS, address, can_run, check, copied, equal, failed, grant, launch, reset_prefs, start_server  # noqa: E402

# What the shell would give: the colours and a place that scrolls.
PAGE = """<!doctype html><meta charset="utf-8"><title>Editor test</title>
<link rel="icon" href="data:,">
<link rel="stylesheet" href="/css/page.css">
<style>
  :root { --page: #fff; --text: #1c1c1e; --muted: #6b6b70; --line: #d0d0d4; --edge: #c4c4c9; --accent: #2563c9; --highlight: #ffe58a; --back: #e8e8ea; }
  :root[data-theme=dark] { color-scheme: dark; --page: #242428; --text: #e6e6e9; --muted: #a4a4ac; --line: #38383d; --edge: #52525a; --accent: #7fb0ff; --highlight: #7a6100; --back: #141416; }
  body { margin: 0; background: var(--back); }
  main { height: 100vh; overflow: auto; padding: 24px 0; box-sizing: border-box; }
</style>
<main><div id="mount"></div></main>
<script type="module">
  import { Editor } from "/js/editor/editor.js";
  window.log = { changes: [], selects: 0, focus: 0 };
  window.editor = new Editor(document.querySelector("#mount"), {
    onChange: (id) => log.changes.push(id), onSelect: () => log.selects++, onFocus: () => log.focus++,
  });
</script>"""

SETTINGS = {"font": "Times New Roman", "size": 12, "page": "a4", "landscape": False, "lang": "en", "names": ""}


class Page:
    def __init__(self, browser, url):
        self.context = browser.new_context(viewport={"width": 1100, "height": 900})
        session.sign_in(self.context, url)
        grant(self.context, "clipboard-read", "clipboard-write")
        self.context.route("**/editor-test.html", lambda r: r.fulfill(body=PAGE, content_type="text/html"))
        self.errors, self.requests = [], []
        self.pg = self.context.new_page()
        self.pg.on("pageerror", lambda e: self.errors.append(str(e)))
        self.pg.on("console", lambda m: m.type == "error" and self.errors.append(m.text))
        self.pg.goto(url)
        self.pg.goto(url.split("/?")[0] + "/editor-test.html")
        self.pg.wait_for_function("window.editor")
        self.pg.on("request", lambda r: self.requests.append(r.url))
        self.count = 0

    def __getattr__(self, name):
        return getattr(self.pg, name)

    def js(self, expr, arg=None):
        return self.pg.evaluate(expr, arg)

    def open(self, content=(), mode="rich", focus=True, **settings):
        """A new document, shown, with the cursor at its end. content: blocks, or
        for Markdown and text the whole source."""
        self.count += 1
        id = f"d{self.count}"
        if isinstance(content, str):
            content = [{"style": "p", "runs": [{"text": line}] if line else []} for line in content.split("\n")]
        doc = {"id": id, "mode": mode, "settings": {**SETTINGS, **settings}, "blocks": list(content)}
        self.js("(doc) => { editor.open(doc); editor.show(doc.id) }", doc)
        if focus:
            self.js("editor.focus()")
        self.pg.wait_for_timeout(30)
        return id

    def texts(self):
        return self.js("editor.blocks().map(b => b.runs.map(r => r.text).join(''))")

    def source(self):
        return "\n".join(self.texts())

    def blocks(self):
        return self.js("editor.blocks()")

    def cursor(self, block, offset, to=None):
        """Puts the cursor at a place given as paragraph and character."""
        self.js("""([block, offset, to]) => {
            const at = (b, o) => editor.blocks().slice(0, b).reduce((n, x) => n + x.runs.reduce((m, r) => m + r.text.length, 0) + 2, 1) + o;
            editor.select({ from: at(block, offset), to: to ? at(...to) : at(block, offset) });
        }""", [block, offset, to])
        self.pg.wait_for_timeout(30)

    def key(self, combo):
        self.pg.keyboard.press(combo)
        self.pg.wait_for_timeout(30)

    def type(self, text):
        self.pg.keyboard.type(text)
        self.pg.wait_for_timeout(30)

    def say(self, *passages):
        out = [self.js("(t) => editor.insertDictated(t)", text) for text in passages]
        return out[-1]

    def undo_dictated(self):
        return self.js("editor.undoDictated()")

    def error(self, expr, arg=None):
        return self.js("async ([expr, arg]) => { try { await eval(expr)(arg); return '' } catch (e) { return e.message } }", [expr, arg])

    def shown(self):
        """The lines as they are seen: without what is hidden."""
        return self.js("""[...document.querySelectorAll('.vi-page > p')].map(p => getComputedStyle(p).display === 'none' ? null : p.innerText.replace(/^\\n|\\n$/g, ''))""")

    def shot(self, name):
        SCREENS.mkdir(exist_ok=True)
        self.pg.screenshot(path=SCREENS / f"editor-{name}.png")

    def close(self):
        check("no script errors", not self.errors, self.errors)
        outside = [u for u in self.requests if "127.0.0.1" not in u and not u.startswith("data:")]
        equal("nothing is loaded from outside", outside, [])
        self.context.close()


def block(*runs, style="p", align=None):
    runs = [{"text": r} if isinstance(r, str) else r for r in runs]
    return {"style": style, "runs": runs, **({"align": align} if align else {})}


# ------------------------------------------------------------------ rich text

def random_blocks(rng):
    """Random documents in their tidy form: no empty runs, no two alike in a row."""
    alphabet = ["a", "b", " ", "  ", ".", "ü", "İ", "“", "”", "\u00a0", "\n", "\f", "\t", "<b>", "&amp;", "**", "# ", "👩🏽‍🚀", "שלום"]
    formats = [{}, {"b": True}, {"i": True}, {"u": True}, {"b": True, "i": True, "u": True}, {"size": 18}, {"size": 10.5},
               {"font": "Georgia"}, {"font": "Times New Roman", "size": 12}, {"b": True, "font": "Courier New", "size": 36}]
    blocks = []
    for _ in range(rng.randint(1, 8)):
        runs, previous = [], None
        for _ in range(rng.randint(0, 5)):
            form = rng.choice([f for f in formats if f != previous])
            previous = form
            runs.append({"text": "".join(rng.choice(alphabet) for _ in range(rng.randint(1, 9))), **form})
        blocks.append(block(*runs, style=rng.choice(["title", "h1", "h2", "h3", "p", "p"]),
                            align=rng.choice([None, None, "center", "right", "justify"])))
    return blocks


def test_round_trip(open_page):
    p = open_page()
    rng = random.Random(7)
    wrong = []
    for n in range(300):
        blocks = random_blocks(rng)
        p.open(blocks, focus=False)
        got = p.blocks()
        if got != blocks:
            wrong.append((blocks, got))
        p.js("(id) => editor.close(id)", f"d{p.count}")
    check("300 random documents survive unchanged", not wrong, wrong[:1])
    p.open()
    equal("an empty document", p.blocks(), [block()])
    for mode in ("markdown", "text"):
        source = "# a\n\n  **b**  \n| c |\n\t\u00a0d \n"
        p.open(source, mode, focus=False)
        equal(f"{mode} lines are not changed by showing them", p.source(), source)
    p.close()


def test_fields(open_page):
    # The server takes the same table through a Word file (src/formats/docx.rs).
    table = json.loads((HERE.parent / "samples" / "fields.json").read_text(encoding="utf-8"))
    p = open_page()
    for block in table["kept"]:
        p.open([block])
        equal("kept by the page", p.js("editor.blocks()")[0], block)
    for url in table["refused_links"]:
        p.open([{"style": "p", "runs": [{"text": "a", "link": url}]}])
        equal("refused: " + url[:40], p.js("editor.blocks()")[0]["runs"], [{"text": "a"}])
    p.open(table["numbered"])
    equal("numbered as in files", [n for n in numbers(p) if n], table["labels"])
    p.context.close()


def test_typing_and_keys(open_page):
    p = open_page()
    p.open([block("Chapter", style="h1")])
    p.key("Enter")
    p.type("Normal. ")
    p.key("Control+b")
    p.type("Bold")
    p.key("Control+b")
    p.key("Control+i")
    p.type("it")
    p.key("Control+i")
    p.key("Control+u")
    p.type("un")
    equal("Enter after a heading is normal text; keys format", p.blocks()[1], block("Normal. ", {"text": "Bold", "b": True}, {"text": "it", "i": True}, {"text": "un", "u": True}))
    p.open([block("The Title", style="title", align="center")])
    p.key("Enter")
    p.type("x")
    equal("and after a title", p.blocks()[1], block("x", align="center"))
    p.open([block("Heading", style="h2")])
    p.cursor(0, 4)
    p.key("Enter")
    equal("Enter inside a heading splits it", [b["style"] for b in p.blocks()], ["h2", "h2"])
    p.open([block("one")])
    p.key("Shift+Enter")
    p.type("two")
    equal("Shift+Enter breaks the line", p.texts(), ["one\ntwo"])
    p.key("Control+z")
    check("undo", p.texts() != ["one\ntwo"], p.texts())
    p.key("Control+Shift+z")
    equal("redo", p.texts(), ["one\ntwo"])
    equal("spell check is on", p.get_attribute(".vi-page", "spellcheck"), "true")
    check("changes and focus are reported", p.js("log.changes.includes('d3') && log.focus > 0 && log.selects > 0"))
    p.close()


def test_toolbar(open_page):
    p = open_page()
    p.open([block("Hello world")])
    p.cursor(0, 6, (0, 11))
    p.js("editor.toggleMark('bold'); editor.setFont('Georgia'); editor.setSize(18); editor.setAlign('center'); editor.setStyle('h2')")
    equal("toolbar methods", p.blocks(), [block("Hello ", {"text": "world", "b": True, "size": 18, "font": "Georgia"}, style="h2", align="center")])
    equal("active()", p.js("(({style, align, font, size, b, i}) => [style, align, font, size, b, i])(editor.active())"), ["h2", "center", "Georgia", 18, True, False])
    p.js("editor.setFont('Times New Roman'); editor.setSize(0); editor.setAlign('left')")
    equal("the document's own font is no formatting", p.blocks()[0], block("Hello ", {"text": "world", "b": True}, style="h2"))
    p.js("editor.undo(); editor.undo(); editor.undo()")
    equal("each was one step", p.blocks()[0]["align"], "center")
    p.cursor(0, 11)
    p.js("editor.setSize(24)")
    p.type("!")
    equal("a size for what is typed next", p.blocks()[0]["runs"][-1]["size"], 24)

    p.open("say it loud", "markdown")
    p.cursor(0, 4, (0, 6))
    p.js("editor.toggleMark('b')")
    equal("Markdown bold writes marks", p.source(), "say **it** loud")
    equal("and active() sees them", p.js("[editor.active().b, editor.active().i]"), [True, False])
    p.js("editor.toggleMark('b')")
    equal("and takes them away", p.source(), "say it loud")
    p.js("editor.toggleMark('i'); editor.setStyle('h2')")
    equal("italic and a heading", p.source(), "## say *it* loud")
    p.js("editor.setStyle('p'); editor.toggleMark('u'); editor.setFont('Arial'); editor.setSize(20); editor.setAlign('center')")
    equal("Markdown has no underline, fonts or alignment", p.source(), "say *it* loud")
    equal("and says so", p.js("Object.entries(editor.active().can).filter(([, v]) => v).map(([k]) => k)"), ["b", "i", "s", "style", "list", "link", "indent"])
    p.cursor(0, 13)
    p.js("editor.toggleMark('b')")
    p.type("X")
    equal("bold at an empty selection", p.source(), "say *it* loud**X**")
    p.close()


def test_layout(open_page):
    p = open_page()
    p.open([block("x")], page="a5", landscape=True, font="Georgia", size=14, lang="tr")
    style = p.js("(({width, minHeight, padding, fontFamily, fontSize}) => [width, minHeight, padding, fontFamily, fontSize])(document.querySelector('.vi-page').style)")
    equal("page, margin and font", style, ["8.27in", "5.83in", "0.75in", "Georgia, serif", "14pt"])
    equal("print size", p.js("[...document.querySelectorAll('style')].at(-1).textContent"), "@page { size: 8.27in 5.83in; margin: 0.75in; }")
    equal("language of the page", p.get_attribute(".vi-page", "lang"), "tr")
    p.js("editor.setSettings({page: 'letter', landscape: false})")
    equal("settings change", p.js("document.querySelector('.vi-page').style.width"), "8.5in")
    p.close()


def test_clipboard(open_page):
    p = open_page()
    content = [block("The ", {"text": "Title", "i": True}, style="title"), block("A\nB\fC", {"text": " D\n", "b": True, "font": "Arial", "size": 12}, align="right"),
               block({"text": "same font", "font": "Times New Roman"}), block(), block("end", style="h3")]
    p.open(content)
    p.key("Control+a")
    p.key("Control+c")
    p.open()
    p.key("Control+v")
    equal("own copy and paste keeps everything", p.blocks(), content)

    paste = """(html) => { const data = new DataTransfer(); data.setData('text/html', html); data.setData('text/plain', 'plain\\n\\nlines');
        document.querySelector('.vi-page').dispatchEvent(new ClipboardEvent('paste', {clipboardData: data, bubbles: true, cancelable: true})) }"""
    word = """<html><head><style>p {color: red}</style></head><body><!--StartFragment-->
        <p class=MsoTitle>Book</p><h4 style="text-align:center">Part
        one</h4>
        <p class=MsoNormal style="font-family:'Times New Roman';font-size:12.0pt"><span style="font-family:'Times New Roman'">Plain&nbsp;text
        wraps</span> <strong>bold</strong> <span style="font-style:italic;text-decoration:underline;font-size:24px;font-family:Verdana, sans-serif">big</span></p>
        <br style="mso-special-character:line-break;page-break-before:always">
        <b style="font-weight:normal"><p>docs</p></b><img src="https://example.com/x.png"><script>window.bad = 1</script><ul><li>item</li></ul></body></html>"""
    p.open()
    p.js(paste, word)
    got = p.blocks()
    equal("Word: styles", [(b["style"], b.get("align")) for b in got[:3]], [("title", None), ("h3", "center"), ("p", None)])
    equal("Word: text and marks", got[2]["runs"], [{"text": "Plain text wraps "}, {"text": "bold", "b": True}, {"text": " "},
                                                  {"text": "big", "i": True, "u": True, "size": 18, "font": "Verdana"}])
    text = "|".join(p.texts())
    check("Word: page break, list and no junk", "\f" in text and "docs" in text and "item" in text and "color" not in text and "bad" not in text, text)
    check("Word: nothing is bold by mistake", not any(r.get("b") for b in got[3:] for r in b["runs"]), got)

    for mode in ("markdown", "text"):
        p.open("", mode)
        p.js(paste, "<h1>Not this</h1>")
        equal(f"{mode} takes the characters, empty lines too", p.source(), "plain\n\nlines")
    p.open("**a**\n\nb", "markdown")
    p.key("Control+a")
    p.key("Control+c")
    equal("copying Markdown gives the source", copied(p), "**a**\n\nb")
    p.close()


# ------------------------------------------------------------------ Word's formatting

def paragraph(text, **more):
    return {"style": "p", "runs": [{"text": text}] if text else [], **more}


def item(text, kind="bullet", level=0):
    return paragraph(text, list={"kind": kind, "level": level})


def numbers(p):
    return p.js("[...document.querySelectorAll('.vi-page > *')].map(e => e.dataset.num || '')")


FORMATTED = [
    block({"text": "gone", "s": True}, " H", {"text": "2", "v": "sub"}, "O x", {"text": "2", "v": "sup"}, " ",
          {"text": "a ", "link": "https://example.com/a"}, {"text": "link", "b": True, "link": "https://example.com/a"}),
    item("one", "number"), item("deeper", "number", 1), item("dot", "bullet", 1), item("two", "number"), item("dot"),
    item("again", "number"), paragraph("in", indent=2, line=1.5), {**item("head", "number"), "style": "h2"}, paragraph("x\fy", line=2),
]


def test_word_formats(open_page):
    p = open_page()
    p.open(FORMATTED)
    equal("the new fields go in and out unchanged", p.blocks(), FORMATTED)
    equal("numbers are counted, not written", numbers(p), ["", "1.", "a.", "", "2.", "", "1.", "", "1.", ""])
    check("and shown by CSS", p.js("getComputedStyle(document.querySelector('[data-num]'), '::before').content.length") > 2)
    equal("the page has no <a> to open", p.js("document.querySelectorAll('.vi-page a').length"), 0)
    p.open([{**paragraph("x"), "list": {"kind": "roman", "level": 0}, "indent": 99, "line": 40,
             "runs": [{"text": "x", "v": "up", "link": "javascript:alert(1)"}]}])
    equal("unknown values are dropped", p.blocks(), [paragraph("x")])

    p.open([item("first", "number")])
    p.key("Enter")
    p.type("second")
    equal("Enter makes the next item", [p.texts(), numbers(p)], [["first", "second"], ["1.", "2."]])
    p.key("Tab")
    equal("Tab goes a level in", [p.blocks()[1]["list"]["level"], numbers(p)], [1, ["1.", "a."]])
    p.key("Shift+Tab")
    p.key("Enter")
    p.key("Enter")
    p.type("after")
    equal("Enter in an empty item ends the list", p.blocks()[-1], paragraph("after"))
    p.cursor(1, 0)
    p.key("Backspace")
    equal("Backspace at the start takes it out", [p.blocks()[1], numbers(p)[:2]], [paragraph("second"), ["1.", ""]])
    p.cursor(0, 2)
    p.key("Escape")
    p.key("Tab")
    equal("Esc then Tab leaves a list", [p.blocks()[0]["list"]["level"], p.js("document.activeElement.classList.contains('vi-page')")], [0, False])
    p.open([paragraph("plain")])
    p.key("Tab")
    equal("Tab elsewhere leaves the page", [p.blocks(), p.js("document.activeElement.classList.contains('vi-page')")], [[paragraph("plain")], False])

    for typed, kind in (("- ", "bullet"), ("* ", "bullet"), ("1. ", "number")):
        p.open()
        p.type(typed + "milk")
        equal(f"{typed!r} makes a list", p.blocks(), [item("milk", kind)])
        p.key("Control+z")
        p.key("Control+z")
        equal(f"{typed!r}: Undo gives the characters back", p.texts(), [typed])
    p.open([block("Title", style="h1")])
    p.cursor(0, 0)
    p.type("- ")
    equal("not in a heading", p.texts(), ["- Title"])

    p.open([paragraph("Water is H2O and more")])
    p.cursor(0, 3)
    p.js("editor.toggleMark('s')")
    equal("the word at the cursor", p.blocks()[0]["runs"][0], {"text": "Water", "s": True})
    p.js("editor.toggleMark('s'); editor.toggleMark('sub')")
    p.js("editor.toggleMark('sup')")
    equal("never both below and above", p.blocks()[0]["runs"][0], {"text": "Water", "v": "sup"})
    p.js("editor.clearFormat()")
    equal("clear formatting", p.blocks(), [paragraph("Water is H2O and more")])
    p.cursor(0, 0, (0, 5))
    p.js("editor.toggleMark('b')")
    p.cursor(0, 0, (0, 8))
    p.js("editor.toggleMark('b')")
    equal("a partly bold passage becomes bold", p.blocks()[0]["runs"][0], {"text": "Water is", "b": True})
    p.js("editor.growFont(1)")
    equal("the next size", p.blocks()[0]["runs"][0]["size"], 14)
    p.js("editor.growFont(1, true)")
    equal("one point", p.blocks()[0]["runs"][0]["size"], 15)
    p.js("editor.copyFormat()")
    p.cursor(0, 13, (0, 16))
    p.js("editor.pasteFormat()")
    equal("copied formatting", p.blocks()[0]["runs"][-2], {"text": "and", "b": True, "size": 15})
    p.open([block({"text": "HEAD", "b": True}, style="h1", align="center"), paragraph("tail")])
    p.cursor(0, 0, (0, 4))
    p.js("editor.copyFormat()")
    p.cursor(1, 0, (1, 4))
    p.js("editor.pasteFormat()")
    equal("a whole paragraph takes its looks too", p.blocks()[1], block({"text": "tail", "b": True}, style="h1", align="center"))

    p.open([paragraph("one"), paragraph("two")])
    p.cursor(0, 0, (1, 3))
    p.js("editor.toggleList('bullet')")
    equal("a list of two", p.blocks(), [item("one"), item("two")])
    p.js("editor.indent(1); editor.toggleList('number')")
    equal("numbered keeps the level", p.blocks(), [item("one", "number", 1), item("two", "number", 1)])
    p.js("editor.toggleList('number'); editor.indent(1); editor.indent(1); editor.indent(-1); editor.setLine(1.5)")
    equal("indent and spacing", p.blocks()[0], paragraph("one", indent=1, line=1.5))
    p.js("editor.setLine(0)")
    check("normal spacing is no field", "line" not in p.blocks()[0])

    p.open([paragraph("see here now")])
    p.cursor(0, 4, (0, 8))
    p.js("editor.setLink('https://example.com/x')")
    p.cursor(0, 6)
    equal("a link", [p.js("editor.link()"), p.blocks()[0]["runs"][1]], ["https://example.com/x", {"text": "here", "link": "https://example.com/x"}])
    equal("an unsafe address is refused", p.js("editor.setLink('javascript:alert(1)')"), False)
    p.js("editor.setLink(null)")
    equal("removed at the cursor", p.blocks(), [paragraph("see here now")])
    p.cursor(0, 12)
    p.js("editor.setLink('mailto:a@b.de')")
    p.type("!")
    equal("an inserted link; typing after it is none", p.blocks()[0]["runs"][1:], [{"text": "a@b.de", "link": "mailto:a@b.de"}, {"text": "!"}])

    p.open([paragraph("ab")])
    p.cursor(0, 1)
    p.js("editor.insertBreak('page')")
    equal("a page break is shown as one", [p.texts(), p.locator(".pagebreak").count()], [["a\fb"], 1])
    p.open([paragraph("ıi İstanbul")], lang="tr")
    p.cursor(0, 0, (0, 11))
    p.js("editor.changeCase('upper')")
    equal("Turkish capitals", p.texts(), ["Iİ İSTANBUL"])
    p.js("editor.changeCase()")
    equal("the next case is small", p.texts(), ["ıi istanbul"])
    p.js("editor.changeCase()")
    equal("then title", p.texts(), ["Ii İstanbul"])
    p.open([block("go ", {"text": "home", "b": True})])
    p.js("editor.changeCase('upper')")
    equal("the word at the cursor, marks kept", p.blocks()[0]["runs"], [{"text": "go "}, {"text": "HOME", "b": True}])
    p.close()


def test_word_paste(open_page):
    p = open_page()
    paste = """(html) => { const data = new DataTransfer(); data.setData('text/html', html); data.setData('text/plain', 'x');
        document.querySelector('.vi-page').dispatchEvent(new ClipboardEvent('paste', {clipboardData: data, bubbles: true, cancelable: true})) }"""
    bullet = "<![if !supportLists]><span style='mso-list:Ignore'>{}<span style='font:7.0pt Times'>&nbsp;&nbsp;</span></span><![endif]>"
    word = ("<html><body>"
            f"<p class=MsoListParagraph style='text-indent:-.25in;mso-list:l0 level1 lfo1'>{bullet.format('·')}dot</p>"
            f"<p class=MsoListParagraph style='mso-list:l1 level2 lfo2'>{bullet.format('a)')}letter</p>"
            "<p class=MsoNormal style='margin-left:1.0in;line-height:200%'><s>old</s> <sub>low</sub><sup>high</sup> <a href='https://example.com/'>site</a> <a href='file:///x'>file</a></p>"
            "</body></html>")
    p.open()
    p.js(paste, word)
    equal("Word's lists", p.blocks()[:2], [item("dot"), item("letter", "number", 1)])
    last = p.blocks()[2]
    equal("Word: indent and spacing", [last.get("indent"), last.get("line")], [2, 2])
    equal("Word: marks and links", last["runs"], [{"text": "old", "s": True}, {"text": " "}, {"text": "low", "v": "sub"}, {"text": "high", "v": "sup"},
                                                  {"text": " "}, {"text": "site", "link": "https://example.com/"}, {"text": " file"}])
    p.open()
    p.js(paste, "<ul><li>a<ol><li>b</li></ol></li><li><p>c</p></li></ul><p style='line-height:1.38'><span style='text-decoration: underline line-through'>d</span></p>")
    equal("a web page's lists", p.blocks(), [item("a"), item("b", "number", 1), item("c"), block({"text": "d", "u": True, "s": True})])
    p.open(FORMATTED)
    p.key("Control+a")
    p.key("Control+c")
    p.open()
    p.key("Control+v")
    equal("own copy keeps all of it", p.blocks(), FORMATTED)
    p.close()


def test_word_markdown(open_page):
    p = open_page()

    def does(mode, source, expr, want, line=0, at=2, to=None):
        p.open(source, mode)
        p.cursor(line, at, to)
        p.js(f"editor.{expr}")
        equal(f"{mode} {source!r} {expr}", p.source(), want)

    for name, wrap in (("b", "**"), ("i", "*"), ("s", "~~")):
        does("markdown", "one two", f"toggleMark('{name}')", f"{wrap}one{wrap} two")
        does("markdown", f"{wrap}one{wrap} two", f"toggleMark('{name}')", "one two", at=len(wrap) + 1)
        does("markdown", "ab ", f"toggleMark('{name}'); editor.toggleMark('{name}')", "ab ", at=3)
    does("markdown", "a **b** c", "toggleMark('b')", "**a b c**", at=0, to=(0, 9))
    for name in ("u", "sub", "sup"):
        does("markdown", "one", f"toggleMark('{name}')", "one")
        does("text", "one", f"toggleMark('{name}')", "one")
    does("text", "one", "toggleMark('b')", "one")
    does("markdown", "a\n\nb", "toggleList('bullet')", "- a\n\n- b", at=0, to=(2, 1))
    does("markdown", "- a\n- b", "toggleList('number')", "1. a\n2. b", at=0, to=(1, 3))
    does("markdown", "1. a\n2. b", "toggleList('number')", "a\nb", at=0, to=(1, 4))
    does("markdown", "1. a\nb", "toggleList('number')", "1. a\n2. b", line=1, at=0)
    does("markdown", "- a", "indent(1)", "  - a")
    does("markdown", "  - a", "indent(-1)", "- a", at=4)
    does("markdown", "a", "indent(1)", "a")
    does("text", "a", "toggleList('bullet')", "- a", at=1)
    does("text", "a", "toggleList('number')", "a")
    does("markdown", "see here", "setLink('https://x.de/a_(b)')", "see [here](https://x.de/a_%28b%29)", at=4, to=(0, 8))
    does("markdown", "see [here](https://x.de) now", "setLink('https://y.de')", "see [here](https://y.de) now", at=7)
    does("markdown", "see [here](https://x.de) now", "setLink(null)", "see here now", at=7)
    does("markdown", "a ", "setLink('https://x.de')", "a [https://x.de](https://x.de)", at=2)
    does("text", "see", "setLink('https://x.de')", "see")
    for mode in ("markdown", "text"):
        does(mode, "one two", "changeCase('upper')", "ONE two")
    does("markdown", "**see** [the site](https://x.de/Ab)", "changeCase('upper')", "**SEE** [THE SITE](https://x.de/Ab)", at=0, to=(0, 35))
    does("markdown", "a", "setStyle('h2')", "## a")
    p.open("[here](https://x.de)", "markdown")
    p.cursor(0, 3)
    equal("the link at the cursor", [p.js("editor.link()"), p.js("editor.active().link")], ["https://x.de", "https://x.de"])
    p.open("- a", "markdown")
    p.key("Tab")
    equal("Tab in a list line", p.source(), "  - a")
    p.close()


# ------------------------------------------------------------------ Markdown

MARKDOWN = """# The *Garden*

Some **bold**, _italic_, ~~old~~ and `a*b` code, a [link](https://example.com/very/long) and snake_case_word.
***Both*** and \\*not\\* and *a `*` star*.
> A quote with **weight**
- first
  - nested
1. one
- [ ] open
- [x] done

---

```python
x = "**not bold**"
# not a heading
```

| Name | Age |
|------|----:|
| **Ada** | 36 |

![a red door](door.png)
last line"""


def test_markdown(open_page):
    p = open_page()
    p.open(MARKDOWN, "markdown", focus=False)
    lines = p.shown()
    equal("rendered without focus", lines[:5], ["The Garden", "", "Some bold, italic, old and a*b code, a link and snake_case_word.",
                                               "Both and *not* and a * star.", "A quote with weight"])
    equal("lists", [t.replace("\u00a0", " ").strip() for t in lines[5:10]], ["first", "nested", "1. one", "open", "done"])
    equal("fence lines are hidden, code is left alone", lines[13:17], ["", 'x = "**not bold**"', "# not a heading", ""])
    equal("the separator of a table is not shown", lines[19], None)
    equal("an image is its description", lines[22], "a red door")
    cls = lambda name: p.js("(c) => [...document.querySelectorAll('.vi-page ' + c + ':not(.md-hide)')].map(e => e.textContent)", name)
    equal("bold", cls("span.md-bold"), ["bold", "Both", "weight", "Ada"])
    equal("italic", cls("span.md-italic"), ["Garden", "italic", "Both", "a ", "*", " star"])
    equal("code", cls("span.md-code"), ["a*b", "*"])
    equal("strike and link", [cls("span.md-strike"), cls("span.md-link")], [["old"], ["link"]])
    equal("table cells", cls(".md-cell"), ["Name", "Age", "Ada", "36"])
    boxes = p.js("[...document.querySelectorAll('.md-cell')].map(c => { const r = c.getBoundingClientRect(); return [Math.round(r.x), Math.round(r.y)] })")
    check("the table is laid out as a table", boxes[0][0] == boxes[2][0] and boxes[1][0] == boxes[3][0] and boxes[0][1] == boxes[1][1], boxes)
    equal("no link or picture element", p.js("document.querySelectorAll('.vi-page a, .vi-page img:not(.ProseMirror-separator)').length"), 0)
    equal("showing changes nothing", p.source(), MARKDOWN)
    p.shot("markdown")

    p.js("editor.focus()")
    p.cursor(2, 3)
    equal("the line with the cursor shows its source", p.shown()[2], MARKDOWN.split("\n")[2])
    equal("the others stay rendered", p.shown()[0], "The Garden")
    p.shot("markdown-cursor")
    p.cursor(0, 0, (2, 3))
    equal("so does every selected line", p.shown()[0], "# The *Garden*")
    p.cursor(13, 0)
    equal("a fence line shows too", p.shown()[13], "```python")
    p.cursor(20, 4)
    equal("a table row shows its source", p.shown()[20], "| **Ada** | 36 |")
    p.shot("markdown-table-row")
    p.js("document.activeElement.blur()")
    p.wait_for_timeout(50)
    equal("all rendered again without focus", p.shown()[20].split(), ["Ada", "36"])

    # Arrow keys reach the lines that cannot be clicked into.
    p.js("editor.focus()")
    at_line = "(() => { const s = window.getSelection(); return [...document.querySelectorAll('.vi-page > p')].indexOf((s.anchorNode.nodeType === 3 ? s.anchorNode.parentElement : s.anchorNode).closest('.vi-page > p')) })()"
    p.cursor(17, 0)
    seen = []
    for _ in range(5):
        p.key("ArrowDown")
        seen.append(p.js(at_line))
    equal("down through a table", seen, [18, 19, 20, 21, 22])
    for _ in range(5):
        p.key("ArrowUp")
    equal("and up again", p.js(at_line), 17)
    p.cursor(9, 3)
    p.key("End")
    for _ in range(3):
        p.key("ArrowDown")
    equal("through a rule and a fence", p.js(at_line), 12)
    p.close()


def point_of(p, line, word, offset):
    """The screen position in front of a character of a rendered line."""
    return p.js("""([line, word, offset]) => {
        const walker = document.createTreeWalker(document.querySelectorAll('.vi-page > p')[line], NodeFilter.SHOW_TEXT);
        while (walker.nextNode()) {
            const node = walker.currentNode, at = node.data.indexOf(word);
            if (at < 0 || !node.parentElement.getClientRects().length) continue;
            const range = document.createRange();
            range.setStart(node, at + offset); range.setEnd(node, at + offset + 1);
            const r = range.getBoundingClientRect();
            return [r.left + 1, r.top + r.height / 2];
        }
    }""", [line, word, offset])


def test_markdown_clicks(open_page):
    p = open_page()
    source = "# Head\n\nThe **very bold** and [a link](https://example.com/aaaaaaaaaaaaaaaaaaaa) here.\n\n| a | b |\n|---|---|\n| cell | **more** |\n\n- [ ] task\n\nend"
    for focused in (False, True):
        p.open(source, "markdown", focus=focused)
        for line, word, offset, want in ((2, "very bold", 3, "y bold"), (2, "a link", 2, "link]"), (2, " here", 2, "ere."),
                                         (6, "more", 2, "re**"), (6, "cell", 1, "ell |")):
            x, y = point_of(p, line, word, offset)
            p.mouse.click(x, y)
            p.wait_for_timeout(60)
            after = p.js("editor.textAround(200).after").split("\n")[0]
            check(f"click on {word[offset:]!r} ({'focused' if focused else 'not focused'})", after.startswith(want), after)
            p.cursor(10, 0)
            if not focused:
                p.js("document.activeElement.blur()")
    p.open(source, "markdown", focus=False)
    p.click(".md-box")
    equal("a click ticks a task", p.texts()[8], "- [x] task")
    check("the box shows it", p.is_checked(".md-box"))
    p.click(".md-box")
    equal("and again unticks it", p.texts()[8], "- [ ] task")
    before = p.url
    x, y = point_of(p, 2, "a link", 1)
    p.mouse.click(x, y)
    p.wait_for_timeout(100)
    equal("a link is not opened", [p.url, len(p.context.pages)], [before, 1])
    p.close()


def test_markdown_steady(open_page):
    p = open_page()
    long = "[a](https://example.com/" + "x" * 300 + ")"
    p.open("\n".join(["text"] * 30 + [long] + ["more text"] * 40), "markdown")
    p.cursor(29, 1)
    p.js("document.querySelector('main').scrollTop = 500")
    top = lambda i: p.js("(i) => document.querySelectorAll('.vi-page > p')[i].getBoundingClientRect().top", i)
    y = top(30)
    p.key("ArrowDown")
    check("opening a long line does not move it", abs(top(30) - y) < 2, [y, top(30)])
    y = top(31)
    p.cursor(31, 1)
    check("leaving a long line keeps the next in place", abs(top(31) - y) < 2, [y, top(31)])
    p.close()


def test_text_mode(open_page):
    p = open_page()
    p.open("# not a heading\n  **stars**\n\n- x", "text")
    equal("plain lines", p.shown(), ["# not a heading", "  **stars**", "", "- x"])
    equal("nothing is rendered", p.js("document.querySelectorAll('.md, .md-hide').length"), 0)
    p.key("Enter")
    p.key("Shift+Enter")
    p.type("y")
    p.key("Control+b")
    p.type("z")
    equal("lines and no formatting", p.blocks()[-2:], [block(), block("yz")])
    equal("only lists", p.js("Object.entries(editor.active().can).filter(([, v]) => v).map(([k]) => k)"), ["list", "indent"])
    p.js("document.querySelector('#mount').className = 'vi-mono'")
    check("monospace by a class", "mono" in p.js("getComputedStyle(document.querySelector('.vi-page')).fontFamily"))
    p.close()


# ------------------------------------------------------------------ dictation
# The expectations of the old page's tests (tests/ui/run.py).

def test_brackets_and_silent_passages(open_page):
    p = open_page()
    p.open()
    p.say("He left.", "(as I had told him)", "[sic]", "parantez")
    equal("bracketed passages are written", p.texts(), ["He left. (as I had told him) [sic] parantez"])
    p.undo_dictated()
    p.say("", "")
    why = p.undo_dictated()
    equal("scratch that after a silent passage removes nothing", p.texts(), ["He left. (as I had told him) [sic]"])
    check("and says so", "nothing was removed" in why, why)
    p.undo_dictated()
    equal("said again it removes the words before", p.texts(), ["He left. (as I had told him)"])
    p.close()


def test_spoken_passages(open_page):
    p = open_page()
    p.open()
    p.say("He said,", "“")
    check("a quotation is open", p.js("editor.quoteOpen()"))
    p.say("it was a nightmare", ",", "and more", "”", ".")
    equal("punctuation and quotes attach", p.texts(), ["He said, “it was a nightmare, and more”."])
    check("and closed", not p.js("editor.quoteOpen()"))
    p.say("Next (", "aside", ")")
    equal("no space after an opening bracket", p.texts()[0][-13:], " Next (aside)")

    p.open()
    p.say("First line\nsecond line\u2029New paragraph.\u2029“Open", "word”")
    equal("line and paragraph breaks", p.texts(), ["First line\nsecond line", "New paragraph.", "“Open word”"])
    p.say("\u2029", "After.")
    equal("a passage that is only a break", p.texts()[3:], ["After."])
    p.say("\n", "Below.")
    equal("no space after a line break", p.texts()[-1], "After.\nBelow.")

    p.open()
    p.type("Typed ")
    p.say(", then")
    equal("punctuation removes the space before it", p.texts(), ["Typed, then"])
    p.undo_dictated()
    equal("undo restores that space too", p.texts(), ["Typed "])

    p.open()
    p.type("Keep this.")
    p.say("One two.", "Three\u2029four\nfive.")
    p.undo_dictated()
    equal("scratch that removes exactly the last passage", p.texts(), ["Keep this. One two."])
    p.undo_dictated()
    equal("and again the one before", p.texts(), ["Keep this."])
    why = p.undo_dictated()
    check("nothing left to take back is said", "no dictated words" in why, why)
    equal("text untouched", p.texts(), ["Keep this."])

    p.open()
    p.say("Dictated.")
    p.type(" typed since")
    why = p.undo_dictated()
    equal("no undo after an edit", p.texts(), ["Dictated. typed since"])
    check("and why", "changed" in why, why)

    p.open()
    p.type("typed first ")
    p.say("then dictated")
    p.undo_dictated()
    equal("undo leaves typing alone", p.texts(), ["typed first "])
    p.say("again")
    p.key("Control+z")
    equal("one Undo takes one passage", p.texts(), ["typed first "])
    p.key("Control+Shift+z")
    p.say("Three\u2029four.")
    p.key("Control+z")
    equal("also one of several paragraphs", p.texts(), ["typed first again"])

    p.open([block("ab", style="h1")])
    p.say("\u2029text")
    equal("a paragraph after a heading is normal", [b["style"] for b in p.blocks()], ["h1", "p"])
    p.open([block("one two")])
    p.cursor(0, 0, (0, 3))
    p.say("new")
    equal("a selection is not replaced", p.texts(), ["one new two"])
    p.js("editor.forgetDictated()")
    check("forgotten passages stay", "no dictated" in p.undo_dictated())
    p.close()


def test_scratch_that_keeps_the_place(open_page):
    p = open_page()
    p.open([block("First."), block("Middle."), block("Last.")])
    p.cursor(1, 7)
    p.say("Wrong words.")
    p.undo_dictated()
    equal("the passage is removed", p.texts(), ["First.", "Middle.", "Last."])
    p.say("Right words.")
    equal("the next words go where the removed ones were", p.texts(), ["First.", "Middle. Right words.", "Last."])
    p.say("One.", "Two.")
    p.undo_dictated()
    p.undo_dictated()
    p.say("Three.")
    equal("also twice in a row", p.texts(), ["First.", "Middle. Right words. Three.", "Last."])
    p.close()


def test_final_line_break(open_page):
    p = open_page()
    for name, make in (("dictated", lambda: p.say("One.\n")), ("typed", lambda: (p.type("One."), p.key("Shift+Enter")))):
        p.open()
        make()
        equal(f"{name} line break is kept once", p.texts(), ["One.\n"])
        p.open(p.blocks())
        equal(f"{name}: still once after opening again", p.texts(), ["One.\n"])
        check(f"{name}: the empty line shows", p.js("document.querySelector('.vi-page p').lastChild.nodeName") == "BR")
        p.say("Two.")
        equal(f"{name}: words go on the new line, without clicking", p.texts(), ["One.\nTwo."])
    p.open()
    p.say("A.\n", "B.")
    p.key("Shift+Enter")
    p.key("Shift+Enter")
    equal("two final breaks stay two", p.texts(), ["A.\nB.\n\n"])
    p.close()


def test_quote_across_paragraphs(open_page):
    p = open_page()
    p.open()
    p.say("“First paragraph.", "\u2029", "more")
    check("a quotation stays open in the next paragraph", p.js("editor.quoteOpen()"))
    p.say("”", "\u2029", "after")
    check("until it is closed", not p.js("editor.quoteOpen()"))
    p.close()


def test_dash(open_page):
    p = open_page()
    p.open()
    p.say("word —", "next", "and", "—", "then")
    equal("a dash attaches on both sides", p.texts(), ["word —next and—then"])
    p.open()
    p.type("typed ")
    p.say("—last")
    equal("also over a typed space", p.texts(), ["typed—last"])
    p.close()


def test_punctuation_replaces(open_page):
    p = open_page()
    for said, want in (
            (["home.", "."], "home."), (["home.", ","], "home,"), (["home.", "?"], "home?"),
            (["home...", "!"], "home!"), (["home.", ", and then"], "home, and then"),
            (["“Go home.”", ","], "“Go home,”"), (["“Go home.”", "."], "“Go home.”"),
            (["“Really?”", "."], "“Really?”"), (["“Really?”", ","], "“Really?”"),
            (["“a nightmare”", "."], "“a nightmare”."), (["at 5 p.m.", ","], "at 5 p.m.,"), (["at 5 p.m.", "."], "at 5 p.m.")):
        p.open()
        p.say(*said)
        equal(f"{said[0]!r} then {said[1]!r}", p.texts(), [want])
    p.open()
    p.say("home.", ",")
    p.undo_dictated()
    equal("scratch that gives the old mark back", p.texts(), ["home."])
    p.open()
    p.type("typed.")
    p.say(",")
    equal("a typed mark is left alone", p.texts(), ["typed.,"])
    p.close()


def test_dictated_markdown(open_page):
    p = open_page()
    p.open("", "markdown")
    p.say("One.\u2029Two.")
    equal("a new paragraph is an empty line between", p.source(), "One.\n\nTwo.")
    p.say("\u2029", "Three\nfour")
    equal("a paragraph on its own, then a line", p.source(), "One.\n\nTwo.\n\nThree\nfour")
    p.undo_dictated()
    equal("one passage back", p.source(), "One.\n\nTwo.\n\n")
    p.say("# 1. - kept")
    equal("spoken marks are not changed", p.texts()[-1], "# 1. - kept")
    p.open("**Bold.**", "markdown")
    p.say("more")
    equal("after marks", p.source(), "**Bold.** more")
    p.close()


# ------------------------------------------------------------------ targets

def test_sentences(open_page):
    p = open_page()
    for lang, text, want in (
            ("en", "Mr. Smith paid 3.5 dollars. Then he left.", ["Mr. Smith paid 3.5 dollars.", "Then he left."]),
            ("en", "“Go now.” She went... Nobody knew why… The end", ["“Go now.”", "She went...", "Nobody knew why…", "The end"]),
            ("en", "Ask J. K. Rowling, e.g. today. So did I. Then we left.", ["Ask J. K. Rowling, e.g. today.", "So did I.", "Then we left."]),
            ("de", "Das ist z.B. Äpfel. Dr. Weber kam „heute.“ Gut.", ["Das ist z.B. Äpfel.", "Dr. Weber kam „heute.“", "Gut."]),
            ("tr", "Dr. Ali geldi. Saat 3.5 oldu!", ["Dr. Ali geldi.", "Saat 3.5 oldu!"]),
            ("en", "One line\nruns on. Two.", ["One line\nruns on.", "Two."])):
        p.open([block(text)], lang=lang)
        got = p.js("editor.resolve({unit: 'sentence', which: 'all'}).map(r => (editor.select(r), editor.textAround(500).selection))")
        equal(f"{lang}: {text[:20]}", got, want)
    p.close()


STORY = [block("One", style="h1"), block("Alpha is here. Beta came. Gamma went."), block("Delta stayed."),
         block("Two", style="h1"), block("Epsilon ran. Zeta hid.")]


def found(p, target):
    """The words of what a target means."""
    return p.js("(target) => editor.resolve(target).map(r => (editor.select(r), editor.textAround(999).selection))", target)


def test_targets(open_page):
    p = open_page()
    p.open(STORY)

    def at(block=1, offset=20):
        p.cursor(block, offset)

    for target, want in (
            ({"unit": "sentence"}, ["Beta came."]),
            ({"unit": "sentence", "which": "last", "count": 2}, ["Alpha is here.", "Beta came."]),
            ({"unit": "sentence", "which": "next"}, ["Gamma went."]),
            ({"unit": "sentence", "which": "first"}, ["One"]),
            ({"unit": "sentence", "which": "final", "count": 2}, ["Epsilon ran.", "Zeta hid."]),
            ({"unit": "sentence", "which": 3}, ["Beta came."]),
            ({"unit": "word"}, ["came"]),
            ({"unit": "paragraph"}, ["Alpha is here. Beta came. Gamma went."]),
            ({"unit": "paragraph", "which": "next"}, ["Delta stayed."]),
            ({"unit": "section"}, ["One\nAlpha is here. Beta came. Gamma went.\nDelta stayed."]),
            ({"unit": "section", "which": "final"}, ["Two\nEpsilon ran. Zeta hid."]),
            ({"unit": "sentence", "containing": "ZETA"}, ["Zeta hid."]),
            ({"unit": "paragraph", "containing": "a", "which": "first"}, ["Alpha is here. Beta came. Gamma went."])):
        at()
        equal(str(target), found(p, target), want)
    at()
    for target, part in (({"unit": "selection"}, "Nothing is selected"), ({"unit": "dictated"}, "no dictated"),
                         ({"unit": "sentence", "containing": "omega"}, "omega"), ({"unit": "sentence", "which": 99}, "no such sentence")):
        why = p.error("(t) => editor.resolve(t)", target)
        check(f"message for {target}", part in why, why)

    def does(expr, want, said, block=1, offset=20):
        p.open(STORY)
        p.cursor(block, offset)
        equal(f"{expr}: answer", p.js(f"editor.{expr}"), said)
        equal(f"{expr}: text", p.texts(), want)
        p.js("editor.undo()")
        equal(f"{expr}: one Undo", p.blocks(), STORY)

    does("deleteTarget({unit: 'sentence'})", ["One", "Alpha is here. Gamma went.", "Delta stayed.", "Two", "Epsilon ran. Zeta hid."], "1 sentence")
    does("deleteTarget({unit: 'sentence', containing: 'gamma'})", ["One", "Alpha is here. Beta came.", "Delta stayed.", "Two", "Epsilon ran. Zeta hid."], "1 sentence")
    does("deleteTarget({unit: 'sentence', which: 'final', count: 3})", ["One", "Alpha is here. Beta came. Gamma went.", "Delta stayed."], "3 sentences")
    does("deleteTarget({unit: 'paragraph', which: 'next'})", ["One", "Alpha is here. Beta came. Gamma went.", "Two", "Epsilon ran. Zeta hid."], "1 paragraph")
    does("deleteTarget({unit: 'section'})", ["Two", "Epsilon ran. Zeta hid."], "1 section")
    does("deleteTarget({unit: 'word'})", ["One", "Alpha is here. Beta. Gamma went.", "Delta stayed.", "Two", "Epsilon ran. Zeta hid."], "1 word")
    does("deleteTarget({unit: 'document'})", [""], "1 document")
    does("replaceText({find: 'beta', with: 'bella'})", ["One", "Alpha is here. Bella came. Gamma went.", "Delta stayed.", "Two", "Epsilon ran. Zeta hid."], "1 place")
    does("replaceText({find: 'a ', with: '_ ', all: true})", ["One", "Alph_ is here. Bet_ came. Gamm_ went.", "Delt_ stayed.", "Two", "Epsilon ran. Zet_ hid."], "5 places")
    does("setTarget({unit: 'sentence', which: 'final'}, 'Eta sat.')", ["One", "Alpha is here. Beta came. Gamma went.", "Delta stayed.", "Two", "Epsilon ran. Eta sat."], "1 sentence")
    does("moveTarget({unit: 'paragraph'}, 'down')", ["One", "Delta stayed.", "Alpha is here. Beta came. Gamma went.", "Two", "Epsilon ran. Zeta hid."], "1 paragraph")
    does("moveTarget({unit: 'section'}, 'down')", ["Two", "Epsilon ran. Zeta hid.", "One", "Alpha is here. Beta came. Gamma went.", "Delta stayed."], "1 section")
    does("moveTarget({unit: 'sentence'}, 'up')", ["One", "Beta came. Alpha is here. Gamma went.", "Delta stayed.", "Two", "Epsilon ran. Zeta hid."], "1 sentence")
    does("moveTarget({unit: 'sentence'}, {after: {unit: 'sentence', containing: 'gamma'}})", ["One", "Alpha is here. Gamma went. Beta came.", "Delta stayed.", "Two", "Epsilon ran. Zeta hid."], "1 sentence")

    p.open(STORY)
    p.cursor(1, 20)
    equal("formatTarget", [p.js("editor.formatTarget({unit: 'sentence'}, 'bold')"), p.blocks()[1]["runs"][1]], ["1 sentence", {"text": "Beta came.", "b": True}])
    p.js("editor.formatTarget({unit: 'sentence'}, 'b', false)")
    equal("and off", p.blocks()[1], STORY[1])
    equal("styleTarget", [p.js("editor.styleTarget({unit: 'paragraph'}, 'h2')"), p.blocks()[1]["style"]], ["1 paragraph", "h2"])
    equal("selectTarget", [p.js("editor.selectTarget({unit: 'sentence', which: 'final'})"), p.js("editor.textAround(99).selection")], ["1 sentence", "Zeta hid."])
    equal("textAround", p.js("editor.textAround(6)"), {"before": " ran. ", "after": "", "selection": "Zeta h"})

    p.open([block()])
    p.say("First words.", "More words here.")
    equal("dictated", found(p, {"unit": "dictated"}), [" More words here."])
    p.cursor(0, 0)
    p.type("So. ")
    equal("dictated follows the text", p.js("editor.deleteTarget({unit: 'dictated', count: 2})"), "2 dictated passages")
    equal("and goes", [t.strip() for t in p.texts()], ["So."])

    p.open([block("before")])
    p.js("editor.edit(tr => { tr.insertText('X', 1); tr.insertText('Y', 1) })")
    p.type("z")
    p.js("editor.undo(); editor.undo()")
    equal("edit() is one step of its own", p.texts(), ["before"])
    p.close()


def test_targets_markdown(open_page):
    p = open_page()
    source = "# One\n\nA **bold one.** Then a\nsecond line. End.\n\nLast paragraph.\n\n## Two\n\n- item"

    def does(expr, want, line=3, offset=2):
        p.open(source, "markdown")
        p.cursor(line, offset)
        p.js(f"editor.{expr}")
        equal(expr, p.source(), want)
        p.js("editor.undo()")
        equal(f"{expr}: one Undo", p.source(), source)

    does("deleteTarget({unit: 'sentence', containing: 'bold'})", source.replace("A **bold one.** ", ""), 0, 0)
    does("deleteTarget({unit: 'sentence', which: 'current'})", source.replace("Then a\nsecond line. ", ""))
    does("deleteTarget({unit: 'paragraph'})", "# One\n\nLast paragraph.\n\n## Two\n\n- item")
    does("deleteTarget({unit: 'section', containing: 'two'})", "# One\n\nA **bold one.** Then a\nsecond line. End.\n\nLast paragraph.")
    does("replaceText({find: 'bold one', with: 'big one'})", source.replace("bold one", "big one"))
    does("formatTarget({unit: 'sentence', containing: 'last'}, 'i')", source.replace("Last paragraph.", "*Last paragraph.*"))
    does("styleTarget({unit: 'paragraph', containing: 'last'}, 'h2')", source.replace("Last paragraph.", "## Last paragraph."))
    does("styleTarget({unit: 'paragraph', containing: 'two'}, 'p')", source.replace("## Two", "Two"))
    does("setTarget({unit: 'paragraph', containing: 'last'}, 'New.\\n\\nMore.')", source.replace("Last paragraph.", "New.\n\nMore."))
    does("moveTarget({unit: 'paragraph', containing: 'last'}, 'up')", "# One\n\nLast paragraph.\n\nA **bold one.** Then a\nsecond line. End.\n\n## Two\n\n- item")
    p.open(source, "markdown")
    equal("outline", [(h["level"], h["text"]) for h in p.js("editor.outline()")], [(1, "One"), (2, "Two")])
    equal("words are counted without marks", p.js("editor.stats()"), {"words": 13, "characters": 61, "paragraphs": 5})
    equal("finding sees the shown text", p.js("editor.find('a bold one. then a second').length"), 1)
    p.close()


# ------------------------------------------------------------------ reading and finding

def read(p, scope):
    return p.js("(s) => { const r = editor.sentences(s); return [r.list.map(x => x.text), r.from, r.to] }", scope)


def test_reading_and_finding(open_page):
    p = open_page()
    p.open([block("A", style="h1"), block("One here. Two here. Three here."), block("Last one.")])
    p.cursor(1, 12)
    every = ["A", "One here.", "Two here.", "Three here.", "Last one."]
    equal("sentence", read(p, "sentence"), [every, 2, 3])
    equal("here", read(p, "here"), [every, 2, 5])
    equal("paragraph", read(p, "paragraph"), [every[1:4], 0, 3])
    equal("chapter", read(p, "chapter"), [every, 0, 5])
    p.cursor(1, 12, (1, 14))
    equal("selection", read(p, "selection"), [["o"], 0, 1])
    p.cursor(1, 12)
    equal("nothing selected", read(p, "selection"), [[], 0, 0])

    p.js("window.r = editor.sentences('here'); editor.highlight('reading', [r.list[2]])")
    equal("reading is highlighted", p.inner_text(".vi-hl-reading"), "Two here.")
    p.cursor(1, 0)
    p.type("Big ")
    equal("list and highlight stay on their words", [p.js("[r.list[2].text, r.list[0].text]"), p.inner_text(".vi-hl-reading")], [["Two here.", "A"], "Two here."])
    p.js("editor.highlight('find', editor.find('HERE'))")
    equal("find and reading side by side", p.js("[document.querySelectorAll('.vi-hl-find').length > 2, document.querySelectorAll('.vi-hl-reading').length > 0]"), [True, True])
    p.js("editor.highlight('find', []); editor.highlight('reading', [])")
    equal("cleared", p.js("document.querySelectorAll('[class*=vi-hl]').length"), 0)
    equal("whole words", p.js("[editor.find('her').length, editor.find('her', {whole: true}).length, editor.find('here', {whole: true}).length]"), [3, 0, 3])
    equal("matching case", p.js("[editor.find('here').length, editor.find('Here', {matchCase: true}).length, editor.find('\"').length]"), [3, 0, 0])

    p.open("# Head\n\n```\ncode here\n```\nSome **bold** text. A [link](x.html).\n\n| a | b |\n|---|---|\n| c | **d** |", "markdown")
    p.cursor(0, 0)
    equal("read without marks and fences", read(p, "here")[0], ["Head", "code here", "Some bold text.", "A link.", "a b", "c d"])
    p.js("editor.highlight('reading', [editor.find('d')[editor.find('d').length - 1]])")
    equal("highlight inside a rendered table", p.inner_text(".md-cell .vi-hl-reading"), "d")

    p.open([block(f"Paragraph {i}.") for i in range(200)], focus=False)
    p.js("editor.highlight('reading', [editor.find('Paragraph 150.')[0]], {scroll: true})")
    check("scrolls to the highlight", p.is_visible(".vi-hl-reading") and p.js("document.querySelector('main').scrollTop") > 1000)
    p.close()


def test_sessions(open_page):
    p = open_page()
    a = p.open([block(f"a {i}") for i in range(100)])
    p.say("In A.")
    p.js("document.querySelector('main').scrollTop = 700")
    b = p.open([block("b")])
    p.say("In B.")
    equal("each has its place", [p.js("editor.current"), p.js("document.querySelector('main').scrollTop")], [b, 0])
    equal("blocks of one not shown", p.js("(id) => editor.blocks(id).length", a), 100)
    p.js("(id) => editor.show(id)", a)
    equal("scroll position", p.js("document.querySelector('main').scrollTop"), 700)
    p.undo_dictated()
    equal("its own dictated memory", p.texts()[-1], "a 99")
    p.js("(id) => editor.show(id)", b)
    p.js("editor.undo()")
    equal("its own undo", p.texts(), ["b"])
    p.js("editor.undo(); editor.undo()")
    equal("undo does not cross documents", p.texts(), ["b"])
    p.js("([a, b]) => editor.open({id: a, mode: 'rich', blocks: []})", [a, b])
    equal("opening an open one keeps it", p.js("(id) => editor.blocks(id).length", a), 100)
    p.js("(id) => editor.replace({id, mode: 'rich', settings: {}, blocks: [{style: 'p', runs: [{text: 'restored'}]}]})", b)
    p.js("editor.undo()")
    equal("replace gives new content without undo", p.texts(), ["restored"])
    p.js("(id) => editor.close(id)", b)
    equal("closed", [p.js("editor.current"), p.inner_text(".vi-page").strip()], [None, ""])
    p.close()


def test_screens(open_page):
    p = open_page()
    story = [block("The Secret Garden", style="title"), block("Chapter One", style="h1"),
             block("“It was a nightmare,” she said. The door was ", {"text": "open", "i": True}, ", and nobody answered. A long paragraph goes on so that the lines wrap and show their height."),
             block("Normal text with ", {"text": "bold", "b": True}, " and ", {"text": "underlined", "u": True}, " words.\fAfter the break.")]
    for theme in ("light", "dark"):
        p.js("(t) => document.documentElement.dataset.theme = t", theme)
        p.open(story)
        p.shot(f"rich-{theme}")
        p.open(MARKDOWN, "markdown", focus=False)
        p.shot(f"markdown-{theme}")
        p.cursor(3, 2)
        p.js("editor.focus()")
        p.cursor(3, 2)
        p.shot(f"markdown-cursor-{theme}")
        p.cursor(13, 3)
        p.shot(f"markdown-code-{theme}")
        p.cursor(20, 4)
        p.shot(f"markdown-table-{theme}")
    p.close()


def test_highlights_stay(open_page):
    p = open_page()
    p.open([block("a cat and a cat"), block("no"), block("the cat")])
    p.js("editor.highlight('find', editor.find('cat'))")
    lit = lambda: p.js("[...document.querySelectorAll('.vi-hl-find')].map(e => e.textContent)")
    p.cursor(0, 6)
    p.key("Enter")
    equal("after a paragraph is split", lit(), ["cat"] * 3)
    p.key("Backspace")
    p.cursor(1, 0)
    p.type("new ")
    equal("after joining and typing", lit(), ["cat"] * 3)
    p.cursor(0, 2, (2, 4))
    p.key("Delete")
    equal("what is deleted loses its highlight", [p.texts(), lit()], [["a cat"], ["cat"]])
    p.close()


def test_drop(open_page):
    p = open_page()
    for mode in ("markdown", "text"):
        p.open("start", mode)
        p.js("""() => { const data = new DataTransfer(); data.setData('text/html', '<h1><b>A</b></h1><p>B</p>'); data.setData('text/plain', 'A\\n\\nB');
            const box = document.querySelector('.vi-page > p').getBoundingClientRect();
            document.querySelector('.vi-page > p').dispatchEvent(new DragEvent('drop', {dataTransfer: data, bubbles: true, cancelable: true,
                clientX: box.right - 2, clientY: box.top + box.height / 2})) }""")
        equal(f"{mode}: dropped like pasted", p.blocks(), [block("startA"), block(), block("B")])
    p.close()


def test_hostile_font_names(open_page):
    p = open_page()
    bad = '";position:fixed;inset:0;z-index:9999;background:#fff;{}<>\\'
    p.open([block({"text": "from a file", "font": bad}), block("x")])
    p.js(PASTE, "<p><font face='a&#10;\";position:fixed;top:0'>pasted</font></p>")
    check("the words are there", "pasted" in "".join(p.texts()), p.texts())
    equal("no span leaves its place", p.js("[...document.querySelectorAll('.vi-page span')].map(e => getComputedStyle(e).position).filter(x => x !== 'static')"), [])
    check("names are short and clean", p.js("""[...document.querySelectorAll('.vi-page span[style]')].every(e =>
        e.style.length === 1 && e.style.fontFamily.length <= 66)"""), p.js("document.querySelector('.vi-page').innerHTML"))
    p.close()


def test_long_markdown_line(open_page):
    p = open_page()
    line = "*a " * 50000 + "b_ " * 50000
    took = p.js("""async (line) => { const { parseInline } = await import('/js/editor/markdown.js');
        const start = performance.now(); parseInline(line); return performance.now() - start }""", line)
    check("a line of 300 KB parses in under 200 ms", took < 200, took)
    p.open("**b** " * 5000 + "\nshort **b**", "markdown", focus=False)
    equal("shown as plain source", p.js("[...document.querySelectorAll('.vi-page > p')].map(e => e.querySelectorAll('.md-hide').length > 0)"), [False, True])
    p.close()


def test_markdown_drag_ends(open_page):
    p = open_page()
    p.open("**one**\n\n**two**", "markdown")
    p.js("""() => { const line = document.querySelector('.vi-page > p');
        line.dispatchEvent(new MouseEvent('mousedown', {button: 0, bubbles: true}));
        line.dispatchEvent(new DragEvent('dragend', {bubbles: true})) }""")
    p.wait_for_timeout(50)
    p.cursor(0, 3)
    check("lines move again after a drag", p.js("document.querySelector('.vi-page > p').classList.contains('md-source')"), p.shown())
    p.close()


# ------------------------------------------------------------------ speed

NOVEL = """() => {
  const words = 'the door was open and nobody answered when she called into the dark garden again'.split(' ');
  return Array.from({length: 3000}, (_, i) => {
    if (i % 100 === 0) return {style: 'h1', runs: [{text: 'Chapter ' + (i / 100 + 1)}]};
    let text = '';
    for (let w = 0; w < 40; w++) text += (w % 10 ? ' ' : (w ? '. The ' : 'Then ')) + words[(i + w * 7) % words.length];
    return {style: 'p', runs: [{text: text + '.'}]};
  });
}"""

# Milliseconds until the page is drawn again.
TIMED = """async (code) => { const start = performance.now(); await eval(code); document.body.offsetHeight;
  return performance.now() - start }"""
# ------------------------------------------------------------------ right to left, other languages, pasting

PASTE = """(html) => { const data = new DataTransfer(); data.setData('text/html', html); data.setData('text/plain', 'x');
    document.querySelector('.vi-page').dispatchEvent(new ClipboardEvent('paste', {clipboardData: data, bubbles: true, cancelable: true})) }"""


def test_right_to_left(open_page):
    p = open_page()
    directions = "[...document.querySelectorAll('.vi-page > *')].map(e => getComputedStyle(e).direction)"
    p.open([block("مرحبا 123.", style="h1"), {**block("بند"), "list": {"kind": "bullet", "level": 0}}, block("Hello."), block("שלום"), block()])
    equal("each paragraph follows its own text", p.js(directions), ["rtl", "rtl", "ltr", "rtl", "ltr"])
    align = p.js("[...document.querySelectorAll('.vi-page > *')].map(e => getComputedStyle(e).textAlign)")
    equal("unchosen alignment starts where the script does", align[:4], ["start"] * 4)
    mark = p.js("""(() => { const li = document.querySelector('.vi-page [data-list]'), page = li.parentElement;
        const a = li.getBoundingClientRect(), b = page.getBoundingClientRect(); return [a.left - b.left, b.right - a.right] })()""")
    check("a right-to-left list makes room for its mark on the right", mark[1] > mark[0], mark)
    p.js("document.querySelector('#mount').dir = 'rtl'")
    equal("an empty line follows the document's language", p.js(directions)[-1], "rtl")
    p.open([block("مرحبا")])
    p.js("editor.setAlign('left')")
    equal("left can be chosen for right-to-left text", p.blocks()[0].get("align"), "left")
    p.js("editor.setAlign('right')")
    equal("and its own side is no alignment", p.blocks()[0].get("align"), None)
    p.open([block("Hello")])
    p.js("editor.setAlign('left')")
    equal("left is the usual side elsewhere", p.blocks()[0].get("align"), None)
    # What a Word file says wins over the letters, and is kept.
    p.open([{**block("iPhone مرحبا"), "rtl": True}, {**block("مرحبا"), "rtl": False}])
    equal("the file's direction is shown", p.js(directions), ["rtl", "ltr"])
    p.cursor(0, 0)
    p.js("editor.setAlign('left')")
    equal("and counts for the side chosen", p.blocks()[0].get("align"), "left")
    p.type("x")
    equal("and is kept", [b.get("rtl") for b in p.blocks()], [True, False])
    # Enter carries the direction on only while the letters do not speak against it.
    for typed, rtl in (("Hello", "ltr"), ("مرحبا", "rtl")):
        p.open([{**block("مرحبا"), "rtl": True}])
        p.cursor(0, 5)
        p.key("Enter")
        p.type(typed)
        equal(f"after Enter, {typed} starts on its side", p.js(directions), ["rtl", rtl])
    p.open([{**block("مرحبا iPhone"), "rtl": True}])
    p.cursor(0, 6)
    p.key("Enter")
    equal("also for what Enter moves down", p.js(directions), ["rtl", "ltr"])
    p.open([{**block("مرحبا"), "rtl": True}, block("Hello")])
    p.cursor(0, 0, (0, 5))
    p.js("editor.copyFormat()")
    p.cursor(1, 0, (1, 5))
    p.js("editor.pasteFormat()")
    equal("the format painter leaves the direction", [b.get("rtl") for b in p.blocks()], [True, None])
    p.js("document.querySelector('#mount').dir = 'ltr'")
    p.open("# عنوان\n- بند\n- [x] تم\nplain", mode="markdown", focus=False)
    equal("Markdown lines too", p.js(directions), ["rtl", "rtl", "rtl", "ltr"])
    p.close()


def test_find_turkish(open_page):
    p = open_page()
    found = "(q) => editor.find(q).map(r => [r.from, r.to])"
    p.open([block("Işık IŞIK ışık")], lang="tr")
    equal("Turkish dotless i", p.js(found, "ışık"), [[1, 5], [6, 10], [11, 15]])
    p.open([block("İZ iz IZ")], lang="tr")
    equal("Turkish dotted i", p.js(found, "iz"), [[1, 3], [4, 6]])
    p.open([block("İstanbul ẞ x")])
    equal("elsewhere İ is an i, and nothing moves", p.js(found, "i"), [[1, 2]])
    equal("capital sharp s", p.js(found, "ß"), [[10, 11]])
    p.close()


def test_wide_table(open_page):
    p = open_page()
    p.open("| a | b |\n|---|---|\n| " + "long" * 60 + " | second |\n", mode="markdown", focus=False)
    wide = p.js("""(() => { const page = document.querySelector('.vi-page').getBoundingClientRect();
        return Math.max(...[...document.querySelectorAll('.md-cell')].map(c => c.getBoundingClientRect().right)) - page.right })()""")
    check("a wide table stays on the page", wide <= 0, wide)
    p.close()


def test_paste_table_and_blank_lines(open_page):
    p = open_page()
    p.open()
    p.js(PASTE, "<p>before</p><table><tr><th>Name</th><th>Age</th></tr>\n<tr><td><p>Ann</p><p>Lee</p></td><td>\n <p>7</p>\n</td></tr><tr><td></td><td><b>8</b></td></tr></table><p>after</p>")
    equal("only a row with a cell of several paragraphs becomes paragraphs", p.texts(), ["before", "Name\tAge", "Ann", "Lee", "7", "\t8", "after"])
    p.open()
    p.js(PASTE, "<table><tr><th>Name</th><th>Age</th></tr><tr><td><p>Ann</p></td><td>\n <p>7<br></p>\n</td></tr><tr><td></td><td><b>8</b></td></tr></table>")
    equal("a table of one-line cells is one paragraph per row", p.texts(), ["Name\tAge", "Ann\t7", "\t8"])
    p.open()
    p.js(PASTE, "<table><tr><td><h2>News</h2><p>One.</p><ul><li>item</li></ul>loose <b>words</b></td></tr><tr><td>Two.</td></tr></table>")
    equal("a layout table gives its paragraphs", p.texts(), ["News", "One.", "item", "loose words", "Two."])
    equal("with what they were", [(b["style"], bool(b.get("list"))) for b in p.blocks()[:3]], [("h2", False), ("p", False), ("p", True)])
    p.open()
    p.js(PASTE, '<p>a</p><br style="mso-special-character:line-break;page-break-before:always"><p>b</p>')
    check("a page break between paragraphs stays", "\f" in "".join(p.texts()), p.texts())
    p.open()
    p.js(PASTE, '<meta charset="utf-8"><b style="font-weight:normal" id="docs-internal-guid-1"><p dir="ltr"><span>one</span></p><br><p dir="ltr"><span>two</span></p><br><br><p><span>three<br>four</span></p></b>')
    equal("Google Docs' empty lines are not doubled", p.texts(), ["one", "", "two", "", "", "three\nfour"])
    p.close()


# ------------------------------------------------------------------ files, in the whole app

def until(p, expr, arg=None, pg=None):
    """The app's page refuses a script made from a string, so this asks again and again."""
    pg = pg or p.pg
    for _ in range(200):
        if pg.evaluate(expr, arg):
            return
        pg.wait_for_timeout(50)
    raise TimeoutError(expr)


def app_page(open_page):
    p = open_page()
    base = p.url.rsplit("/", 1)[0]
    p.context.request.patch(base + "/api/settings", headers={"x-vocalink": "1"}, data={"setup_done": True, "language": "en"})
    p.pg.goto(base + "/")
    until(p, "document.body.dataset.ready")
    p.base = base
    return p


def close_app(p):
    """Closes a page where the server was meant to refuse something."""
    p.errors[:] = [e for e in p.errors if "Failed to load resource" not in e]
    p.close()


def open_file(p, path):
    p.context.request.post(p.base + "/api/files/hand", headers={"x-vocalink": "1"}, data=[str(path)])
    p.js("app.docs.takePending()")
    until(p, "(name) => app.docs.current?.home.path?.endsWith(name)", path.name)
    return p.js("app.docs.current.id")


def toasts(p):
    return p.js("[...document.querySelectorAll('#toasts > *')].map(t => t.textContent)")


FOCUS = "dispatchEvent(new Event('focus'))"


def test_file_gone(open_page):
    p = app_page(open_page)
    folder = Path(tempfile.mkdtemp(prefix="vocalink-gone-"))
    file = folder / "gone.txt"
    for action in ("app.docs.close()", "app.docs.save()"):
        file.write_text("words\n")
        open_file(p, file)
        file.unlink()
        p.js(f"void {action}")
        p.wait_for_selector("dialog[open]")
        check(f"{action}: says the file is gone", "The file is gone" in p.inner_text("dialog[open]"), p.inner_text("dialog[open]"))
        equal("the safe button has the focus", p.js("document.activeElement.textContent"), "Save it again")
        p.locator("dialog[open]").get_by_role("button", name="Save it again").click()
        until(p, "!document.querySelector('dialog[open]')")
        for _ in range(100):
            if file.exists():
                break
            p.wait_for_timeout(50)
        equal("written again", file.read_text(), "words\n")
        p.js("app.docs.close()")
    file.write_text("other\n")
    open_file(p, file)
    file.unlink()
    p.js(FOCUS)
    until(p, "app.docs.current.unsaved")
    check("coming back to the window says so", any("The file is gone" in t for t in toasts(p)), toasts(p))
    p.js("void app.docs.close()")
    p.wait_for_selector("dialog[open]")
    p.locator("dialog[open]").get_by_role("button", name="Keep in VocalInk").click()
    until(p, "!app.docs.current || !app.docs.current.home.path")
    shutil.rmtree(folder)
    close_app(p)


def test_file_questions_and_messages(open_page):
    p = app_page(open_page)
    folder = Path(tempfile.mkdtemp(prefix="vocalink-msg-"))
    file = folder / "a.txt"
    file.write_text("words\n")
    first = open_file(p, file)
    file.write_text("theirs\n")
    p.js("void app.docs.save()")
    p.wait_for_selector("dialog[open]")
    equal("the safe button has the focus", p.js("document.activeElement.textContent"), "Cancel")
    p.keyboard.press("Enter")
    until(p, "!document.querySelector('dialog[open]')")
    equal("Enter overwrote nothing", file.read_text(), "theirs\n")
    file.write_text("words\n")
    file.chmod(0o444)
    p.js("app.editor.edit((tr) => tr.insertText('!'))")
    p.js("app.docs.save()")
    until(p, "document.querySelector('#toasts').childElementCount")
    p.js("app.docs.create()")
    equal("a message about a file leaves with its document", toasts(p), [])
    file.chmod(0o644)
    p.js("(id) => app.docs.close(id, null)", p.js("app.docs.current.id"))
    shutil.rmtree(folder)
    close_app(p)


def test_messages_about_a_file_come_back(open_page):
    p = app_page(open_page)
    folder = Path(tempfile.mkdtemp(prefix="vocalink-back-"))
    file = folder / "a.txt"
    file.write_text("words\n")
    first = open_file(p, file)
    file.unlink()
    p.js(FOCUS)
    until(p, "document.querySelector('#toasts').childElementCount")
    other = p.js("app.docs.create()")
    equal("it leaves with its document", toasts(p), [])
    p.js("(id) => app.docs.open(id)", first)
    check("and comes back with it", any("The file is gone" in t for t in toasts(p)), toasts(p))
    p.locator("#toasts").get_by_role("button", name="Close message").click()
    p.js("(id) => app.docs.open(id)", other)
    p.js("(id) => app.docs.open(id)", first)
    equal("but not once it was closed", toasts(p), [])
    p.js("void app.docs.save()")
    p.wait_for_selector("dialog[open]")
    p.locator("dialog[open]").get_by_role("button", name="Save it again").click()
    until(p, "!app.docs.current.unsaved")
    shutil.rmtree(folder)
    close_app(p)


def test_each_note_stays_with_its_document(open_page):
    p = app_page(open_page)
    folder = Path(tempfile.mkdtemp(prefix="vocalink-notes-"))
    old, new = folder / "old.txt", folder / "new.txt"
    old.write_text("words\n")
    first = open_file(p, old)
    old.write_text("theirs\n")
    new.write_text("more\n")
    p.context.request.post(p.base + "/api/files/hand", headers={"x-vocalink": "1"},
                           data=[str(old), str(new), str(folder / "none.txt")])
    p.js("app.docs.takePending()")
    until(p, "app.docs.current?.home.path?.endsWith('new.txt')")
    said = lambda what: any(what in t for t in toasts(p))
    check("a file that did not open is reported", said("none.txt"), toasts(p))
    check("another document's note is not shown", not said("kept in the versions"), toasts(p))
    p.js("(id) => app.docs.open(id)", first)
    check("it is shown with its document", said("kept in the versions"), toasts(p))
    p.locator("#toasts").get_by_role("button", name="Close message").first.click()
    shutil.rmtree(folder)
    close_app(p)


def test_a_file_that_does_not_answer(open_page):
    p = app_page(open_page)
    folder = Path(tempfile.mkdtemp(prefix="vocalink-hung-"))
    file = folder / "a.txt"
    file.write_text("words\n")
    open_file(p, file)
    # A network drive that hangs: the question is never answered.
    p.context.route("**/state", lambda route: None)
    p.js("void app.docs.close().then(() => (window.closed_ = true))")
    until(p, "window.closed_")
    check("closing goes on without an answer", True)
    shutil.rmtree(folder)
    p.context.close()


def test_closing_a_card_by_keyboard(open_page):
    p = app_page(open_page)
    p.js("""import('/js/core/dialogs.js').then(({message}) => {
        message('older', {sticky: true, actions: [{label: 'Undo', run: () => (window.undone = true)}]});
        message('newer', {sticky: true}) })""")
    until(p, "document.querySelector('#toasts').childElementCount === 2")
    p.locator("#toasts > :last-child .shut").focus()
    p.keyboard.press("Enter")
    equal("the next card's × has the keyboard, not its Undo", p.js("document.activeElement.getAttribute('aria-label')"), "Close message")
    p.keyboard.press("Enter")
    check("so a second Enter undoes nothing", not p.js("window.undone"))
    p.close()


def test_formats_for_word_documents(open_page):
    p = app_page(open_page)
    offered = "[...document.querySelectorAll('dialog.formats input')].map(i => i.value)"
    for mode, expected in (("rich", False), ("text", True)):
        p.js("(mode) => app.docs.create({mode})", mode)
        p.js("void app.docs.export()")
        p.wait_for_selector("dialog.formats[open]")
        values = p.js(offered)
        for kind in ("manuscript", "subtitles", "table", "data"):
            equal(f"{mode}: whether {kind} is offered", kind in values, expected)
        check("plain text stays", "text" in values, values)
        p.keyboard.press("Escape")
        until(p, "!document.querySelector('dialog[open]')")
    p.close()


def test_two_windows(open_page):
    p = app_page(open_page)
    id = p.js("app.docs.create({blocks: [{style: 'p', runs: [{text: 'one'}]}]})")
    other = p.context.new_page()
    other.goto(p.base + "/#s=" + p.js("sessionStorage.getItem('vocalink.secret')"))
    until(p, "document.body.dataset.ready", pg=other)
    other.evaluate("(id) => app.docs.open(id)", id)
    p.js("app.editor.edit((tr) => tr.insertText(' two'))")
    until(p, "app.docs.stored")
    other.evaluate(FOCUS)
    until(p, "app.editor.blocks()[0].runs[0].text === 'one two'", pg=other)
    check("the other window shows the new state", True)
    other.close()
    p.close()


def median_and_worst(values):
    values = sorted(values)
    return round(values[len(values) // 2], 1), round(values[int(len(values) * 0.95)], 1)


def type_timed(p, keys=30):
    """Each real key: from before it is handled until the change is made and the
    page is laid out again (painting not included)."""
    p.js("""() => { window.times = []; if (window.timing) return; window.timing = true;
        let start = 0;
        addEventListener('keydown', () => (start = performance.now()), true);
        addEventListener('input', () => setTimeout(() => { document.body.offsetHeight; times.push(performance.now() - start) }), true);
    }""")
    for c in "a quick brown fox jumps over the lazy dog and more"[:keys]:
        p.keyboard.press("Space" if c == " " else c)
        p.wait_for_timeout(100)
    return median_and_worst(p.js("window.times"))


def share(p):
    """What the editor itself takes for a typed character, without the browser's layout."""
    return median_and_worst(p.js("""() => Array.from({length: 30}, () => { const start = performance.now();
        editor.edit(tr => tr.insertText('x')); return performance.now() - start })"""))


# The find bar of the program on the bare page, so that its own work is timed.
FIND = """async () => {
  document.body.insertAdjacentHTML('beforeend', '<div id="findbar" hidden><input id="find-text"><input id="replace-text">' +
    '<input id="find-case" type="checkbox"><input id="find-whole" type="checkbox"><span id="find-count"></span>' +
    ['find-next', 'find-prev', 'replace-one', 'replace-all', 'find-close'].map((id) => `<button id="${id}"></button>`).join('') + '</div>');
  const { createFind } = await import('/js/shell/find.js');
  const heard = {};
  log.changes.push = () => heard.changed?.();
  window.find = createFind({ editor, docs: { current: true }, on: (event, fn) => (heard[event] = fn), message() {} });
}"""


def test_speed(open_page):
    p = open_page()
    novel = p.js(NOVEL)
    words = sum(len(b["runs"][0]["text"].split()) for b in novel)
    p.js("(blocks) => window.novel = {id: 'novel', mode: 'rich', settings: {}, blocks}", novel)
    opened = p.js(TIMED, "editor.open(novel); editor.show('novel'); editor.focus()")
    numbers = {"words": words, "open": round(opened)}
    p.cursor(1500, 20)
    p.js("document.querySelector('.vi-page > :nth-child(1501)').scrollIntoView()")
    numbers["typing"] = type_timed(p)
    numbers["editor's share"] = share(p)
    p.js(FIND)
    p.js("find.open()")
    numbers["find a common letter"] = round(p.js(TIMED, """(async () => {
        const box = document.querySelector('#find-text'); box.value = 'e'; box.dispatchEvent(new Event('input'));
        while (!document.querySelector('#find-count').textContent) await new Promise(requestAnimationFrame) })()"""))
    p.cursor(1500, 20)
    p.js("editor.focus()")
    check("of very many places those nearby are marked", 0 < p.js("document.querySelectorAll('.vi-hl-find').length") <= 2000)
    length = p.js("editor.stats().characters")
    numbers["typing, find open"] = type_timed(p)
    check("the keys went into the text", p.js("editor.stats().characters") > length + 20)
    numbers["editor's share, find open"] = share(p)
    p.js("find.close()")
    p.cursor(1500, 20)
    numbers["blocks"] = round(p.js(TIMED, "editor.blocks()"), 1)
    p.type("q")
    numbers["blocks after a key"] = round(p.js(TIMED, "editor.blocks()"), 1)
    numbers["delete sentence"] = round(p.js(TIMED, "editor.deleteTarget({unit: 'sentence'})"))
    numbers["dictate"] = round(p.js(TIMED, "editor.insertDictated('More words.')"))
    numbers["stats"] = round(p.js(TIMED, "editor.stats()"))
    p.open([block("short")])
    numbers["show the novel again"] = round(p.js(TIMED, "editor.show('novel')"))

    # Plain prose with some formatting, and as a harder case formatting in every line.
    for name, every in (("markdown", 7), ("markdown, all formatted", 1), ("plain text", 0)):
        lines = ["## Heading" if i % 20 == 0 else f"Line {i} with **bold**, *italic* and [a link](x) in it." if every and i % every == 0
                 else f"Line {i} of the story, where nothing needs to be shown differently." for i in range(10000)]
        p.js("""([name, mode, lines]) => window.long = {id: name, mode, settings: {}, blocks: lines.map(t => ({style: 'p', runs: [{text: t}]}))}""",
             [name, "markdown" if every else "text", lines])
        numbers[name + " open"] = round(p.js(TIMED, "editor.open(long); editor.show(long.id); editor.focus()"))
        p.cursor(5001, 10)
        p.js("document.querySelector('.vi-page > :nth-child(5002)').scrollIntoView({block: 'center'})")
        numbers[name + " typing"] = type_timed(p)
        numbers[name + " editor's share"] = share(p)
    print("NUMBERS (ms; typing is median, 95th percentile):", numbers, flush=True)
    check("a novel opens in under 1 s", numbers["open"] < 1000, numbers)
    check("blocks() is under 50 ms", numbers["blocks"] < 50 and numbers["blocks after a key"] < 50, numbers)
    # The goal is 16 ms a key. These limits are loose, for a busy computer, and
    # catch work that grows with the square of the length. The browser's own
    # editing of 10000 paragraphs alone takes longer than 16 ms.
    check("typing in a novel is quick", numbers["typing"][0] < 33, numbers)
    check("a key with find open costs under 16 ms", numbers["editor's share, find open"][0] < 16
          and numbers["typing, find open"][0] < numbers["typing"][0] + 16, numbers)
    check("the editor's part of a key in 10000 lines is bounded", numbers["markdown editor's share"][0] < 60, numbers)
    p.close()


def main():
    if not BINARY.exists():
        raise SystemExit(f"FAIL build first: {BINARY} is missing")
    names = [a for a in sys.argv[1:] if "/" not in a]
    # `speed` runs only when named: what runs next to it would spoil the numbers.
    assert all("test_" + n in globals() for n in names), f"no such test among {names}"
    tests = [f for n, f in globals().items() if n.startswith("test_") and (n[5:] in names if names else n != "test_speed")]
    # "2/3": the second of three equal parts, so that parts can run side by side.
    for part in [a for a in sys.argv[1:] if "/" in a]:
        i, n = map(int, part.split("/"))
        tests = tests[i - 1::n]
    tmp = Path(tempfile.mkdtemp(prefix="vocalink-editor-"))
    server, port = start_server(tmp)
    key = (tmp / "data" / "session").read_text()
    try:
        with sync_playwright() as pw:
            browser = launch(pw)
            for test in can_run(tests):
                print("--", test.__name__[5:], flush=True)
                opened = []

                def open_page():
                    opened.append(Page(browser, f"{address(port)}/?k={key}"))
                    return opened[-1]

                try:
                    reset_prefs(port, key)
                    test(open_page)
                except Exception as e:
                    check(test.__name__ + " finished", False, f"{type(e).__name__}: {e}")
                    traceback.print_exc()
                    for page in opened:
                        try:
                            page.context.close()
                        except Exception:
                            pass
            browser.close()
    finally:
        server.kill()
        server.wait()
        shutil.rmtree(tmp, ignore_errors=True)
    print(f"\n{len(failed)} failed" + ("" if not failed else ": " + "; ".join(failed)))
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
