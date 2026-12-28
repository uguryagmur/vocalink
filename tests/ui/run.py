#!/usr/bin/env python3
"""Browser tests of the page. Needs Python Playwright (with Chromium) and a built
target/release/vocalink:  python tests/ui/run.py [name...]

It starts its own server with temporary folders and answers the engine, model,
transcription and speech routes itself, so no model or network is used."""

import io, json, math, os, random, shutil, socket, struct, subprocess, sys, tempfile, time, traceback, urllib.request, wave
from pathlib import Path
from urllib.parse import parse_qs, urlparse

from playwright.sync_api import sync_playwright

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
BINARY = ROOT / "target" / "release" / "vocalink"
SCREENS = HERE / "screens"
failed = []


def check(name, ok, extra=""):
    print(("PASS " if ok else "FAIL ") + name + ("" if ok else f"  [{extra}]"), flush=True)
    if not ok:
        failed.append(name)


def equal(name, got, want):
    check(name, got == want, f"got {got!r}, wanted {want!r}")


def wav(samples, rate=16000):
    out = io.BytesIO()
    with wave.open(out, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(rate)
        w.writeframes(b"".join(struct.pack("<h", int(s * 32767)) for s in samples))
    return out.getvalue()


def speech_like(rate=48000):
    """Bursts of loud noise with pauses, which the page cuts into passages."""
    random.seed(1)
    burst = [random.uniform(-0.5, 0.5) * abs(math.sin(i / rate * 12)) for i in range(int(rate * 0.8))]
    return wav([0.0] * (rate // 2) + burst + [0.0] * int(rate * 1.5), rate)


# ------------------------------------------------------------------ server

def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def start_server(tmp):
    for _ in range(5):
        # Another program may take the port in between: then it says so and ends.
        port = free_port()
        with open(tmp / "server.log", "w") as log:
            server = subprocess.Popen(
                [BINARY, "--port", str(port), "--data", tmp / "data", "--models", tmp / "models", "--no-open"],
                stdout=log, stderr=subprocess.STDOUT)
        for _ in range(150):
            # Only our own server counts: its first line says it has the port.
            if (tmp / "server.log").read_text().startswith("VocalInk: http"):
                return server, port
            if server.poll() is not None:
                break
            time.sleep(0.1)
        server.kill()
        server.wait()
    raise SystemExit("FAIL server did not start:\n" + (tmp / "server.log").read_text())


# ------------------------------------------------------------------ fakes

def model(id, name, bytes, langs=("en", "tr"), downloaded=False, note=""):
    return {"id": id, "name": name, "bytes": bytes, "langs": list(langs), "names": True, "note": note,
            "downloaded": downloaded, "progress": None, "error": None}


class Fake:
    """The routes of the contract, answered in the test."""

    def __init__(self):
        self.models = [
            model("cohere-transcribe-2.0", "Cohere Transcribe 2", 2_352_361_856, ("en",), True),
            model("whisper-large-v3-turbo", "Whisper large v3 turbo", 886_381_728, downloaded=True),
            model("whisper-small", "Whisper small", 269_751_136),
        ]
        self.command_models = [
            model("judge-small", "Small judge", 1_100_000_000, downloaded=True, note="Needs 8 GB of memory"),
            model("judge-big", "Big judge", 2_500_000_000),
        ]
        self.judge = {"available": True, "reason": None}
        self.replies, self.queries, self.spoken, self.deleted, self.downloaded = [], [], [], [], []
        self.hold, self.held = False, []

    def all(self):
        return self.models + self.command_models

    def attach(self, context):
        context.route("**/api/engines", lambda r: r.fulfill(json={
            "models": self.models, "command_models": self.command_models,
            "apple": {"available": False, "reason": "needs a Mac"}, "judge": self.judge}))
        context.route("**/api/models/*", self.model_route)
        context.route("**/api/transcribe?*", self.transcribe)
        context.route("**/api/voices?*", lambda r: r.fulfill(json=[{"name": "Test voice"}]))
        context.route("**/api/speak", self.speak)

    def model_route(self, route):
        id, _, query = route.request.url.rsplit("/", 1)[1].partition("?")
        m = next(m for m in self.all() if m["id"] == id)
        assert route.request.headers.get("x-vocalink") == "1"
        if route.request.method == "DELETE":
            self.deleted.append(id)
            m.update(downloaded=False, progress=None)
        else:
            assert query == "once=1", "the program refuses a download without leave"
            self.downloaded.append(id)
            m.update(progress=m["bytes"] // 4)
        route.fulfill(json={})

    def transcribe(self, route):
        self.queries.append({k: v[0] for k, v in parse_qs(urlparse(route.request.url).query, keep_blank_values=True).items()})
        if self.hold:
            self.held.append(route)
            return
        reply = self.replies.pop(0) if self.replies else ""
        if isinstance(reply, str):
            reply = {"text": reply}
        route.fulfill(json={"text": "", "action": None, "warning": None, **reply})

    def speak(self, route):
        self.spoken.append(json.loads(route.request.post_data)["text"])
        route.fulfill(body=wav([0.0] * 32000), content_type="audio/wav")


# ------------------------------------------------------------------ page helpers

class Page:
    def __init__(self, browser, url, mac=False, **options):
        self.fake = Fake()
        self.context = browser.new_context(viewport={"width": 1280, "height": 900}, **options)
        self.context.grant_permissions(["microphone"])
        if mac:
            self.context.add_init_script("Object.defineProperty(navigator, 'platform', {get: () => 'MacIntel'})")
        self.fake.attach(self.context)
        self.url = url
        self.errors = []
        self.pg = self.context.new_page()
        self.pg.on("pageerror", lambda e: self.errors.append(str(e)))
        self.pg.on("console", lambda m: m.type == "error" and "409" not in m.text and self.errors.append(m.text))
        self.pg.goto(url)
        self.wait("doc && doc.id")

    def __getattr__(self, name):
        return getattr(self.pg, name)

    def js(self, expr, arg=None):
        return self.pg.evaluate(expr, arg)

    def wait(self, expr, timeout=15):
        end = time.time() + timeout
        while not self.js(expr):
            if time.time() > end:
                raise TimeoutError(expr)
            self.pg.wait_for_timeout(50)

    def key(self, combo, wait=60):
        self.pg.keyboard.press(combo)
        self.pg.wait_for_timeout(wait)

    def new_doc(self):
        """A fresh document with the cursor in it."""
        old = self.js("doc.id")
        self.js("create('Test')")
        self.wait(f"doc.id !== '{old}'")
        self.pg.click("#page")

    def texts(self):
        return self.js("serialize(editor).map(b => b.runs.map(r => r.text).join(''))")

    def blocks(self):
        return self.js("serialize(editor)")

    def saved(self):
        self.wait("changes === savedChanges")

    def say(self, *replies):
        """Sends one passage for each reply, as if it had been spoken."""
        for reply in replies:
            self.fake.replies.append(reply)
            self.js("send([new Float32Array(1600)], 16000, $('#lang').value)")
            self.wait("pending === 0")

    def message(self):
        return self.js("$('#message').hidden ? '' : $('#message span').textContent")

    def press_event(self, **event):
        """A key event the keyboard cannot produce here; true if the page took it."""
        return self.js("""(init) => !document.activeElement.dispatchEvent(
            new KeyboardEvent('keydown', {bubbles: true, cancelable: true, ...init}))""", event)

    def close(self):
        check("no script errors", not self.errors, self.errors)
        self.context.close()


# ------------------------------------------------------------------ tests

def test_typing_and_saving(open_page):
    p = open_page()
    p.new_doc()
    p.fill("#title", "My Book")
    p.click("#page")
    p.keyboard.type("Chapter One")
    p.click("#tab-style")
    p.select_option("#style", "h1")
    p.keyboard.press("End")
    p.keyboard.press("Enter")
    p.keyboard.type("It was dark. ")
    p.click('[data-cmd="bold"]')
    p.keyboard.type("Very dark.")
    p.saved()
    equal("saved label", p.inner_text("#saved"), "Saved")
    p.reload()
    p.wait("doc && doc.title === 'My Book'")
    equal("typed text survives a reload", p.texts(), ["Chapter One", "It was dark. Very dark."])
    equal("styles survive a reload", [p.blocks()[0]["style"], p.blocks()[1]["runs"][-1].get("b")], ["h1", True])
    p.wait("$('#outline').textContent.includes('Chapter One')")
    check("outline and word count", "7 words" in p.inner_text("#count"), p.inner_text("#count"))

    p.click("#tab-style")
    p.select_option("#page-size", "a5")
    p.select_option("#docsize", "14")
    p.click("#page p")
    p.key("Control+a")
    p.select_option("#selsize", "18")
    p.saved()
    equal("page and size settings", [p.js("doc.settings.page"), p.js("doc.settings.size")], ["a5", 14])

    other = p.context.new_page()
    other.goto(p.url)
    for _ in range(100):
        if other.evaluate("Boolean(doc && doc.title === 'My Book')"):
            break
        other.wait_for_timeout(50)
    p.click("#page")
    p.keyboard.type("first window")
    p.saved()
    other.click("#page")
    other.keyboard.type("second window")
    for _ in range(100):
        if "(copy)" in other.input_value("#title"):
            break
        other.wait_for_timeout(50)
    check("a conflicting save becomes a copy", "(copy)" in other.input_value("#title"), other.input_value("#title"))
    other.close()

    p.new_doc()
    p.keyboard.press("Control+z")
    check("undo does not cross documents", "window" not in p.inner_text("#page"), p.inner_text("#page"))
    p.click("#tab-file")
    before = p.locator("#docs option").count()
    p.click("#delete")
    p.click("#ask button[value=ok]")
    p.wait(f"$('#docs').options.length === {before - 1}")
    check("delete a document", True)
    p.click("#history")
    p.wait("$('#history-dialog').open")
    check("history opens", True)
    p.close()


def test_tabs(open_page):
    p = open_page()
    equal("four tabs", p.locator('[role=tablist] [role=tab]').all_inner_texts(), ["File", "Style", "Voice & AI", "Settings"])
    for sel in (".brand", "#title", "#saved", "#dictate", "#level"):
        for tab in ("file", "settings"):
            p.click("#tab-" + tab)
            if sel != "#saved":
                check(f"top bar shows {sel} on {tab}", p.is_visible(sel))
    p.click("#tab-file")
    p.focus("#tab-file")
    for key, want in (("ArrowRight", "style"), ("ArrowRight", "voice"), ("End", "settings"), ("ArrowRight", "file"), ("ArrowLeft", "settings"), ("Home", "file")):
        p.key(key)
        equal(f"{key} goes to {want}", p.js("[document.activeElement.id, document.activeElement.ariaSelected]"), ["tab-" + want, "true"])
        equal(f"only the {want} panel shows", p.js("[...document.querySelectorAll('[role=tabpanel]')].filter(e => !e.hidden).map(e => e.id)"), ["panel-" + want])
    p.new_doc()
    p.keyboard.type("hello world")
    for _ in range(5):
        p.keyboard.press("Shift+ArrowLeft")
    p.click("#tab-style")
    equal("clicking a tab keeps the selection", p.js("getSelection().toString()"), "world")
    p.click('[data-cmd="italic"]')
    equal("a tab's button acts on the selection", p.blocks()[0]["runs"][-1], {"text": "world", "i": True})
    p.click("#tab-voice")
    p.click("#names")
    p.click("#tab-style")
    p.click('[data-cmd="bold"]')
    check("selection survives typing in another tab", p.blocks()[0]["runs"][-1].get("b"), p.blocks())
    p.click("#tab-voice")
    p.reload()
    p.wait("doc && doc.id")
    check("the tab is remembered", p.is_visible("#panel-voice") and not p.is_visible("#panel-file"))
    p.close()


DARK = "rgb(36, 36, 40)"


def test_theme(open_page):
    p = open_page(color_scheme="dark")
    theme = "document.documentElement.dataset.theme"
    background = "getComputedStyle(editor).backgroundColor"
    equal("default is Match the Mac", p.input_value("#theme"), "auto")
    equal("follows a dark Mac", [p.js(theme), p.js(background)], ["dark", DARK])
    p.emulate_media(color_scheme="light")
    p.wait(theme + " === 'light'")
    check("follows the Mac changing", True)
    p.click("#tab-settings")
    p.select_option("#theme", "dark")
    p.reload()
    p.wait("doc && doc.id")
    equal("Dark is remembered", [p.js(theme), p.input_value("#theme")], ["dark", "dark"])
    p.click("#tab-settings")
    p.emulate_media(media="print")
    equal("printing is black on white", p.js("[getComputedStyle(editor).color, getComputedStyle(editor).backgroundColor, getComputedStyle(document.body).color]"),
          ["rgb(0, 0, 0)", "rgb(255, 255, 255)", "rgb(0, 0, 0)"])
    check("menus are not printed", not p.is_visible("header"))
    p.emulate_media(media="screen")
    p.select_option("#theme", "light")
    equal("Light", [p.js(theme), p.js(background)], ["light", "rgb(255, 255, 255)"])
    p.close()


def test_screens(open_page):
    SCREENS.mkdir(exist_ok=True)
    for theme in ("light", "dark"):
        p = open_page(color_scheme=theme)
        p.new_doc()
        p.fill("#title", "The Secret Garden")
        p.click("#page")
        p.keyboard.type("Chapter One")
        p.js("setStyle('h1')")
        p.keyboard.press("End")
        p.keyboard.press("Enter")
        p.keyboard.type("“It was a nightmare,” she said. The door was open. Nobody answered.")
        p.saved()
        p.wait("$('#outline').textContent.includes('Chapter')")
        for tab in ("file", "style", "voice"):
            p.click("#tab-" + tab)
            p.screenshot(path=SCREENS / f"{theme}-{tab}.png")
        p.key("Control+Home")
        p.click("#page p")
        p.key("Home")
        p.key("Control+2")
        p.wait("CSS.highlights.has('reading')")
        p.screenshot(path=SCREENS / f"{theme}-reading.png")
        p.key("Escape")
        p.click("#tab-settings")
        p.screenshot(path=SCREENS / f"{theme}-settings.png")
        p.key("Control+Slash")
        p.screenshot(path=SCREENS / f"{theme}-shortcuts.png")
        p.click("#models-section li button >> text=Delete")
        p.screenshot(path=SCREENS / f"{theme}-dialog.png")
        p.click("#ask button >> text=Cancel")
        p.set_viewport_size({"width": 900, "height": 700})
        p.click("#tab-voice")
        p.screenshot(path=SCREENS / f"{theme}-narrow.png")
        p.close()
    check("screenshots saved", len(list(SCREENS.glob("*.png"))) >= 14)


# The contract's table, as the list in Settings shows it off a Mac.
LIST = {
    "Start or stop dictating": "Ctrl+Space  or  Ctrl+D",
    "Read aloud: sentence": "Ctrl+1", "Read aloud: paragraph": "Ctrl+2", "Read aloud: chapter": "Ctrl+3",
    "Read aloud: from cursor": "Ctrl+4", "Read aloud: selection": "Ctrl+5",
    "Pause or resume reading": "Ctrl+Shift+Space", "Stop reading": "Esc  or  Ctrl+.",
    "Previous sentence while reading": "Alt+↑", "Next sentence while reading": "Alt+↓",
    "Slower voice": "Ctrl+Shift+,", "Faster voice": "Ctrl+Shift+.",
    "Normal text": "Ctrl+Alt+0", "Heading 1": "Ctrl+Alt+1", "Heading 2": "Ctrl+Alt+2", "Heading 3": "Ctrl+Alt+3", "Title": "Ctrl+Alt+T",
    "Align left": "Ctrl+Shift+L", "Centre": "Ctrl+Shift+E", "Align right": "Ctrl+Shift+R", "Justify": "Ctrl+Shift+J",
    "Save": "Ctrl+S", "Save as Word": "Ctrl+Shift+S", "Open Word file": "Ctrl+O", "Print": "Ctrl+P",
    "Settings": "Ctrl+,", "Keyboard shortcuts": "Ctrl+/", "Change theme": "Ctrl+Shift+D",
}


def test_shortcuts(open_page):
    p = open_page()
    rows = p.js("[...$('#shortcuts').rows].map(r => [r.cells[0].textContent, r.cells[1].textContent])")
    equal("the shortcut list matches the contract", dict(rows), LIST)
    equal("tooltip of Dictate", p.get_attribute("#dictate", "title"), "Start or stop dictating (Ctrl+Space, Ctrl+D)")
    for sel, text in (('[data-read="chapter"]', "Ctrl+3"), ("#prev", "Alt+↑"), ('[data-cmd="justifyFull"]', "Ctrl+Shift+J"),
                      ("#export", "Ctrl+Shift+S"), ("#print", "Ctrl+P"), ("#style", "Ctrl+Alt+T"), ("#tab-settings", "Ctrl+,")):
        check(f"tooltip of {sel}", text in p.get_attribute(sel, "title"), p.get_attribute(sel, "title"))

    p.new_doc()
    for keys in ("Control+Space", "Control+d"):
        p.key(keys)
        p.wait("Boolean(recording)")
        p.key(keys)
        p.wait("!recording && pending === 0")
        check(keys + " starts and stops dictating", True)

    p.new_doc()
    p.keyboard.type("One here. Two here. Three here.")
    p.keyboard.press("Enter")
    p.keyboard.type("Last one.")
    p.js("() => { const t = editor.children[0].firstChild; getSelection().collapse(t, 12) }")
    p.wait_for_timeout(100)

    def reads(keys, want):
        p.js("() => { const t = editor.children[0].firstChild; editor.focus(); getSelection().setBaseAndExtent(t, 12, t, 14) }")
        p.wait_for_timeout(100)
        p.fake.spoken.clear()
        p.key(keys)
        p.wait("CSS.highlights.has('reading')")
        equal(keys + " reads", p.fake.spoken[0], want)
        p.key("Escape")
        equal("Esc stops reading", p.js("reading"), None)

    reads("Control+1", "Two here.")
    reads("Control+2", "One here.")
    reads("Control+3", "One here.")
    reads("Control+4", "Two here.")
    reads("Control+5", "o")

    now = "reading && reading.list[reading.i].toString().trim()"
    for keys, start in (("Control+4", "Two here."), ("Control+1", "Two here.")):
        p.js("() => { const t = editor.children[0].firstChild; editor.focus(); getSelection().collapse(t, 12) }")
        p.wait_for_timeout(100)
        p.key(keys)
        p.wait("CSS.highlights.has('reading')")
        equal("reading starts", p.js(now), start)
        p.key("Control+Shift+Space")
        equal("pause", [p.inner_text("#pause"), p.js("audio.state")], ["Resume", "suspended"])
        p.key("Control+Shift+Space")
        equal("resume", p.js("audio.state"), "running")
        p.key("Alt+ArrowDown")
        equal("Alt+Down: next sentence", p.js(now), "Three here.")
        p.key("Alt+ArrowUp")
        p.key("Alt+ArrowUp")
        equal("Alt+Up: previous sentence", p.js(now), "One here.")
        p.fake.spoken.clear()
        p.key("Control+Period")
        equal("Ctrl+. stops reading", p.js("reading"), None)
        equal("cursor is left at that sentence", p.js("getSelection().anchorOffset"), 0)
    p.key("Control+1")
    p.wait("reading === null")
    check("one sentence reads to its end and stops", p.inner_text("#pause") == "Pause" and p.is_disabled("#next"))

    rate = lambda: float(p.input_value("#rate"))
    p.key("Control+Shift+Period")
    equal("faster", rate(), 1.1)
    p.key("Control+Shift+Comma")
    p.key("Control+Shift+Comma")
    equal("slower", rate(), 0.9)

    p.new_doc()
    p.keyboard.type("A line")
    for n in (1, 2, 3):
        p.key(f"Control+Alt+{n}")
        equal(f"heading {n}", p.blocks()[0]["style"], f"h{n}")
    p.key("Control+Alt+t")
    equal("title", p.blocks()[0]["style"], "title")
    p.key("Control+Alt+0")
    equal("normal", p.blocks()[0]["style"], "p")
    for key, align in (("e", "center"), ("r", "right"), ("j", "justify"), ("l", None)):
        p.key("Control+Shift+" + key)
        equal(f"align {align or 'left'}", p.blocks()[0].get("align"), align)

    p.keyboard.type(" more")
    p.key("Control+s")
    p.wait("changes === savedChanges", timeout=0.6)
    check("Ctrl+S saves at once", True)
    p.key("Control+Shift+s")
    p.wait("$('#message span').textContent.startsWith('Saved as')")
    check("Ctrl+Shift+S saves as Word", True)
    with p.expect_file_chooser(timeout=3000):
        p.key("Control+o")
    check("Ctrl+O opens a Word file", True)
    p.js("() => { window.printed = 0; window.print = () => { window.printed++ } }")
    p.key("Control+p")
    equal("Ctrl+P prints", p.js("window.printed"), 1)
    p.key("Control+Comma")
    equal("Ctrl+, opens Settings", p.js("document.activeElement.id"), "tab-settings")
    p.click("#tab-file")
    p.click("#page")
    p.key("Control+Slash")
    check("Ctrl+/ shows the list", p.js("""(() => { const a = $('#shortcuts-section h2').getBoundingClientRect(), b = $('#panel-settings').getBoundingClientRect();
        return !$('#panel-settings').hidden && a.top >= b.top - 1 && a.bottom <= b.bottom; })()"""))
    for want in ("light", "dark", "auto"):
        p.key("Control+Shift+D")
        equal("theme cycles to " + want, p.input_value("#theme"), want)

    p.click("#tab-file")
    p.click("#new")
    for keys in ("Control+Comma", "Control+d", "Control+2"):
        p.key(keys)
    equal("nothing fires behind a dialog", p.js("[$('#panel-settings').hidden, Boolean(recording || starting), reading]"), [True, False, None])
    p.key("Escape")
    check("Esc closes the dialog", not p.is_visible("#ask"))

    p.click("#page")
    theme = p.input_value("#theme")
    taken = p.press_event(key="D", code="KeyD", ctrlKey=True, shiftKey=True, repeat=True)
    equal("a held key does not repeat", [taken, p.input_value("#theme")], [True, theme])
    p.key("Control+Alt+0")
    check("AltGr with Ctrl+Alt types (₺)", not p.press_event(key="₺", code="KeyT", ctrlKey=True, altKey=True))
    check("AltGr types", not p.press_event(key="t", code="KeyT", ctrlKey=True, altKey=True, modifierAltGraph=True))
    check("AltGr+digit types", not p.press_event(key="}", code="Digit0", ctrlKey=True, altKey=True))
    equal("the style is unchanged", p.blocks()[0]["style"], "p")
    check("Alt+arrows are left alone when not reading", not p.press_event(key="ArrowUp", code="ArrowUp", altKey=True))
    check("plain keys type", not p.press_event(key="d", code="KeyD"))
    p.close()


def test_shortcuts_on_a_mac(open_page):
    p = open_page(mac=True)
    equal("Mac tooltip", p.get_attribute("#dictate", "title"), "Start or stop dictating (⌃Space, ⌘Space, ⌘D)")
    check("Mac list", "⌘⌥T" in p.inner_text("#shortcuts") and "⌥↑" in p.inner_text("#shortcuts") and "Ctrl" not in p.inner_text("#shortcuts"))
    p.new_doc()
    for keys in ("Control+Space", "Meta+Space", "Meta+d"):
        p.key(keys)
        p.wait("Boolean(recording)")
        p.key(keys)
        p.wait("!recording && pending === 0")
        check("Mac " + keys, True)
    check("Control+D is left to the Mac", not p.press_event(key="d", code="KeyD", ctrlKey=True))
    check("⌘⌥T works although ⌥ changes the letter", p.press_event(key="†", code="KeyT", metaKey=True, altKey=True))
    equal("title", p.blocks()[0]["style"], "title")
    check("⌥ alone types", not p.press_event(key="†", code="KeyT", altKey=True))
    p.close()


def test_models(open_page):
    p = open_page()
    p.click("#tab-voice")
    p.select_option("#model", "cohere-transcribe-2.0")
    p.click("#models")
    check("Models… opens Settings", p.is_visible("#models-section"))
    text = p.inner_text("#models-section")
    for part in ("Cohere Transcribe 2", "2.4 GB", "886 MB", "Small judge", "Needs 8 GB of memory", "Writes down what you say", "Checks spoken commands"):
        check("model list shows " + part, part in text, text)
    equal("disk space", p.inner_text("#disk"), "Disk space used by AI models: 4.3 GB")
    row = lambda id: f'.models li[data-id="{id}"]'

    p.click(row("cohere-transcribe-2.0") + " >> text=Delete")
    check("confirmation says the space freed", "frees 2.4 GB" in p.inner_text("#ask"), p.inner_text("#ask"))
    p.click("#ask >> text=Cancel")
    equal("Cancel keeps the model", p.fake.deleted, [])
    p.click(row("cohere-transcribe-2.0") + " >> text=Delete")
    p.click("#ask >> text=OK")
    p.wait("!engines.models[0].downloaded")
    equal("Delete removes it", p.fake.deleted, ["cohere-transcribe-2.0"])
    equal("another downloaded model is selected", p.input_value("#model"), "whisper-large-v3-turbo")
    equal("disk space after", p.inner_text("#disk"), "Disk space used by AI models: 2.0 GB")

    p.click(row("whisper-small") + " >> text=Download")
    check("a download says who sees the IP address", "huggingface.co" in p.inner_text("#ask") and "IP address" in p.inner_text("#ask"))
    equal("and waits for the answer", p.fake.downloaded, [])
    p.click("#ask >> text=OK")
    p.wait(f"""Boolean(document.querySelector('{row("whisper-small")} progress'))""")
    check("download shows progress", "25 %" in p.inner_text(row("whisper-small")))
    p.fake.models[2]["progress"] = p.fake.models[2]["bytes"] // 2
    p.wait(f"""document.querySelector('{row("whisper-small")}').textContent.includes('50 %')""")
    check("progress is polled", True)
    p.click(row("whisper-small") + " >> text=Cancel")
    p.wait(f"""document.querySelector('{row("whisper-small")}').textContent.includes('Download')""")
    equal("Cancel a download", p.fake.deleted[-1], "whisper-small")

    p.fake.command_models[1].update(downloaded=True)
    p.js("refreshEngines()")
    p.wait("$('#smart').options.length === 3")
    p.select_option("#smart", "judge-big")
    p.click(row("judge-big") + " >> text=Delete")
    p.click("#ask >> text=OK")
    p.wait("$('#smart').options.length === 2")
    equal("Smart check falls back after delete", p.input_value("#smart"), "judge-small")

    p.key("Control+d")
    p.wait("Boolean(recording)")
    check("no delete while dictating", p.is_disabled(row("judge-small") + " >> button"))
    p.key("Control+d")
    p.wait("!recording && pending === 0")
    check("delete again afterwards", p.is_enabled(row("judge-small") + " >> button"))
    p.fake.hold = True
    p.js("send([new Float32Array(1600)], 16000, 'en'), refreshModelTables()")
    check("no delete while words are on the way", p.is_disabled(row("judge-small") + " >> button"))
    p.wait_for_timeout(200)
    p.fake.held.pop().fulfill(json={"text": ""})
    p.wait("pending === 0")

    for m in p.fake.models:
        m["downloaded"] = False
    p.js("refreshEngines()")
    p.wait("engines.models.every(m => !m.downloaded)")
    check("with no model left one is still selected", p.input_value("#model") != "")
    p.click("#dictate")
    p.wait("$('#message span').textContent === 'Download the speech model first.'")
    check("dictating without a model leads to Settings", p.is_visible("#models-section"))
    p.close()


def test_spoken_commands(open_page):
    p = open_page()
    p.new_doc()
    p.say("He said,")
    q = p.fake.queries[-1]
    equal("query", [q["commands"], q["smart"], q["quote"]], ["1", "judge-small", "0"])
    p.say("“")
    p.say("it was a nightmare")
    equal("quote=1 while a quotation is open", p.fake.queries[-1]["quote"], "1")
    p.say(",", "and more", "”", ".")
    equal("punctuation and quotes attach", p.texts(), ["He said, “it was a nightmare, and more”."])
    p.say("Next (")
    equal("quote=0 once closed", p.fake.queries[-1]["quote"], "0")
    p.say("aside")
    p.say(")")
    equal("no space after an opening bracket", p.texts()[0][-13:], " Next (aside)")

    p.new_doc()
    p.say("First line\nsecond line\u2029New paragraph.\u2029“Open", "word”")
    equal("line and paragraph breaks", p.texts(), ["First line\nsecond line", "New paragraph.", "“Open word”"])
    p.say("\u2029")
    p.say("After.")
    equal("a passage that is only a break", p.texts()[3:], ["After."])
    p.say("\n")
    p.say("Below.")
    equal("no space after a line break", p.texts()[-1], "After.\nBelow.")

    p.new_doc()
    p.keyboard.type("Typed ")
    p.say(", then")
    equal("punctuation removes the space before it", p.texts(), ["Typed, then"])
    p.say({"action": "undo"})
    equal("undo restores that space too", p.texts(), ["Typed "])

    p.new_doc()
    p.keyboard.type("Keep this.")
    p.say("One two.")
    p.say("Three\u2029four\nfive.")
    p.say({"action": "undo"})
    equal("scratch that removes exactly the last passage", p.texts(), ["Keep this. One two."])
    p.say({"action": "undo"})
    equal("and again the one before", p.texts(), ["Keep this."])
    p.say({"action": "undo"})
    check("nothing left to take back is said", "no dictated words" in p.message(), p.message())
    equal("text untouched", p.texts(), ["Keep this."])

    p.new_doc()
    p.say("Dictated.")
    p.keyboard.type(" typed since")
    p.say({"action": "undo"})
    equal("no undo after an edit", p.texts(), ["Dictated. typed since"])
    check("she is told why", "changed" in p.message(), p.message())

    p.new_doc()
    p.keyboard.type("typed first ")
    p.say("then dictated")
    p.say({"action": "undo"})
    equal("undo leaves typing alone", p.texts(), ["typed first "])
    p.say("again")
    p.key("Control+z")
    check("⌘Z still works after dictation", "again" not in p.texts()[0], p.texts())

    p.say({"text": "kept words", "warning": "Smart check is not working."})
    check("warning shown, text kept", p.message() == "Smart check is not working." and "kept words" in p.texts()[0], p.message())

    p.click("#tab-settings")
    check("help list", all(w in p.inner_text("#command-help") for w in ("begin quote", "scratch that", "tırnak aç", "bunu sil")))
    p.select_option("#smart", "off")
    p.say("x")
    equal("Smart check off", p.fake.queries[-1]["smart"], "")
    p.uncheck("#commands")
    p.say("new paragraph")
    equal("commands off", [p.fake.queries[-1]["commands"], p.fake.queries[-1]["smart"]], ["0", ""])
    check("then the words are inserted literally", p.texts()[-1].endswith("new paragraph"), p.texts())
    p.reload()
    p.wait("doc && doc.id")
    equal("both settings remembered", [p.is_checked("#commands"), p.input_value("#smart")], [False, "off"])
    p.fake.judge = {"available": False, "reason": "vocalink-judge is missing"}
    p.js("refreshEngines()")
    p.wait("$('#judge-note').textContent.includes('missing')")
    check("says when Smart check is unavailable", p.is_disabled("#smart"))
    p.close()


def test_read_aloud_and_dictation(open_page):
    p = open_page()
    p.new_doc()
    p.keyboard.type("Read me. And me.")
    p.click("#tab-voice")
    p.fake.spoken.clear()
    p.click('[data-read="paragraph"]')
    p.wait("reading === null && !$('#pause').disabled === false", timeout=20)
    p.wait("reading === null", timeout=20)
    equal("read a paragraph to its end", p.fake.spoken, ["Read me.", "And me."])

    p.new_doc()
    p.fake.replies = ["Heard you."] * 20
    p.click("#dictate")
    p.wait("recording && $('#level i').style.width !== '0%' && parseFloat($('#level i').style.width) > 5", timeout=10)
    check("the level meter moves", True)
    p.wait("editor.textContent.includes('Heard you.')", timeout=20)
    p.click("#dictate")
    p.wait("pending === 0")
    check("dictation with a microphone writes text", p.texts()[0].startswith("Heard you."), p.texts())

    p.new_doc()
    p.fake.hold = True
    p.js("send([new Float32Array(1600)], 16000, 'en')")
    p.wait_for_timeout(200)
    p.click("#quit")
    p.wait_for_timeout(300)
    check("quitting waits for passages", "has stopped" not in p.inner_text("body"))
    p.context.route("**/api/quit", lambda r: r.fulfill(json={}))
    p.fake.held.pop().fulfill(json={"text": "Last words."})
    p.wait("document.body.textContent.startsWith('VocalInk has stopped')")
    check("then quits", True)
    p.close()


def saved_texts(p):
    """What the server holds for the open document."""
    p.saved()
    blocks = p.js("async () => (await (await api('/api/docs/' + doc.id)).json()).blocks")
    return ["".join(r["text"] for r in b["runs"]) for b in blocks]


def test_brackets_and_silent_passages(open_page):
    p = open_page()
    p.new_doc()
    p.say("He left.", "(as I had told him)", "[sic]", "parantez")
    equal("bracketed passages are written", p.texts(), ["He left. (as I had told him) [sic] parantez"])
    p.say({"action": "undo"}, "", "", {"action": "undo"})
    equal("scratch that after a silent passage removes nothing", p.texts(), ["He left. (as I had told him) [sic]"])
    check("and says so", "nothing was removed" in p.message(), p.message())
    p.say({"action": "undo"})
    equal("said again it removes the words before", p.texts(), ["He left. (as I had told him)"])
    p.close()


def test_scratch_that_keeps_the_place(open_page):
    p = open_page()
    p.new_doc()
    p.keyboard.type("First.")
    p.keyboard.press("Enter")
    p.keyboard.type("Middle.")
    p.keyboard.press("Enter")
    p.keyboard.type("Last.")
    p.key("ArrowUp")
    p.key("End")
    # A browser whose Undo does not give the page back, so the fallback runs.
    p.js("""() => { const real = document.execCommand.bind(document);
        document.execCommand = (c, ...a) => c !== 'undo' && c !== 'redo' && real(c, ...a); }""")
    p.say("Wrong words.")
    p.say({"action": "undo"})
    equal("the fallback removes the passage", p.texts(), ["First.", "Middle.", "Last."])
    p.say("Right words.")
    equal("the next words go where the removed ones were", p.texts(), ["First.", "Middle. Right words.", "Last."])
    p.say("One.", "Two.", {"action": "undo"}, {"action": "undo"}, "Three.")
    equal("also twice in a row", p.texts(), ["First.", "Middle. Right words. Three.", "Last."])
    p.close()


def test_final_line_break(open_page):
    p = open_page()
    for name, make in (("dictated", lambda: p.say("One.\n")),
                       ("typed", lambda: (p.keyboard.type("One."), p.key("Shift+Enter")))):
        p.new_doc()
        make()
        equal(f"{name} line break is saved once", saved_texts(p), ["One.\n"])
        p.reload()
        p.wait("doc && doc.id")
        equal(f"{name}: still once after reload", p.texts(), ["One.\n"])
        check(f"{name}: the empty line shows", p.js("editor.firstChild.lastChild.nodeName") == "BR", p.js("editor.innerHTML"))
        p.say("Two.")
        equal(f"{name}: words go on the new line, without clicking", p.texts(), ["One.\nTwo."])
    p.new_doc()
    p.say("A.\n", "B.")
    p.key("Shift+Enter")
    p.key("Shift+Enter")
    equal("two final breaks stay two", saved_texts(p), ["A.\nB.\n\n"])
    # The shape other engines give: <br> elements.
    p.js("editor.innerHTML = '<p>Typed.<br><br></p>'")
    equal("a break written as <br> is one", p.texts(), ["Typed.\n"])
    p.close()


def test_quote_across_paragraphs(open_page):
    p = open_page()
    p.new_doc()
    p.say("“First paragraph.", "\u2029", "more")
    equal("a quotation stays open in the next paragraph", p.fake.queries[-1]["quote"], "1")
    p.say("”", "\u2029", "after")
    equal("until it is closed", p.fake.queries[-1]["quote"], "0")
    p.close()


def test_dash(open_page):
    p = open_page()
    p.new_doc()
    p.say("word —", "next", "and", "—", "then")
    equal("a dash attaches on both sides", p.texts(), ["word —next and—then"])
    p.new_doc()
    p.keyboard.type("typed ")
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
        p.new_doc()
        p.say(*said)
        equal(f"{said[0]!r} then {said[1]!r}", p.texts(), [want])
    p.new_doc()
    p.say("home.", ",")
    p.say({"action": "undo"})
    equal("scratch that gives the old mark back", p.texts(), ["home."])
    p.new_doc()
    p.keyboard.type("typed.")
    p.say(",")
    equal("a mark she typed is left alone", p.texts(), ["typed.,"])
    p.close()


def test_model_while_recording(open_page):
    p = open_page()
    p.new_doc()
    p.click("#tab-voice")
    p.select_option("#lang", "tr")
    p.click("#dictate")
    p.wait("Boolean(recording)")
    p.select_option("#lang", "en")
    equal("the other language picks its own model", p.input_value("#model"), "cohere-transcribe-2.0")
    before = len(p.fake.queries)
    end = time.time() + 15
    while len(p.fake.queries) == before and time.time() < end:
        p.wait_for_timeout(50)
    q = p.fake.queries[-1]
    equal("the old language keeps a model that knows it", [q["lang"], q["model"]], ["tr", "whisper-large-v3-turbo"])
    p.click("#dictate")
    p.wait("pending === 0")
    p.close()


def test_text_size_undo(open_page):
    p = open_page()
    p.new_doc()
    p.keyboard.type("big word")
    for _ in range(4):
        p.keyboard.press("Shift+ArrowLeft")
    p.click("#tab-style")
    p.select_option("#selsize", "18")
    for keys in ["Control+z"] * 4 + ["Control+Shift+z"] * 4:
        p.key(keys)
        check(f"no size-7 text after {keys}", p.js("!editor.querySelector('font[size]')"), p.js("editor.innerHTML"))
    equal("the words are intact", p.texts(), ["big word"])
    p.close()


def test_settings_on_a_laptop(open_page):
    p = open_page()
    p.set_viewport_size({"width": 1280, "height": 800})
    # As many models as the program really offers.
    p.fake.models += [model(f"extra-{i}", name, 1_000_000_000) for i, name in enumerate(
        ("Qwen3-ASR 1.7B", "Cohere Transcribe 2 (English only)", "Whisper small (light, less accurate)"))]
    p.fake.command_models.append(model("judge-third", "Third judge", 3_000_000_000))
    p.js("refreshEngines()")
    p.click("#tab-settings")
    p.wait("document.querySelectorAll('.models li').length === 9")
    check("the panel is capped", p.js("$('#panel-settings').offsetHeight") <= 360, p.js("$('#panel-settings').offsetHeight"))
    hidden = p.js("""(() => { const box = $('#panel-settings').getBoundingClientRect();
        return [...document.querySelectorAll('.models li button')].filter(b => { const r = b.getBoundingClientRect();
            return r.bottom > box.bottom || r.top < box.top; }).map(b => b.closest('li').dataset.id); })()""")
    equal("every Download and Delete shows without scrolling", hidden, [])
    SCREENS.mkdir(exist_ok=True)
    p.screenshot(path=SCREENS / "laptop-settings.png")
    p.reload()
    p.wait("doc && doc.id")
    check("the app does not open on Settings", p.is_visible("#panel-file") and not p.is_visible("#panel-settings"))
    p.evaluate("localStorage.setItem('vocalink.tab', 'settings')")
    p.reload()
    p.wait("doc && doc.id")
    check("even if it was remembered before", not p.is_visible("#panel-settings"))
    p.close()


def test_turkish_keyboard(open_page):
    p = open_page(mac=True)
    p.new_doc()
    check("⌘⇧7 printing / is ⌘/", p.press_event(key="/", code="Digit7", metaKey=True, shiftKey=True))
    check("and shows the shortcuts", p.is_visible("#panel-settings"))
    rate = lambda: float(p.input_value("#rate"))
    for key, code, want in ((";", "Backslash", 0.9), (":", "Slash", 1.0), ("<", "Comma", 0.9), (">", "Period", 1.0)):
        p.press_event(key=key, code=code, metaKey=True, shiftKey=True)
        equal(f"⌘⇧ with {key}", rate(), want)
    p.close()


def main():
    if not BINARY.exists():
        raise SystemExit(f"FAIL build first: {BINARY} is missing")
    names = [a for a in sys.argv[1:] if "/" not in a]
    tests = [f for n, f in globals().items() if n.startswith("test_") and (not names or n[5:] in names)]
    # "2/3": the second of three equal parts, so that parts can run side by side.
    for part in [a for a in sys.argv[1:] if "/" in a]:
        i, n = map(int, part.split("/"))
        tests = tests[i - 1::n]
    tmp = Path(tempfile.mkdtemp(prefix="vocalink-ui-"))
    server, port = start_server(tmp)
    key = (tmp / "data" / "session").read_text()
    try:
        (tmp / "mic.wav").write_bytes(speech_like())
        with sync_playwright() as pw:
            browser = pw.chromium.launch(args=[
                "--use-fake-device-for-media-stream", "--use-fake-ui-for-media-stream",
                f"--use-file-for-fake-audio-capture={tmp / 'mic.wav'}", "--autoplay-policy=no-user-gesture-required"])
            for test in tests:
                print("--", test.__name__[5:], flush=True)
                opened = []

                def open_page(**options):
                    opened.append(Page(browser, f"http://localhost:{port}/?k={key}", **options))
                    return opened[-1]

                try:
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
