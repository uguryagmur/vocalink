#!/usr/bin/env python3
"""Browser tests of the page. Needs Python Playwright (with Chromium) and a built
target/release/vocalink:  python tests/ui/run.py [name...] [part/parts]

It starts its own server with temporary folders. Documents, files and settings
are the real ones; only what needs models or the internet is answered here, and
the voice modules are stand-ins (tests/ui/voice.py tests the real ones)."""

import json, os, shutil, socket, struct, subprocess, sys, tempfile, time, traceback, urllib.request
from pathlib import Path

from playwright.sync_api import Error as PlaywrightError, sync_playwright

sys.path.insert(0, str(Path(__file__).resolve().parent))
import session  # noqa: E402

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
BINARY = ROOT / "target" / "release" / "vocalink"
SCREENS = HERE / "screens"
# "webkit" is the engine of the app's window on a Mac and on Linux.
ENGINE = os.environ.get("VOCALINK_BROWSER") or "chromium"
# Milliseconds by which every answer of the server comes later: a slow disk, to
# find tests that only pass on a fast computer.
DELAY = int(os.environ.get("VOCALINK_DELAY") or 0)
failed = []


def check(name, ok, extra=""):
    print(("PASS " if ok else "FAIL ") + name + ("" if ok else f"  [{extra}]"), flush=True)
    if not ok:
        failed.append(name)


def equal(name, got, want):
    check(name, got == want, f"got {got!r}, wanted {want!r}")


# ------------------------------------------------------------------ browser

def launch(pw, microphone=None):
    """The browser of every suite. `microphone`: a sound file that speaks into it."""
    args = []
    if microphone and ENGINE == "chromium":
        args = ["--use-fake-device-for-media-stream", "--use-fake-ui-for-media-stream",
                f"--use-file-for-fake-audio-capture={microphone}", "--autoplay-policy=no-user-gesture-required"]
    return getattr(pw, ENGINE).launch(args=args)


def grant(context, *permissions):
    """Only Chromium knows these permissions, and asks for them."""
    if ENGINE == "chromium":
        context.grant_permissions(list(permissions))


def copied(p):
    """The text on the clipboard; other engines let nobody read it, but paste it."""
    if ENGINE == "chromium":
        return p.js("navigator.clipboard.readText()")
    p.js("() => { const field = document.createElement('textarea'); field.id = 'pasted'; document.body.append(field); field.focus(); }")
    p.key("Control+v")
    return p.js("() => { const field = document.querySelector('#pasted'); field.remove(); return field.value; }")


def chromium_only(why):
    """Marks a test that no other engine can run."""
    def mark(test):
        test.chromium_only = why
        return test
    return mark


def can_run(tests):
    """Those of `tests` this engine can run; says which are left out, and why."""
    for test in tests:
        why = getattr(test, "chromium_only", None)
        if why and ENGINE != "chromium":
            print(f"SKIPPED {Path(sys.argv[0]).name} {test.__name__[5:]} in {ENGINE}: {why}", flush=True)
        else:
            yield test


# ------------------------------------------------------------------ server

def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def start_server(tmp, port=None):
    """On `port`, or on a free one."""
    # No dialog of the computer's may open on the screen of whoever runs this.
    env = {k: v for k, v in os.environ.items() if k not in ("DISPLAY", "WAYLAND_DISPLAY")}
    # Nor may a test write into their Downloads.
    env["HOME"] = str(tmp)
    again = port
    for _ in range(5):
        # Another program may take the port in between: then it says so and ends.
        port = again or free_port()
        with open(tmp / "server.log", "w") as log:
            server = subprocess.Popen(
                [BINARY, "--port", str(port), "--data", tmp / "data", "--models", tmp / "models", "--no-open"],
                stdout=log, stderr=subprocess.STDOUT, env=env)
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


def address(port):
    """Where the program is opened: not under `localhost`, which it sends away."""
    return f"http://127.0.0.1:{port}"


def reset_prefs(port, key):
    """What the page remembers is the server's: nothing is left for the next test."""
    def ask(data=None):
        request = urllib.request.Request(
            address(port) + "/api/prefs", data and json.dumps(data).encode(),
            {**session.headers(key), "content-type": "application/json"},
            method="PATCH" if data else "GET")
        direct = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        with direct.open(request, timeout=10) as answer:
            return json.load(answer)

    kept = ask()["prefs"]
    if kept:
        ask(dict.fromkeys(kept))


# ------------------------------------------------------------------ fakes

def model(id, name, bytes, downloaded=False, error_rate=4.0, fit="good", note=""):
    return {"id": id, "name": name, "bytes": bytes, "memory": bytes + 500_000_000, "licence": "MIT", "names": True,
            "note": note, "error_rate": error_rate, "fit": fit, "downloaded": downloaded, "partial": 0, "progress": None, "error": None}


# Stand-ins for ui/js/voice: they only report what the page shows.
VOICE = {
    "dictation": """export function createDictation(app) {
      const d = window.voice = { on: false, started: 0, stopped: 0, hold: false,
        say: (detail) => app.emit("dictation", detail),
        async start() { d.on = true; d.started++; app.emit("dictation", { state: "listening", level: 0.5 }); },
        async stop() { d.on = false; d.stopped++; app.emit("dictation", { state: d.hold ? "thinking" : "idle" }); },
        toggle() { return d.on ? d.stop() : d.start(); },
        // Words are still on their way while `hold` is set.
        pending: () => d.hold,
        async finished() { return true; } };
      return d; }""",
    "reading": """export function createReading(app) {
      const r = window.reader = { on: false, paused: false, calls: [],
        tell() { app.emit("reading", { on: r.on, paused: r.paused }); },
        start(scope) { r.calls.push("start " + scope); r.on = true; r.paused = false; r.tell(); },
        pause() { r.paused = !r.paused; r.calls.push("pause"); r.tell(); },
        skip(by) { r.calls.push("skip " + by); },
        stop() { r.on = false; r.calls.push("stop"); r.tell(); } };
      return r; }""",
    "assistant": "export const createAssistant = () => ({ model: '', write: async () => '' });",
}


class Fake:
    """What needs a model or the internet, answered in the test."""

    def __init__(self):
        self.speech = [model("speech-best", "Best speech", 2_400_000_000, error_rate=3.3),
                       model("speech-light", "Light speech", 500_000_000, error_rate=6.0, note="Quick")]
        self.assistant = [model("helper-small", "Small helper", 1_500_000_000, error_rate=None)]
        self.downloaded, self.deleted = [], []
        self.recommended = "helper-small"
        self.others = []
        self.voice = True

    def all(self):
        return self.speech + self.assistant

    def attach(self, context):
        context.route("**/api/engines?*", lambda r: r.fulfill(json={
            "speech": self.speech, "assistant": self.assistant,
            "recommended": {"speech": "speech-best", "assistant": self.recommended}, "others": self.others,
            "apple": {"available": False, "reason": "needs a Mac"}, "helper": {"available": True, "reason": None}, "hidden": 3}))
        context.route("**/api/models/*", self.model_route)
        context.route("**/api/voices?*", lambda r: r.fulfill(json=[{"name": "Test voice"}]))
        context.route("**/js/voice/*.js", self.voice_route)

    def voice_route(self, route):
        name = route.request.url.rsplit("/", 1)[1][:-3]
        if self.voice and name in VOICE:
            route.fulfill(body=VOICE[name], content_type="text/javascript")
        else:
            route.fulfill(status=404)

    def model_route(self, route):
        id, _, query = route.request.url.rsplit("/", 1)[1].partition("?")
        m = next(m for m in self.all() if m["id"] == id)
        if route.request.method == "DELETE":
            self.deleted.append(id)
            m.update(downloaded=False, partial=0, progress=None, error=None)
        else:
            self.downloaded.append((id, query))
            m.update(progress=m["bytes"] // 4)
        route.fulfill(json={})


# ------------------------------------------------------------------ page helpers

WRITE = {"x-vocalink": "1"}
# Set by main(): where the server keeps its data, and its port.
server_dir = server_port = None


# Counts what the page has asked for and not yet read, for Page.answered().
COUNTED = """{
    const real = window.fetch;
    window.unanswered = 0;
    const counted = async (work) => { window.unanswered++; try { return await work(); } finally { window.unanswered--; } };
    window.fetch = (...x) => counted(async () => {
        if (DELAY) await new Promise((done) => setTimeout(done, DELAY));
        return real(...x);
    });
    for (const kind of ["json", "text", "blob", "arrayBuffer"]) {
        const read = Response.prototype[kind];
        Response.prototype[kind] = function () { return counted(() => read.call(this)); };
    }
}""".replace("DELAY", str(DELAY))


class Page:
    def __init__(self, browser, url, mac=False, setup=False, voice=True, width=1280, height=860, **options):
        self.fake = Fake()
        self.fake.voice = voice
        self.context = browser.new_context(viewport={"width": width, "height": height}, **options)
        session.sign_in(self.context, url)
        self.context.add_init_script("""window.violations = [];
            addEventListener('securitypolicyviolation', (e) => violations.push(e.violatedDirective + ' ' + e.blockedURI));""")
        if mac:
            self.context.add_init_script("Object.defineProperty(navigator, 'platform', {get: () => 'MacIntel'})")
        self.fake.attach(self.context)
        self.context.add_init_script(COUNTED)
        self.url = url
        self.base = url.split("/?")[0]
        self.errors, self.requests = [], []
        self.context.on("request", lambda r: self.requests.append(r.url))
        # The settings are the server's and outlive a test.
        self.context.request.get(url)
        self.context.request.patch(self.base + "/api/settings", headers=WRITE,
                                   data={"setup_done": not setup, "network": False, "language": "" if setup else "en"})
        self.pg = self.context.new_page()
        self.watch(self.pg)
        self.pg.goto(url)
        self.ready()

    def watch(self, pg):
        pg.on("pageerror", lambda e: self.errors.append(str(e)))
        # Refusals the page asks about (offline, conflict) show up as failed loads.
        pg.on("console", lambda m: m.type == "error" and "Failed to load resource" not in m.text and self.errors.append(m.text))
        pg.on("response", lambda r: r.status >= 500 and self.errors.append(f"{r.status} {r.url}"))

    def __getattr__(self, name):
        return getattr(self.pg, name)

    def js(self, expr, arg=None):
        return self.pg.evaluate(expr, arg)

    def wait(self, expr, timeout=10, pg=None):
        pg = pg or self.pg
        end = time.time() + timeout
        while not pg.evaluate(expr):
            if time.time() > end:
                raise TimeoutError(expr)
            pg.wait_for_timeout(50)

    def ready(self):
        self.wait("Boolean(document.body.dataset.ready)")

    def reload(self):
        self.pg.reload()
        self.ready()

    def answered(self, timeout=3):
        """Waits until the page has its answers from the server: how long that
        takes depends on the disk. Some tests hold an answer back, so it goes on."""
        end = time.time() + timeout
        try:
            while self.pg.evaluate("window.unanswered") and time.time() < end:
                self.pg.wait_for_timeout(20)
        except PlaywrightError:
            pass  # The page is being loaded again, or is closed.

    def key(self, combo, wait=80):
        self.pg.keyboard.press(combo)
        self.pg.wait_for_timeout(wait)
        self.answered()

    def click(self, selector, **options):
        self.pg.click(selector, **options)
        self.answered()

    def type(self, text):
        self.pg.keyboard.type(text)
        self.pg.wait_for_timeout(50)

    def doc(self):
        return self.js("app.docs.current")

    def new_doc(self, text="", mode="rich", title="Test"):
        """A fresh document with the cursor in it."""
        self.js("([title, mode]) => app.docs.create({ title, mode })", [title, mode])
        self.js("app.editor.focus()")
        if text:
            self.type(text)
        return self.doc()["id"]

    def texts(self):
        return self.js("app.editor.blocks().map(b => b.runs.map(r => r.text).join(''))")

    def blocks(self):
        return self.js("app.editor.blocks()")

    def saved(self):
        self.wait("app.docs.stored")

    def stored(self, id=None):
        """What the server holds."""
        self.saved()
        id = id or self.doc()["id"]
        doc = self.context.request.get(f"{self.base}/api/docs/{id}").json()
        return ["".join(r["text"] for r in b["runs"]) for b in doc["blocks"]]

    def listed(self):
        return [d["id"] for d in self.context.request.get(self.base + "/api/docs").json()]

    def tabs(self):
        return self.pg.locator("#tabs .tab .name").all_inner_texts()

    def toasts(self):
        return " | ".join(self.pg.locator(".toast > span").all_inner_texts())

    def dialog(self):
        return self.pg.inner_text("dialog[open] >> nth=-1")

    def button(self, name):
        self.pg.locator("dialog[open]").last.get_by_role("button", name=name, exact=True).click()
        self.pg.wait_for_timeout(150)
        self.answered()

    def no_dialog(self):
        return self.pg.locator("dialog[open]").count() == 0

    def open_outside(self, path):
        """As a file opened from the Finder: a second start hands it over."""
        there = f"app.docs.current?.home.path?.endsWith('{path.name}')"
        for last in (False, True):
            subprocess.run([BINARY, "--data", server_dir / "data", "--models", server_dir / "models", "--port", str(server_port), "--no-open", path],
                           capture_output=True, timeout=20, check=True)
            try:
                return self.wait(there, timeout=12)
            except TimeoutError:
                # The page of the test before, still closing, may have fetched it.
                if last:
                    raise

    def shot(self, name):
        SCREENS.mkdir(exist_ok=True)
        self.pg.wait_for_timeout(350)
        self.pg.screenshot(path=SCREENS / f"{name}.png")

    def press_event(self, **event):
        """A key event the keyboard cannot produce here; true if the page took it."""
        return self.js("""(init) => !document.activeElement.dispatchEvent(
            new KeyboardEvent('keydown', {bubbles: true, cancelable: true, ...init}))""", event)

    def close(self):
        check("no script errors", not self.errors, self.errors)
        if not self.pg.is_closed():
            equal("no policy violations", self.js("violations"), [])
        outside = [u for u in self.requests if not u.startswith((self.base + "/", "data:", "blob:"))]
        equal("nothing is asked outside this computer", outside, [])
        self.context.close()


# ------------------------------------------------------------------ tests

def test_first_run(open_page):
    p = open_page(setup=True)
    p.wait("Boolean(document.querySelector('dialog.setup[open]'))")
    p.key("Escape")
    check("Esc does not end the first run", p.is_visible("dialog.setup"))
    p.fill(".setup input[type=search]", "turk")
    equal("languages are searched by both names", p.locator(".languages button").all_inner_texts(), ["Türkçe\nTurkish"])
    p.fill(".setup input[type=search]", "arab")
    equal("right-to-left languages are written their way", p.get_attribute(".languages button span", "dir"), "rtl")
    p.fill(".setup input[type=search]", "")
    p.shot("setup-1-language")
    p.click('.languages [data-lang="tr"]')
    p.button("Continue")
    p.wait("document.querySelector('dialog[open]').innerText.includes('Your computer:')")
    text = p.dialog()
    for part in ("Your computer:", "Best speech", "Recommended", "2.4 GB download", "Needs 2.9 GB of memory", "About 97 of 100 words right",
                 "huggingface.co and its download servers", "IP address", "More choices", "Small helper"):
        check("step 2 shows " + part, part in text, text)
    check("no Apple dictation where there is none", "Apple" not in text)
    p.shot("setup-2-models")
    p.button("Download (3.9 GB)")
    check("downloading asks and names who sees the address", "huggingface.co and its download servers" in p.dialog() and "IP address" in p.dialog(), p.dialog())
    equal("nothing starts before the answer", p.fake.downloaded, [])
    p.button("Just this once")
    equal("once=1 for each model", p.fake.downloaded, [("speech-best", "once=1"), ("helper-small", "once=1")])
    equal("the network stays off", p.js("app.settings.network"), False)
    p.wait("document.querySelectorAll('.setup progress').length === 2")
    p.shot("setup-3-download")
    check("progress in percent", "25 %" in p.dialog(), p.dialog())
    p.fake.speech[0].update(progress=None, error="The download stopped.", partial=600_000_000)
    p.wait("document.querySelector('dialog.setup').textContent.includes('The download stopped.')")
    p.click(".setup .model button:text-is('Delete')")
    check("deleting half a download says the space freed", "frees 600 MB" in p.dialog(), p.dialog())
    p.click("dialog[open] button.danger:text-is('Delete')")
    p.wait("!document.querySelector('dialog.setup').textContent.includes('The download stopped.')")
    equal("what it left is removed", p.fake.deleted, ["speech-best"])
    equal("it stays chosen for the next try", p.js("app.prefs.get('model.tr')"), "speech-best")
    # As after a restart: no error any more, only what was left.
    p.fake.speech[0]["partial"] = 600_000_000
    p.reload()
    p.wait("Boolean(document.querySelector('dialog.setup[open]'))")
    p.button("Continue")
    p.wait("document.querySelector('dialog.setup').textContent.includes('600 MB of Best speech is here')")
    p.click(".setup .note button:text-is('Delete')")
    p.click("dialog[open] button.danger:text-is('Delete')")
    p.wait("!document.querySelector('dialog.setup').textContent.includes('is here from')")
    p.button("Download (3.9 GB)")
    p.button("Just this once")
    p.wait("document.querySelectorAll('.setup progress').length === 2")
    p.fake.speech[0].update(progress=None, error="The download stopped.")
    p.wait("document.querySelector('dialog.setup').textContent.includes('The download stopped.')")
    p.click(".setup button:text-is('Retry')")
    p.button("Just this once")
    for m in (p.fake.speech[0], p.fake.assistant[0]):
        m.update(downloaded=True, progress=None, error=None)
    p.wait("document.querySelector('dialog.setup').textContent.includes('Ready')")
    p.button("Continue")
    check("a page to try it", "scratch that" in p.dialog())
    p.shot("setup-4-try")
    p.button("Open a page and try it")
    p.wait("Boolean(app.docs.current)")
    equal("the choices are kept", p.js("[app.settings.setup_done, app.settings.language, app.prefs.get('model.tr'), app.prefs.get('assistant')]"),
          [True, "tr", "speech-best", "helper-small"])
    equal("the new page is in that language", p.doc()["settings"]["lang"], "tr")
    p.reload()
    check("the first run does not come back", p.no_dialog())

    p.js("app.run('setup')")
    p.wait("Boolean(document.querySelector('dialog.setup[open]'))")
    p.button("Continue")
    p.wait("document.querySelector('dialog.setup').textContent.includes('Continue')")
    p.fake.speech[0]["downloaded"] = p.fake.assistant[0]["downloaded"] = True
    p.button("Skip for now")
    p.wait("!document.querySelector('dialog.setup')")
    check("it can be skipped", True)
    p.js("app.run('setup')")
    p.wait("Boolean(document.querySelector('dialog.setup[open]'))")
    p.button("Continue")
    p.wait("Boolean(document.querySelector('.setup [data-step=\"2\"]'))")
    p.button("Continue")
    p.wait("Boolean(document.querySelector('.setup [data-step=\"4\"]'))")
    check("with everything downloaded it goes straight on", "Try it" in p.dialog(), p.dialog())
    p.close()


def test_typing_and_saving(open_page):
    p = open_page()
    check("empty state without a document", p.is_visible("#empty") and not p.is_visible("#dock"))
    p.click("#empty >> text=Blank page")
    p.wait("Boolean(app.docs.current)")
    p.type("Chapter One")
    p.select_option("#style", "h1")
    p.key("End")
    p.key("Enter")
    p.type("It was dark. ")
    p.click("#formatbar [data-mark=b]")
    p.type("Very dark.")
    p.wait("app.docs.stored", timeout=1.5)
    check("stored within a second", True)
    equal("what the server holds", p.stored(), ["Chapter One", "It was dark. Very dark."])
    p.wait("document.querySelector('#count').textContent === '7 words'")
    p.wait("document.querySelector('#saved').textContent === 'Draft'")
    check("a draft says so", True)
    p.key("Shift+Control+ArrowLeft")
    p.key("Shift+Control+ArrowLeft")
    p.wait("document.querySelector('#count').textContent.endsWith(' of 7 words')")
    check("the words selected are counted", True)
    p.key("Control+Home")
    p.key("ArrowDown")
    p.wait("document.querySelector('#count').textContent === '7 words'")
    where = p.js("app.editor.place()")
    p.wait(f"Object.values(JSON.parse(app.prefs.get('places') || '{{}}')).some((at) => String(at) === '{where[0]},{where[1]}')")
    p.reload()
    equal("opened again where the cursor was", [where[0], p.js("app.editor.place()")], [1, where])
    equal("text and tab survive a restart", [p.tabs(), p.texts()], [["Untitled"], ["Chapter One", "It was dark. Very dark."]])
    equal("styles survive", [p.blocks()[0]["style"], p.blocks()[1]["runs"][-1].get("b")], ["h1", True])

    p.js("app.sidebar.show('outline')")
    p.wait("document.querySelector('#outline').textContent.includes('Chapter One')")
    equal("the words of a chapter", p.inner_text("#outline small").split(), ["7", "words"])
    p.click("#outline button")
    equal("a click in the outline goes there", p.js("app.editor.textAround(20).after[0]"), "C")

    id = p.doc()["id"]
    other = p.context.new_page()
    p.watch(other)
    other.goto(p.url)
    p.wait("Boolean(document.body.dataset.ready)", pg=other)
    p.js("app.editor.focus()")
    p.key("Control+End")
    p.type(" first window")
    p.saved()
    other.evaluate("app.editor.focus()")
    other.keyboard.press("Control+End")
    other.keyboard.type(" second window")
    p.wait("app.docs.current.title.endsWith('(copy)')", pg=other)
    check("a conflicting save becomes a copy", other.evaluate("app.docs.current.id") != id)
    other.wait_for_timeout(1000)
    check("both are kept", "first window" in str(p.stored(id)) and "second window" in str(p.stored(other.evaluate("app.docs.current.id"))))
    check("and it says so", "another window" in other.inner_text("#toasts"))
    other.close()

    p.new_doc("own words")
    p.key("Control+z")
    check("undo does not cross documents", "window" not in str(p.texts()), p.texts())

    p.new_doc()
    p.context.route("**/api/docs/*", lambda r: r.abort() if r.request.method == "PUT" else r.fallback())
    p.type("while the server is away")
    p.wait("document.querySelector('#saved').textContent === 'NOT SAVED'")
    check("a gone server is said plainly", "VocalInk is not running" in p.toasts(), p.toasts())
    equal("closing is refused while unsaved", p.js("app.docs.close()"), False)
    check("leaving the page warns", p.js("!dispatchEvent(new Event('beforeunload', {cancelable: true}))"))
    p.context.unroute("**/api/docs/*")
    p.wait("app.docs.stored", timeout=8)
    equal("then it is saved by itself", p.stored(), ["while the server is away"])
    p.wait("!document.querySelector('#toasts').textContent.includes('not running')")

    p.js("app.editor.focus()")
    p.type(" and on leaving")
    p.js("dispatchEvent(new Event('pagehide'))")
    p.wait("app.docs.stored", timeout=0.5)
    check("leaving the page saves at once", True)
    p.close()


def test_tabs(open_page):
    p = open_page()
    for name in ("One", "Two", "Three"):
        p.new_doc(name, title=name)
    equal("tabs", p.tabs(), ["One", "Two", "Three"])
    check("an unsaved draft has a dot", p.locator("#tabs .tab .dot").count() == 3)
    p.click("#tabs .tab .name >> text=One")
    equal("a click shows it", p.texts(), ["One"])
    p.focus("#tabs [aria-selected=true]")
    for key, want in (("ArrowRight", "Two"), ("End", "Three"), ("ArrowRight", "One"), ("ArrowLeft", "Three"), ("Home", "One")):
        p.key(key)
        equal(f"{key} goes to {want}", [p.doc()["title"], p.js("document.activeElement.textContent")], [want, want])
    p.key("Alt+PageDown")
    equal("next document", p.doc()["title"], "Two")
    p.key("Alt+PageUp")
    equal("previous document", p.doc()["title"], "One")
    p.drag_and_drop("#tabs .tab:nth-child(3)", "#tabs .tab:nth-child(1)")
    equal("drag to reorder", p.tabs(), ["Three", "One", "Two"])
    p.reload()
    equal("tabs are restored, with the shown one", [p.tabs(), p.doc()["title"]], [["Three", "One", "Two"], "One"])
    p.click("#tabs .tab:nth-child(2) .shut")
    check("closing a draft asks", "no file yet" in p.dialog())
    p.button("Keep in VocalInk")
    equal("the cross closes", p.tabs(), ["Three", "Two"])
    p.click("#tabs .tab .name >> text=Two", button="middle")
    p.button("Keep in VocalInk")
    equal("a middle click closes", p.tabs(), ["Three"])
    p.click("[data-run=new_document]")
    p.wait("app.docs.tabs.length === 2")
    empty = p.doc()["id"]
    p.key("Control+w")
    p.wait("app.docs.tabs.length === 1")
    check("an empty draft just closes", p.no_dialog() and empty not in p.listed())
    for n in range(12):
        p.new_doc(title=f"A long title number {n}")
    check("many tabs scroll", p.js("(() => { const t = document.querySelector('#tabs'); return t.scrollWidth > t.clientWidth && t.scrollLeft > 0 })()"))
    check("the window does not", p.js("document.documentElement.scrollWidth <= innerWidth"))
    p.close()


def test_closing_drafts(open_page):
    p = open_page()
    id = p.new_doc("keep me", title="Draft")
    p.key("Control+w")
    text = p.dialog()
    check("asks what to do with a draft", all(w in text for w in ("Save “Draft”?", "Save…", "Keep in VocalInk", "Delete", "Cancel")), text)
    p.shot("close-question")
    p.key("Escape")
    equal("Esc keeps it open", p.tabs(), ["Draft"])
    p.key("Control+w")
    p.button("Cancel")
    equal("Cancel keeps it open", p.tabs(), ["Draft"])
    p.key("Control+w")
    p.button("Keep in VocalInk")
    equal("kept", [p.tabs(), id in p.listed(), p.context.request.get(f"{p.base}/api/docs/{id}").json()["home"]["kind"]], [[], True, "library"])
    p.js("(id) => app.docs.open(id)", id)
    p.key("Control+w")
    check("a kept one closes without a word", p.no_dialog() and p.tabs() == [])

    id = p.new_doc("throw me", title="Trash")
    p.key("Control+w")
    p.button("Delete")
    equal("Delete closes and trashes", [p.tabs(), id in p.listed()], [[], False])
    check("the words are in the trash folder", (server_dir / "data" / "trash" / f"{id}.json").exists())

    id = p.new_doc("save me", title="Exported")
    p.key("Control+w")
    p.button("Save…")
    check("Save asks for the kind of file", "Word" in p.dialog(), p.dialog())
    p.button("Save")
    p.wait("app.docs.tabs.length === 0")
    saved = list((server_dir / "data" / "exports").glob("Exported*"))
    check("without a dialog of the computer a copy goes to Downloads", len(saved) == 1, saved)
    equal("and the document is kept", p.context.request.get(f"{p.base}/api/docs/{id}").json()["home"]["kind"], "library")
    p.close()


def test_typing_after_deleting(open_page):
    """WebKit once ignored every key after a draft was deleted, about every second time on a busy computer."""
    p = open_page()
    heard = []
    for n in range(8):
        p.new_doc(f"draft {n}", title="Trash")
        heard.append(p.texts())
        p.key("Control+w")
        if not p.no_dialog():
            p.button("Delete")
    equal("a new document takes what is typed after another was deleted", heard, [[f"draft {n}"] for n in range(8)])
    p.close()


def test_files(open_page):
    p = open_page()
    path = server_dir / "story.txt"
    path.write_text("First line.\n")
    p.open_outside(path)
    equal("a file opened from outside shows", [p.tabs(), p.doc()["mode"], p.doc()["unsaved"]], [["story"], "text", False])
    p.js("app.editor.focus()")
    p.key("Control+End")
    p.type("Second.")
    check("a changed file has a dot", p.locator("#tabs .dot").count() == 1)
    p.wait("document.querySelector('#saved').textContent === 'Not saved to the file'")
    p.saved()
    check("the file waits for Save", "Second" not in path.read_text())
    p.key("Control+s")
    p.wait("!document.querySelector('#tabs .dot')")
    check("Ctrl+S writes the file, and the dot goes", "Second." in path.read_text(), path.read_text())

    path.write_text("Changed elsewhere.\n")
    p.type(" Third.")
    p.key("Control+s")
    p.wait("Boolean(document.querySelector('dialog[open]'))")
    check("a file changed by another program asks", "changed by another program" in p.dialog(), p.dialog())
    p.button("Cancel")
    equal("Cancel leaves it", path.read_text(), "Changed elsewhere.\n")
    p.key("Control+s")
    p.wait("Boolean(document.querySelector('dialog[open]'))")
    p.button("Overwrite")
    p.wait("!document.querySelector('#tabs .dot')")
    check("Overwrite writes", "Third." in path.read_text(), path.read_text())

    before = path.read_text()
    p.type(" Fourth.")
    check("the cursor is back after a question", "Fourth." in str(p.texts()), p.texts())
    p.key("Control+w")
    text = p.dialog()
    check("closing a changed file asks", all(w in text for w in ("Save the changes to “story”?", "Don’t save", "Save", "Cancel")), text)
    p.button("Don’t save")
    equal("the file is as it was", path.read_text(), before)
    p.open_outside(path)
    check("and opens with its own content", "Fourth" not in str(p.texts()), p.texts())
    p.js("app.editor.focus()")
    p.key("Control+End")
    p.type(" Fifth.")
    p.key("Control+w")
    p.button("Save")
    p.wait("app.docs.tabs.length === 0")
    check("Save on closing writes", "Fifth." in path.read_text())
    p.close()


def test_open_drop_and_formats(open_page):
    p = open_page()
    md = server_dir / "notes.md"
    md.write_text("# Title\n\nSome **bold** words.\n")
    with p.expect_file_chooser(timeout=3000) as chooser:
        p.key("Control+o")
    chooser.value.set_files(md)
    p.wait("app.docs.current?.title === 'notes'")
    equal("Ctrl+O opens a file, by upload without a dialog", p.doc()["mode"], "markdown")
    p.js("""() => { const data = new DataTransfer(); data.items.add(new File(['dropped text'], 'dropped.txt'));
        document.querySelector('#scroll').dispatchEvent(new DragEvent('drop', { bubbles: true, cancelable: true, dataTransfer: data })) }""")
    p.wait("app.docs.current?.title === 'dropped'")
    equal("a dropped file opens", p.texts(), ["dropped text"])
    p.js("""() => { const data = new DataTransfer(); data.items.add(new File(['x'], 'photo.xyz'));
        dispatchEvent(new DragEvent('drop', { bubbles: true, cancelable: true, dataTransfer: data })) }""")
    p.wait("document.querySelector('#toasts').textContent.includes('cannot open')")
    check("an unknown kind is said", True)

    p.context.route("**/api/formats", lambda r: r.fulfill(json=r.fetch().json() + [
        {"id": "nope", "name": "Impossible", "extensions": ["nope"], "mode": "rich", "available": False, "reason": "Needs a program you do not have."}]))
    p.key("Control+Shift+s")
    p.wait("Boolean(document.querySelector('dialog.formats'))")
    check("an unavailable format is greyed with the reason", p.is_disabled("input[value=nope]") and "do not have" in p.dialog(), p.dialog())
    p.check("input[value=markdown]")
    p.button("Save")
    p.wait("document.querySelector('#toasts').textContent.includes('Saved as')")
    check("save as, without a dialog, exports", (server_dir / "data" / "exports" / "dropped.md").exists())

    p.context.route("**/api/docs/*/save-as", lambda r: r.fulfill(json={"home": {"kind": "file", "path": "/tmp/x/chosen.md", "format": "markdown", "saved_rev": 0, "sum": ""},
                                                                  "notes": ["Fonts are not kept."]}))
    p.js("app.docs.saveAs(app.docs.current.id, 'markdown')")
    p.wait("document.querySelector('#toasts').textContent.includes('Fonts are not kept.')")
    check("notes from the server are shown", True)
    p.context.route("**/api/files/open", lambda r: r.fulfill(json={"cancelled": True}))
    tabs = p.tabs()
    p.js("app.docs.openFile()")
    equal("a cancelled dialog does nothing", p.tabs(), tabs)

    p.js("() => { window.printed = 0; window.print = () => { window.printed++ } }")
    p.key("Control+p")
    equal("Ctrl+P prints", p.js("window.printed"), 1)
    p.js("window.ipc = { postMessage: (m) => (window.posted = m) }")
    p.key("Control+p")
    equal("in the app's window it asks the window", p.js("window.posted"), "print")
    p.close()


def test_quit(open_page):
    p = open_page()
    p.context.route("**/api/quit", lambda r: r.fulfill(json={}))
    first = p.new_doc("first draft", title="First")
    second = p.new_doc("second draft", title="Second")
    p.js("() => void window.quitApp()")
    p.wait("Boolean(document.querySelector('dialog[open]'))")
    check("quit asks about each unsaved document", "First" in p.dialog(), p.dialog())
    p.button("Keep in VocalInk")
    check("then the next", "Second" in p.dialog(), p.dialog())
    p.button("Cancel")
    check("Cancel stays", p.no_dialog() and "has stopped" not in p.inner_text("body"))
    # A passage that could not be written keeps the app open.
    p.js("() => { voice.hold = true; voice.on = true; voice.finished = async () => false }")
    p.js("() => window.quitApp()")
    p.wait_for_timeout(300)
    check("a lost passage stops quitting", p.no_dialog() and "has stopped" not in p.inner_text("body"))
    p.js("() => { voice.on = true; voice.stopped = 0; voice.finished = () => new Promise((done) => window.written = () => { voice.hold = false; done(true) }) }")
    p.js("() => void app.run('quit')")
    p.wait("Boolean(document.querySelector('dialog[open]'))")
    check("quitting stops dictation and waits for the words", p.js("voice.stopped") == 1 and "Writing down the last words" in p.dialog(), p.dialog())
    p.js("written()")
    p.wait("document.querySelector('dialog[open]')?.textContent.includes('Second')")
    p.context.route("**/api/quit", lambda r: r.fulfill(status=500, json={"error": "Cannot stop.", "code": None}))
    p.button("Keep in VocalInk")
    p.wait("document.querySelector('#toasts').textContent.includes('Cannot stop.')")
    check("it is not said to have stopped when it has not", "has stopped" not in p.inner_text("body"))
    p.errors.clear()
    p.context.unroute("**/api/quit")
    p.context.route("**/api/quit", lambda r: r.fulfill(json={}))
    p.js("app.docs.create({ title: 'Third', blocks: [{ style: 'p', runs: [{ text: 'third' }] }] })")
    p.js("() => void app.run('quit')")
    p.wait("Boolean(document.querySelector('dialog[open]'))")
    p.button("Delete")
    p.wait("Boolean(document.querySelector('.stopped'))")
    equal("then quits", [first in p.listed(), second in p.listed()], [True, True])
    # A tab that has stopped would take them into a page nobody sees.
    asked = []
    p.context.route("**/api/files/pending", lambda r: (asked.append(1), r.fulfill(json={"docs": [], "notes": []})))
    p.js("app.docs.takePending()")
    equal("and asks for no opened files", asked, [])
    p.close()


def test_a_page_without_login_says_what_to_do(open_page):
    p = open_page()
    p.context.route("**/api/hardware", lambda r: r.fulfill(status=403))
    said = p.js("app.api('/api/hardware').catch((e) => e.message)")
    check("it says to open VocalInk again", "Open VocalInk again" in said, said)
    p.close()


def test_started_again(open_page):
    """An old tab holds unsaved words while VocalInk ends and is started again."""
    first = open_page()
    browser = first.context.browser
    # Left open, it would take the files that later tests open from outside.
    first.close()
    tmp = Path(tempfile.mkdtemp(prefix="vocalink-again-"))
    server, port = start_server(tmp)
    key = lambda: (tmp / "data" / "session").read_text()
    try:
        p = Page(browser, f"{address(port)}/?k={key()}")
        id = p.new_doc("Before.")
        p.saved()
        server.kill()
        server.wait()
        p.type(" Typed while it was gone.")
        p.wait("document.querySelector('#toasts').textContent.includes('VocalInk is not running')")
        old = p.js("sessionStorage.getItem('vocalink.secret')")
        server, _ = start_server(tmp, port)
        p.wait("document.querySelector('#toasts').textContent.includes('Open VocalInk again')")
        check("locked, it says what to do", "copy your text into the new window" in p.toasts() and "not running" not in p.toasts(), p.toasts())
        fresh = p.context.new_page()
        fresh.goto(f"{address(port)}/?k={key()}")
        p.wait("Boolean(document.body.dataset.ready)", pg=fresh)
        p.wait("app.docs.stored")
        stored = fresh.evaluate("(id) => app.api('/api/docs/' + id)", id)
        equal("the words are stored without a click", stored["blocks"][0]["runs"][0]["text"], "Before. Typed while it was gone.")
        p.wait("!document.querySelector('.toast.error')")
        check("and the message goes", True)
        equal("the secret is not kept for other tabs", p.js("(s) => Object.values(localStorage).some((v) => v.includes(s))", key()), False)

        p.js("(old) => sessionStorage.setItem('vocalink.secret', old)", old)
        p.reload()
        equal("a reloaded old tab goes on too", p.js("app.docs.tabs.length > 0"), True)
        fresh.goto("about:blank")
        fresh.goto(f"{address(port)}/#s=0bad")
        p.wait("Boolean(document.body.dataset.ready)", pg=fresh)
        check("a made-up secret in an address locks nobody out", p.js("app.api('/api/docs').then(Array.isArray)"))
        p.close()
    finally:
        server.kill()
        server.wait()
        shutil.rmtree(tmp, ignore_errors=True)


def test_honest_messages(open_page):
    p = open_page()
    p.new_doc("a draft", title="Draft")
    p.key("Control+s")
    p.wait("Boolean(document.querySelector('dialog.formats'))")
    p.button("Cancel")
    p.wait_for_timeout(300)
    check("a cancelled Save does not say Saved", "Saved" not in p.toasts(), p.toasts())
    p.key("Control+w")
    p.button("Keep in VocalInk")
    p.wait("document.querySelector('#toasts').textContent.includes('Closed the document')")
    p.js("() => document.querySelector('#toasts').replaceChildren()")
    p.js("async () => app.docs.open((await app.api('/api/docs'))[0].id)")
    p.key("Control+s")
    p.wait("Boolean(document.querySelector('.toast'))")
    p.wait_for_timeout(300)  # a second message would come now
    equal("a kept document says once where it is", p.locator(".toast > span").all_inner_texts(), ["Kept in VocalInk. Use “Save as” to make a file of it."])

    p.js("() => void app.run('export')")
    p.wait("Boolean(document.querySelector('dialog.formats'))")
    check("export asks for the kind of file", "Export a copy" in p.dialog(), p.dialog())
    p.button("Cancel")

    p.context.route("**/api/files/pending", lambda r: r.fulfill(json={"docs": [], "notes": ["photo.xyz cannot be opened."]}))
    p.js("app.docs.takePending()")
    check("notes about files from outside are shown", "photo.xyz cannot be opened." in p.toasts(), p.toasts())

    p.js("app.show('settings/network')")
    text = p.dialog()
    for part in ("list of names", "passage to be changed", "and the title"):
        check("the settings say what is sent: " + part, part in text, text)
    p.close()


def test_menu_of_the_mac(open_page):
    p = open_page()
    p.new_doc("Words here", title="Menu")
    p.key("Control+f")
    p.fill("#find-text", "")
    p.type("abc")
    p.js("window.vocalink.undo()")
    equal("undo goes to the field that has the focus", [p.input_value("#find-text") != "abc", p.texts()], [True, ["Words here"]])
    p.js("window.vocalink.redo()")
    equal("and redo too", p.input_value("#find-text"), "abc")
    p.js("app.show('settings/look')")
    p.wait("Boolean(document.querySelector('dialog[open]'))")
    p.js("() => { window.vocalink.undo(); window.vocalink.run('close'); window.vocalink.run('new') }")
    p.wait_for_timeout(300)
    equal("nothing happens behind a dialog", [p.texts(), p.tabs(), p.locator("dialog[open]").count()], [["Words here"], ["Menu"], 1])
    p.key("Escape")
    p.js("app.editor.focus()")
    p.js("window.vocalink.undo()")
    equal("in the page it undoes the text", p.texts(), [""])
    p.close()


def test_taking_over_while_typing(open_page):
    p = open_page()
    id = p.new_doc("first", title="Both")
    p.saved()
    url = f"{p.base}/api/docs/{id}"
    theirs = p.context.request.get(url).json()
    theirs["blocks"] = [{"style": "p", "runs": [{"text": "from the file"}]}]
    theirs["rev"] = p.context.request.put(url, headers=WRITE, data=theirs).json()["rev"]
    # Typed and not stored yet when the other text arrives.
    p.js("(doc) => { app.editor.edit((tr) => { tr.insertText(' typed', tr.doc.content.size - 1) }); return app.docs.adopt(doc) }", theirs)
    p.saved()
    held = [p.stored(d["id"]) for d in p.js("app.docs.tabs")]
    equal("what was typed is kept beside the new text", sorted(held), [["first typed"], ["from the file"]])
    p.close()


def test_library(open_page):
    p = open_page()
    id = p.new_doc("unique words here", title="Zebra story")
    p.key("Control+w")
    p.button("Keep in VocalInk")
    p.key("Control+\\")
    p.wait("document.querySelector('#library').textContent.includes('Zebra story')")
    p.fill("#search", "zebr")
    equal("search", p.locator("#library li .name").all_inner_texts(), ["Zebra story"])
    p.fill("#search", "nothing like this")
    check("nothing found is said", p.is_visible("#library-empty"))
    p.fill("#search", "zebra")
    p.click("#library .item")
    p.wait(f"app.docs.current?.id === '{id}'")
    p.click("#library li .trash")
    p.wait("app.docs.tabs.length === 0")
    check("delete moves to the trash", id not in p.listed() and "trash" in p.toasts(), p.toasts())
    p.click(".toast >> text=Undo")
    p.wait("app.docs.current?.title === 'Zebra story'")
    equal("Undo brings it back", [p.texts(), p.doc()["home"]["kind"]], [["unique words here"], "library"])
    p.reload()
    check("the sidebar is remembered", p.is_visible("#sidebar"))
    p.key("Control+\\")
    check("and hides", not p.is_visible("#sidebar"))

    # Made with its text, so that nothing older exists.
    p.js("app.docs.create({ title: 'Versions', blocks: [{ style: 'p', runs: [{ text: 'unique words here' }] }] })")
    doc = p.doc()
    p.js("app.run('versions')")
    p.wait("Boolean(document.querySelector('dialog.versions'))")
    check("no versions yet is said", "No earlier versions" in p.dialog(), p.dialog())
    p.button("Close")
    request = p.context.request
    stored = request.get(f"{p.base}/api/docs/{doc['id']}").json()
    stored["blocks"] = [{"style": "p", "runs": [{"text": "newer"}]}]
    # The server keeps a version with the first save.
    request.put(f"{p.base}/api/docs/{doc['id']}", headers=WRITE, data=stored)
    p.reload()
    p.js("app.run('versions')")
    p.click("dialog.versions li button >> nth=0")
    p.wait("app.editor.blocks()[0].runs[0]?.text === 'unique words here'")
    check("a version is restored", p.no_dialog())
    p.close()


def test_toolbar_and_modes(open_page):
    p = open_page()
    p.new_doc("A line")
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
    p.click("#formatbar [data-align=center]")
    p.wait("document.querySelector('#formatbar [data-align=center]').getAttribute('aria-pressed') === 'true'")
    equal("align button", [p.blocks()[0].get("align"), p.get_attribute("#formatbar [data-align=center]", "aria-pressed")], ["center", "true"])
    for _ in range(4):
        p.key("Shift+ArrowLeft", 10)
    p.click("#formatbar [data-mark=i]")
    p.select_option("#selsize", "18")
    p.select_option("#selfont", "Georgia")
    equal("italic, size and font of the selection", p.blocks()[0]["runs"][-1], {"text": "line", "i": True, "size": 18, "font": "Georgia"})
    p.key("Control+b")
    check("Ctrl+B once", p.blocks()[0]["runs"][-1].get("b") is True, p.blocks())

    p.new_doc("word", mode="markdown")
    # The bar is drawn with the next picture of the screen.
    p.wait("document.querySelector('#formatbar [data-mark=u]').hidden")
    equal("Markdown offers style, bold, italic", p.js("""[...document.querySelectorAll('#formatbar button, #formatbar select')]
        .filter(e => e.offsetParent).filter(e => !e.closest('.menu')).map(e => e.id || e.dataset.mark || e.dataset.list || e.dataset.action || e.dataset.align)"""),
          ["style", "b", "i", "s", "bullet", "number", "indent_less", "indent_more", "link", "more", "edit_with_ai"])
    p.key("Control+Alt+2")
    equal("a Markdown heading", p.texts(), ["## word"])
    p.new_doc("plain", mode="text")
    p.wait("!document.querySelector('#formatbar [data-mark=b]').offsetParent")
    equal("plain text has only the button for suggestions", p.js("""[...document.querySelectorAll('#formatbar button, #formatbar select')]
        .filter(e => e.offsetParent).filter(e => !e.closest('.menu')).map(e => e.id || e.dataset.action)"""), ["edit_with_ai"])
    p.close()


def test_palette(open_page):
    p = open_page()
    p.new_doc("Alpha chapter", title="Alpha")
    p.key("Control+Alt+1")
    p.new_doc("beta", title="Beta")
    p.key("Control+k")
    check("Ctrl+K opens the palette with keys shown", p.is_visible("dialog.palette") and "Ctrl+N" in p.dialog())
    p.shot("palette")
    p.type("go alp")
    equal("fuzzy, open documents too", p.inner_text(".palette [aria-selected=true]"), "Go to: Alpha")
    p.key("Enter")
    equal("Enter runs it", [p.doc()["title"], p.no_dialog()], ["Alpha", True])
    p.key("Control+k")
    p.type("head alpha")
    p.key("Enter")
    equal("headings", p.js("app.editor.textAround(20).after"), "Alpha chapter")
    p.key("Control+k")
    p.key("ArrowDown")
    p.key("ArrowDown")
    p.key("ArrowUp")
    equal("arrows move", p.inner_text(".palette [aria-selected=true] span >> nth=0"), "Open a file…")
    p.type("zzzqqq")
    check("nothing found", "Nothing found." in p.dialog())
    p.key("Escape")
    check("Esc closes it", p.no_dialog())
    p.key("Control+k")
    p.type("theme")
    p.key("Enter", 200)
    check("an action runs and says what it did", "Theme: light" in p.toasts(), p.toasts())
    p.close()


def test_theme_button(open_page):
    """The theme has a button of its own; the one next to it opens the settings."""
    p = open_page(color_scheme="light")
    seen = []
    for _ in range(4):
        p.click("#top [data-run=theme]")
        seen.append(p.js("[app.prefs.get('theme'), document.documentElement.dataset.theme]"))
    equal("each click is the next theme", seen, [["light", "light"], ["dark", "dark"], ["sepia", "sepia"], ["auto", "light"]])
    check("it says which", "Theme: like the computer" in p.toasts(), p.toasts())
    check("and opens no settings", p.no_dialog())
    equal("the two do not look the same", p.js("new Set(['theme', 'settings'].map((id) => document.querySelector(`#top [data-run=${id}] path`).getAttribute('d'))).size"), 2)
    p.shot("theme-button")
    p.click("#top [data-run=settings]")
    check("the settings button opens the settings", p.is_visible("dialog.settings[open]"))
    p.close()


def test_find(open_page):
    p = open_page()
    p.new_doc("The cat saw a Cat.")
    p.key("Enter")
    p.type("No cat here.")
    p.key("Control+Home")
    p.key("Control+f")
    check("Ctrl+F opens find", p.is_visible("#findbar"))
    p.fill("#find-text", "cat")
    equal("count", p.inner_text("#find-count"), "1 of 3")
    p.click("#find-next")
    equal("next", p.inner_text("#find-count"), "2 of 3")
    p.click("#find-prev")
    p.click("#find-prev")
    equal("previous goes round", p.inner_text("#find-count"), "3 of 3")
    p.check("#find-case")
    equal("match case", p.inner_text("#find-count"), "1 of 2")
    p.uncheck("#find-case")
    p.fill("#find-text", "ca")
    p.check("#find-whole")
    equal("whole words", p.inner_text("#find-count"), "Not found")
    p.uncheck("#find-whole")
    p.fill("#find-text", "cat")
    p.fill("#replace-text", "dog")
    p.click("#replace-one")
    equal("replace one", [p.texts(), p.inner_text("#find-count")], [["The dog saw a Cat.", "No cat here."], "1 of 2"])
    p.click("#replace-all")
    equal("replace all", p.texts(), ["The dog saw a dog.", "No dog here."])
    p.js("app.editor.undo()")
    equal("is one undo step", p.texts(), ["The dog saw a Cat.", "No cat here."])
    p.fill("#find-text", "zebra")
    equal("not found", p.inner_text("#find-count"), "Not found")
    p.focus("#find-text")
    p.key("Escape")
    check("Esc closes and clears", not p.is_visible("#findbar") and p.locator(".vi-hl-find").count() == 0)
    p.close()


def test_shortcuts(open_page):
    p = open_page()
    p.new_doc("One. Two.")
    p.key("Control+Slash")
    rows = dict(p.js("[...document.querySelectorAll('dialog.sheet tr')].map(r => [r.cells[0].firstChild.textContent, [...r.querySelectorAll('kbd')].map(k => k.textContent).join(' ')])"))
    for name, keys in (("Start or stop dictating", "Ctrl+Space Ctrl+D"), ("Read aloud: chapter", "Ctrl+3"), ("Read aloud from here", "Ctrl+4"), ("Heading 2", "Ctrl+Alt+2"), ("Title", "Ctrl+Alt+T"),
                       ("Centre", "Ctrl+E Ctrl+Shift+E"), ("Save", "Ctrl+S"), ("Save as…", "Ctrl+Shift+S F12"), ("Open a file…", "Ctrl+O Ctrl+F12"), ("Print", "Ctrl+P Ctrl+F2"),
                       ("Settings", "Ctrl+,"), ("Change theme", "Ctrl+Shift+D"), ("Stop reading", "Esc Ctrl+."), ("All actions", "Ctrl+K")):
        equal(f"shortcut list: {name}", rows.get(name), keys)
    for keys in ("Control+Comma", "Control+d", "Control+2", "Control+k"):
        p.key(keys)
    equal("nothing fires behind a dialog", [p.locator("dialog[open]").count(), p.js("voice.started"), p.js("reader.calls")], [1, 0, []])
    p.key("Escape")
    check("Esc closes it", p.no_dialog())
    equal("tooltip says the keys", p.get_attribute("#dictate", "title"), "Start or stop dictating (Ctrl+Space, Ctrl+D)")
    equal("tooltip of settings", p.get_attribute("#top [data-run=settings]", "title"), "Settings (Ctrl+,)")

    for keys in ("Control+Space", "Control+d"):
        p.key(keys)
        check(keys + " starts dictating", p.js("voice.on"))
        p.key(keys)
        check(keys + " stops it", not p.js("voice.on"))
    for n, scope in enumerate(("sentence", "paragraph", "chapter", "here", "selection"), 1):
        p.key(f"Control+{n}")
        equal(f"Ctrl+{n} reads the {scope}", p.js("reader.calls.at(-1)"), "start " + scope)
    for keys, call in (("Control+Shift+Space", "pause"), ("Alt+ArrowDown", "skip 1"), ("Alt+ArrowUp", "skip -1"), ("Control+Period", "stop")):
        p.key(keys)
        equal(keys, p.js("reader.calls.at(-1)"), call)
    check("Alt+arrows are left alone when not reading", not p.press_event(key="ArrowUp", code="ArrowUp", altKey=True))
    p.key("Control+1")
    p.key("Escape")
    equal("Esc stops reading", p.js("reader.on"), False)
    rate = lambda: p.js("app.prefs.get('rate')")
    p.key("Control+Shift+Period")
    equal("faster", rate(), "1.1")
    p.key("Control+Shift+Comma")
    p.key("Control+Shift+Comma")
    equal("slower", rate(), "0.9")
    for want in ("light", "dark", "sepia", "auto"):
        p.key("Control+Shift+D")
        equal("theme cycles to " + want, p.js("app.prefs.get('theme')"), want)

    p.js("app.editor.focus()")
    theme = p.js("app.prefs.get('theme')")
    taken = p.press_event(key="D", code="KeyD", ctrlKey=True, shiftKey=True, repeat=True)
    equal("a held key does not repeat", [taken, p.js("app.prefs.get('theme')")], [True, theme])
    check("AltGr with Ctrl+Alt types (₺)", not p.press_event(key="₺", code="KeyT", ctrlKey=True, altKey=True))
    check("AltGr types", not p.press_event(key="t", code="KeyT", ctrlKey=True, altKey=True, modifierAltGraph=True))
    check("AltGr+digit types", not p.press_event(key="}", code="Digit0", ctrlKey=True, altKey=True))
    check("plain keys type", not p.press_event(key="d", code="KeyD"))
    p.close()


def test_no_key_means_two_things(open_page):
    for mac in (False, True):
        p = open_page(mac=mac)
        p.new_doc("x")
        for word in ("0", "1"):
            p.js("(w) => app.prefs.set('word_keys', w)", word)
            rows = p.js("""async () => { const { keyLabel } = await import('/js/shell/keys.js');
                return app.keys.shortcuts().map(s => [s.title, s.keys.filter(k => navigator.platform.startsWith('Mac') || !k.split('+').includes('ctrl')).map(keyLabel)]) }""")
            taken = {}
            for title, keys in rows:
                for key in keys:
                    taken.setdefault(key, []).append(title)
            name = f"{'Mac' if mac else 'others'}, Word's keys {word}"
            equal(f"{name}: no key twice", {k: t for k, t in taken.items() if len(t) > 1}, {})
            dictate = dict(rows)["Start or stop dictating"]
            check(f"{name}: dictation keeps an easy key", ("⌘D" if mac else "Ctrl+D") in dictate, dictate)
        p.close()


# What real keyboards need Shift (S), AltGr (G) or a Mac's Option (O) for:
# "character code", the code being the key's place as KeyboardEvent.code names it.
def places(text):
    """"!1 @Q" -> [("!", "Digit1"), ("@", "KeyQ")]"""
    out = []
    for item in text.split():
        char, code = item[0], item[1:]
        out.append((char, "Digit" + code if code.isdigit() else "Key" + code if len(code) == 1 else code))
    return out


# Windows and Linux: with Shift, with AltGr, with both.
PC = {
    "US": ("!1 @2 #3 $4 %5 ^6 &7 *8 (9 )0 _Minus +Equal {BracketLeft }BracketRight |Backslash <Comma >Period ?Slash", "", ""),
    "German": ('!1 "2 §3 $4 %5 &6 /7 (8 )9 =0 ?Minus ;Comma :Period _Slash *BracketRight', "²2 ³3 {7 [8 ]9 }0 \\Minus @Q €E ~BracketRight |IntlBackslash µM", ""),
    "French": ("11 22 33 44 55 66 77 88 99 00 °Minus +Equal ?M .Comma /Period §Slash", "~2 #3 {4 [5 |6 `7 \\8 ^9 @0 ]Minus }Equal €E", ""),
    "Spanish": ('!1 "2 ·3 $4 %5 &6 /7 (8 )9 =0 ?Minus ;Comma :Period _Slash', "\\Backquote |1 @2 #3 ~4 €E [BracketLeft ]BracketRight {Quote }Backslash", ""),
    "Italian": ('!1 "2 £3 $4 %5 &6 /7 (8 )9 =0 ?Minus ^Equal ;Comma :Period', "€E [BracketLeft ]BracketRight @Semicolon #Quote", "{BracketLeft }BracketRight"),
    "Turkish Q": ("!1 '2 ^3 +4 %5 &6 /7 (8 )9 =0 ?Minus _Equal", ">1 £2 #3 $4 ½5 {7 [8 ]9 }0 \\Minus |Equal @Q €E ₺T", ""),
    "Turkish F": ("!1 \"2 ^3 $4 %5 &6 '7 (8 )9 =0 ?Minus _Equal", "»1 «2 #3 ¼4 {7 [8 ]9 }0 \\Minus |Equal @Q €E", ""),
    "Nordic": ('!1 "2 #3 ¤4 %5 &6 /7 (8 )9 =0 ?Minus ;Comma :Period _Slash', "@2 £3 $4 €5 {7 [8 ]9 }0 \\Minus |IntlBackslash ~BracketRight", ""),
}
# Mac: with Option, with Option and Shift.
APPLE = {
    "US": ("¡1 ™2 £3 ¢4 ∞5 §6 ¶7 •8 ª9 º0", "⁄1 €2 ‹3 ›4 ﬁ5 ﬂ6 ‡7 °8 ·9 ‚0 ¯Comma ˘Period"),
    "German": ("[5 ]6 |7 {8 }9 @L €E", "\\7"),
    "French": ("{5 }Minus", "[5 ]Minus |L \\Period"),
    "Spanish": ("|1 @2 #3 [BracketLeft ]BracketRight {Quote }Backslash \\Backquote", ""),
    "Italian": ("[BracketLeft ]BracketRight @Semicolon #Quote", "{BracketLeft }BracketRight"),
    "Turkish": ("{7 [8 ]9 }0 @Q", ""),
    "Nordic": ("@2 $4 |7 [8 ]9", "\\7 {8 }9"),
}
# Ctrl (⌘) with plus, minus and 0 zooms: (key, code, Shift).
ZOOM = [("0", "Digit0", False), ("+", "NumpadAdd", False), ("-", "NumpadSubtract", False),
        # US
        ("=", "Equal", False), ("+", "Equal", True), ("-", "Minus", False),
        # German, Spanish, Italian
        ("+", "BracketRight", False), ("-", "Slash", False),
        # French, Turkish, Nordic
        ("-", "Digit6", False), ("à", "Digit0", False), ("+", "Digit4", True), ("-", "Equal", False), ("+", "Minus", False)]


def typed(mac, linux):
    """Every way of typing those characters, as events: (what, event)."""
    out = []
    if mac:
        for layout, (option, both) in APPLE.items():
            for text, shift in ((option, False), (both, True)):
                out += [(f"{layout} {c}", {"key": c, "code": code, "altKey": True, "shiftKey": shift}) for c, code in places(text)]
        return out
    for layout, (shifted, altgr, both) in PC.items():
        out += [(f"{layout} {c}", {"key": c, "code": code, "shiftKey": True}) for c, code in places(shifted)]
        for text, shift in ((altgr, False), (both, True)):
            for c, code in places(text):
                event = {"key": c, "code": code, "modifierAltGraph": True, "shiftKey": shift}
                out.append((f"{layout} {c}", event if linux else {**event, "ctrlKey": True, "altKey": True}))
    return out


def test_keyboards_of_the_world(open_page):
    taken = """(events) => events.filter(([what, init]) => !document.activeElement.dispatchEvent(
        new KeyboardEvent('keydown', {bubbles: true, cancelable: true, ...init}))).map(([what]) => what)"""
    for mac in (False, True):
        p = open_page(mac=mac)
        p.new_doc("x")
        p.js("app.editor.focus()")
        for word in ("0", "1"):
            p.js("(w) => app.prefs.set('word_keys', w)", word)
            for linux in ((False,) if mac else (False, True)):
                name = f"{'Mac' if mac else 'Linux' if linux else 'Windows'}, Word's keys {word}"
                equal(f"{name}: every character can be typed", p.js(taken, typed(mac, linux)), [])
            zoom = [(f"{key} on {code}", {"key": key, "code": code, "shiftKey": shift, "metaKey" if mac else "ctrlKey": True})
                    for key, code, shift in ZOOM]
            equal(f"{'Mac' if mac else 'others'}, Word's keys {word}: the zoom stays the browser's", p.js(taken, zoom), [])
        p.close()
    # Where Shift and a number print "/" or "=", the list keys still work.
    p = open_page()
    for key, code, want in (("/", "Digit7", "number"), ("(", "Digit8", "bullet")):
        p.new_doc("one")
        p.press_event(key=key, code=code, ctrlKey=True, shiftKey=True)
        equal(f"Ctrl+Shift with {key} on {code}", (p.blocks()[0].get("list") or {}).get("kind"), want)
    p.key("F1")
    check("F1 shows the shortcuts", p.is_visible("dialog.sheet"))
    p.close()


# Keys as a US keyboard sends them: what each does, checked on the document.
def test_word_keys_in_every_kind(open_page):
    p = open_page()

    def press(keys, mode="rich", text="one two", at=3):
        p.new_doc(text, mode=mode)
        # Inside the first word.
        p.js("(from) => app.editor.select({ from })", at)
        for key in keys.split():
            p.key(key)
        return p.blocks()[0], p.texts()

    run = lambda block: block["runs"][0]
    for key, want in (("Control+b", {"text": "one", "b": True}), ("Control+i", {"text": "one", "i": True}),
                      ("Control+u", {"text": "one", "u": True}), ("Control+Shift+X", {"text": "one", "s": True}),
                      ("Control+BracketRight", {"text": "one", "size": 13}), ("Control+Shift+A", {"text": "ONE two"}),
                      ("Shift+F3", {"text": "One two"}), ("Control+b F4", {"text": "one two"})):
        equal(f"rich {key}", run(press(key)[0]), want)
    equal("Ctrl+[", run(press("Control+BracketLeft")[0]), {"text": "one", "size": 11})
    for key, field, want in (("Control+e", "align", "center"), ("Control+r", "align", "right"), ("Control+j", "align", "justify"),
                             ("Control+j Control+l", "align", None), ("Control+m", "indent", 1), ("Control+m Control+Shift+M", "indent", None),
                             ("Control+Shift+Digit8", "list", {"kind": "bullet", "level": 0}), ("Control+Shift+Digit7", "list", {"kind": "number", "level": 0})):
        equal(f"rich {key}", press(key)[0].get(field), want)
    equal("Ctrl+Shift+N", press("Control+Alt+1 Control+Shift+N")[0]["style"], "p")
    equal("page break", press("Control+Enter")[1], ["on\fe two"])
    equal("non-breaking hyphen", press("Control+Shift+Minus")[1], ["on‑e two"])
    check("today's date", str(time.localtime().tm_year) in press("Alt+Shift+D")[1][0], p.texts())
    press("Control+Shift+C")
    check("copy formatting says so", "copied" in p.toasts(), p.toasts())
    press("Control+b Control+Shift+C ArrowRight ArrowRight ArrowRight Control+Shift+V")
    equal("paste formatting", p.blocks()[0]["runs"], [{"text": "one", "b": True}, {"text": " "}, {"text": "two", "b": True}])

    for key, want in (("Control+b", "**one** two"), ("Control+i", "*one* two"), ("Control+Shift+X", "~~one~~ two"),
                      ("Control+Shift+Digit8", "- one two"), ("Control+Shift+Digit7", "1. one two"), ("Control+Alt+2", "## one two"),
                      ("Shift+F3", "One two"), ("Control+Shift+A", "ONE two")):
        equal(f"markdown {key}", press(key, "markdown")[1], [want])
    for key, want in (("Control+Shift+Digit8", "- one two"), ("Shift+F3", "One two"), ("Control+Shift+Minus", "on‑e two")):
        equal(f"text {key}", press(key, "text")[1], [want])
    for mode, keys in (("markdown", ("Control+u", "Control+e", "Control+m", "Control+Enter", "Control+BracketRight")),
                       ("text", ("Control+b", "Control+i", "Control+u", "Control+k", "Control+Shift+K", "Control+Shift+Digit7", "Control+Alt+1", "Control+Shift+C"))):
        for key in keys:
            text = press(key, mode)[1]
            if key != "Control+k":
                equal(f"{mode} {key} changes nothing", text, ["one two"])
                check(f"{mode} {key} says what to do", "to use it." in p.toasts(), p.toasts())
            p.js("document.querySelector('#toasts').replaceChildren(); document.querySelector('dialog[open]')?.close()")
    press("Control+u Control+u", "markdown")
    equal("the hint comes once", p.toasts().count("cannot hold underline"), 1)

    p.new_doc("first")
    p.key("Enter")
    p.type("second")
    p.key("Alt+Shift+ArrowUp")
    equal("the paragraph moves up", p.texts(), ["second", "first"])
    p.key("Alt+Shift+ArrowDown")
    equal("and down", p.texts(), ["first", "second"])
    p.key("Control+Home")
    p.key("Control+Delete")
    equal("delete the word after", p.texts()[0], "")
    p.key("Control+End")
    p.key("Control+Backspace")
    equal("delete the word before", p.texts()[1], "")
    p.key("Control+z")
    equal("undo", p.texts()[1], "second")
    p.key("Control+y")
    equal("redo", p.texts()[1], "")
    p.key("Control+Shift+G")
    check("word count", "word" in p.toasts(), p.toasts())

    p.new_doc("alpha beta alpha")
    p.key("Control+Home")
    p.key("Control+h")
    equal("Ctrl+H opens find and replace", [p.is_visible("#findbar"), p.js("document.activeElement.id")], [True, "find-text"])
    p.fill("#find-text", "alpha")
    p.key("Control+b")
    equal("a field keeps its editing keys", p.blocks()[0]["runs"], [{"text": "alpha beta alpha"}])
    p.key("F3")
    equal("F3 goes on", p.inner_text("#find-count"), "2 of 2")
    p.key("Escape")
    p.key("Control+Home")
    p.key("F3")
    equal("and without the bar", p.js("app.editor.textAround(99).selection"), "alpha")
    p.key("Control+g")
    p.type("1")
    p.key("Enter", 200)
    equal("Ctrl+G goes to a paragraph", p.js("app.editor.textAround(99).before"), "")

    p.new_doc("see here")
    p.key("Control+Shift+K")
    check("the link question", "web address" in p.dialog(), p.dialog())
    p.type("example.com/page")
    p.key("Enter", 200)
    equal("an address gets https", p.blocks()[0]["runs"][-1], {"text": "https://example.com/page", "link": "https://example.com/page"})
    p.js("window.opened = []; window.open = (url) => opened.push(url); 1")
    p.click("#mount .link")
    p.wait("!document.querySelector('.linkbox').hidden")
    p.click(".linkbox >> text=Open")
    check("opening asks and names the host", "example.com" in p.dialog() and "IP address" in p.dialog(), p.dialog())
    equal("nothing is opened before", p.js("opened"), [])
    p.button("Not now")
    equal("nor after no", p.js("opened"), [])
    p.click("#mount .link")
    p.click(".linkbox >> text=Open")
    p.button("Just this once")
    equal("opened after yes", [p.js("opened"), p.js("app.settings.network")], [["https://example.com/page"], False])
    p.click("#mount .link")
    p.click(".linkbox >> text=Remove")
    p.wait("!app.editor.blocks()[0].runs.some(r => r.link)")
    check("removed, and the box gone", not p.is_visible(".linkbox"))

    p.new_doc("word")
    p.key("ArrowLeft")
    p.js("app.prefs.set('word_keys', '1'); app.emit('settings')")
    for key, check_ in (("Control+2", lambda b: b.get("line") == 2), ("Control+5", lambda b: b.get("line") == 1.5),
                        ("Control+1", lambda b: b.get("line") == 1), ("Control+Shift+L", lambda b: b.get("list", {}).get("kind") == "bullet"),
                        ("Control+Shift+Period", lambda b: b["runs"][0].get("size") == 14), ("Control+Space", lambda b: "size" not in b["runs"][0]),
                        ("Control+Shift+Space", lambda b: "\u00a0" in b["runs"][0]["text"])):
        p.key(key)
        check(f"Word's {key}", check_(p.blocks()[0]), p.blocks())
    equal("nothing was read aloud or dictated", [p.js("reader.calls"), p.js("voice.started")], [[], 0])
    p.key("Control+d")
    check("Ctrl+D still dictates", p.js("voice.on"))
    p.key("Control+d")
    p.key("Alt+Shift+Digit3")
    equal("reading moved", p.js("reader.calls.at(-1)"), "start chapter")
    p.key("Control+k")
    check("Ctrl+K is the link", "web address" in p.dialog(), p.dialog())
    p.key("Escape")
    p.key("Control+Shift+K")
    check("and all actions moved", p.is_visible("dialog.palette"))
    p.key("Escape")
    equal("tooltips follow", p.get_attribute("#formatbar [data-action=link]", "title"), "Link… (Ctrl+K)")

    p.key("Control+Slash")
    check("the list has headings", "Paragraphs" in p.locator("dialog.sheet th").all_inner_texts()[2] or
          "PARAGRAPHS" in p.locator("dialog.sheet th").all_inner_texts(), p.locator("dialog.sheet th").all_inner_texts())
    p.fill(".shortcut-search", "strike")
    equal("and is searched", p.locator("dialog.sheet td:first-child").all_inner_texts(), ["Strikethrough"])
    p.uncheck("dialog.sheet input[type=checkbox]")
    p.fill(".shortcut-search", "All actions")
    equal("the switch is there", p.locator("dialog.sheet kbd").all_inner_texts(), ["Ctrl+K"])
    p.key("Escape")
    p.close()


def test_format_bar(open_page):
    p = open_page()
    p.new_doc("A line")
    p.click("#formatbar [data-list=number]")
    pressed = lambda sel: f"document.querySelector('#formatbar {sel}').getAttribute('aria-pressed') === 'true'"
    p.wait(pressed("[data-list=number]"))
    equal("a numbered list by button", p.blocks()[0]["list"]["kind"], "number")
    p.click("#more")
    p.wait("document.activeElement.textContent.startsWith('Subscript')")
    p.key("ArrowDown")
    p.key("Enter", 200)
    check("by keyboard", p.blocks()[0]["runs"][0].get("v") is None and p.js("document.activeElement.classList.contains('vi-page')"), p.blocks())
    p.click("#more")
    p.click("#more-menu >> text=Line spacing: Double")
    equal("line spacing from the menu", p.blocks()[0].get("line"), 2)
    p.click("#more")
    equal("and checked there", p.get_attribute("#more-menu button:has-text('Line spacing: Double')", "aria-checked"), "true")
    p.shot("format-menu")
    check("alignment is in the bar", p.is_visible("#formatbar [data-align=center]") and not p.is_visible("#more-menu >> text=Centre"))
    p.key("Escape")
    p.set_viewport_size({"width": 720, "height": 760})
    check("narrow: not in the bar", not p.is_visible("#formatbar [data-align=center]"))
    p.click("#more")
    p.click("#more-menu >> text=Centre")
    equal("narrow: from the menu", p.blocks()[0].get("align"), "center")
    p.close()


def test_format_screens(open_page):
    for theme, scheme in (("light", "light"), ("dark", "dark"), ("sepia", "light")):
        p = open_page(color_scheme=scheme)
        if theme == "sepia":
            p.js("app.view.set('theme', 'sepia')")
        p.new_doc(title="Formats")
        p.js("""() => app.editor.edit((tr) => tr.insertText('Shopping'))""")
        p.key("Control+Alt+1")
        p.key("Enter")
        p.type("Water is H2O, ")
        p.key("Control+Shift+X")
        p.type("not beer")
        p.key("Control+Shift+X")
        p.type(" and see ")
        p.js("app.editor.setLink('https://example.com/recipes')")
        p.key("Enter")
        p.type("1. milk")
        p.key("Enter")
        p.type("bread")
        p.key("Enter")
        p.key("Tab")
        p.type("rye")
        p.key("Enter")
        p.key("Enter")
        p.type("- apples")
        p.key("Enter")
        p.key("Enter")
        p.type("Indented and double spaced, a longer paragraph that wraps over more than one line to show the spacing between lines.")
        p.js("app.editor.indent(1); app.editor.setLine(2)")
        p.key("Control+Enter")
        p.type("Next page.")
        p.saved()
        p.shot(f"{theme}-formats")
        p.click("#mount .link")
        p.shot(f"{theme}-linkbox")
        p.click("#more")
        p.shot(f"{theme}-more")
        p.key("Escape")
        p.key("Control+Slash")
        p.shot(f"{theme}-shortcuts")
        p.key("Escape")
        p.set_viewport_size({"width": 720, "height": 760})
        p.shot(f"{theme}-formats-narrow")
        p.close()


def test_shortcuts_on_a_mac(open_page):
    p = open_page(mac=True)
    p.new_doc("A line")
    equal("Mac tooltip", p.get_attribute("#dictate", "title"), "Start or stop dictating (⌃Space, ⌘Space, ⌘D)")
    for keys in ("Control+Space", "Meta+Space", "Meta+d"):
        p.key(keys)
        check("Mac " + keys + " starts", p.js("voice.on"))
        p.key(keys)
    check("Control+D is left to the Mac", not p.press_event(key="d", code="KeyD", ctrlKey=True))
    check("⌘⌥T works although ⌥ changes the letter", p.press_event(key="†", code="KeyT", metaKey=True, altKey=True))
    equal("title", p.blocks()[0]["style"], "title")
    check("⌥ alone types", not p.press_event(key="†", code="KeyT", altKey=True))
    check("⌘/", p.press_event(key="/", code="Slash", metaKey=True))
    check("and shows the shortcuts", p.is_visible("dialog.sheet"))
    p.key("Escape")
    for key, code, want in ((";", "Backslash", "0.9"), (":", "Slash", "1"), ("<", "Comma", "0.9"), (">", "Period", "1")):
        p.press_event(key=key, code=code, metaKey=True, shiftKey=True)
        equal(f"⌘⇧ with {key}", p.js("app.prefs.get('rate')"), want)
    p.new_doc("one two")
    p.js("app.editor.select({ from: 3 })")
    p.key("Meta+b")
    equal("⌘B", p.blocks()[0]["runs"][0], {"text": "one", "b": True})
    p.key("Control+Shift+M")
    equal("⌃⇧M indents", p.blocks()[0].get("indent"), 1)
    p.key("Meta+Shift+M")
    equal("⌘⇧M outdents", p.blocks()[0].get("indent"), None)
    p.key("Control+h")
    check("⌃H replaces", p.is_visible("#findbar") and p.texts() == ["one two"], p.texts())
    p.key("Escape")
    tabs = len(p.js("app.docs.tabs"))
    p.js("window.vocalink.run('new')")
    p.wait(f"app.docs.tabs.length === {tabs + 1}")
    check("the Mac menu reaches the actions", True)
    p.close()


def test_microphone(open_page):
    p = open_page()
    p.click("#empty >> text=Blank page")
    p.wait("Boolean(app.docs.current)")
    state = lambda: p.get_attribute("#dictate", "data-state")
    equal("idle", [state(), p.inner_text("#mic-label")], ["idle", "Click and speak"])
    p.click("#dictate")
    equal("listening", [state(), p.get_attribute("#dictate", "aria-pressed")], ["listening", None])
    equal("level ring", p.js("document.querySelector('#level').style.getPropertyValue('--level')"), "0.5")
    p.js("voice.say({ level: 0.2 })")
    equal("a level alone keeps the state", state(), "listening")
    p.js("voice.say({ state: 'thinking' }); voice.say({ heard: 'the last words' })")
    equal("thinking, and what was heard", [state(), p.inner_text("#heard")], ["thinking", "the last words"])
    equal("in its own direction", p.get_attribute("#heard", "dir"), "auto")
    p.js("voice.say({ state: 'finishing' })")
    equal("finishing looks like thinking", [state(), p.inner_text("#mic-label")], ["thinking", "Writing…"])
    p.js("voice.on = false; voice.say()")
    equal("without detail the state is derived", state(), "idle")
    p.click("#read")
    equal("read aloud from here", p.js("reader.calls"), ["start here"])
    check("reading controls show", p.is_visible("#pause") and p.is_visible("#stop") and not p.is_visible("#read"))
    p.click("#pause")
    equal("paused", p.get_attribute("#pause", "aria-label"), "Resume reading")
    p.click("#next")
    p.click("#prev")
    p.click("#stop")
    equal("controls", p.js("reader.calls.slice(1)"), ["pause", "skip 1", "skip -1", "stop"])
    p.close()

    p = open_page(voice=False)
    p.new_doc("text")
    check("without the voice modules the page works", p.texts() == ["text"])
    check("and the button says so", "not available" in p.inner_text("#mic-label"))
    p.click("#dictate", force=True)
    p.wait("document.querySelector('#toasts').textContent.includes('not available')")
    p.click("#read", force=True)
    check("also when pressed", True)
    p.close()


def test_settings_models(open_page):
    p = open_page()
    p.new_doc()
    p.key("Control+Comma")
    p.wait("Boolean(document.querySelector('.model'))")
    text = p.dialog()
    for part in ("Best speech", "Recommended", "2.4 GB download", "Needs 2.9 GB of memory", "About 97 of 100 words right in a standard reading test; your voice will differ",
                 "fewest mistakes in your language",
                 "3 more models are not listed", "huggingface.co and its download servers"):
        check("model list shows " + part, part in text, text)
    check("the rest is folded away", "Licence: MIT" not in text and "Quick" not in text, text)
    p.click('.model[data-id="speech-light"] summary')
    check("and unfolds", "Licence: MIT" in p.dialog() and "Quick" in p.dialog(), p.dialog())
    p.shot("settings")
    row = lambda id: f'.model[data-id="{id}"]'
    p.click(row("speech-light") + " >> button:text-is('Download')")
    check("a download says who sees the IP address", "huggingface.co and its download servers" in p.dialog() and "IP address" in p.dialog())
    p.wait("document.querySelectorAll('dialog[open]').length === 2", timeout=3)
    p.button("Not now")
    equal("Not now starts nothing", p.fake.downloaded, [])
    p.click(row("speech-light") + " >> button:text-is('Download')")
    p.button("Just this once")
    equal("once", p.fake.downloaded, [("speech-light", "once=1")])
    p.wait(f"""Boolean(document.querySelector('{row("speech-light")} progress'))""")
    p.fake.speech[1]["progress"] = p.fake.speech[1]["bytes"] // 2
    p.wait(f"""document.querySelector('{row("speech-light")}').textContent.includes('50 %')""")
    check("progress is polled", True)
    p.click(row("speech-light") + " >> button:text-is('Cancel')")
    p.wait(f"""document.querySelector('{row("speech-light")}').textContent.includes('Download')""")
    equal("cancel", p.fake.deleted, ["speech-light"])
    check("nothing left, nothing to delete", "Delete" not in p.inner_text(row("speech-light")))
    p.fake.speech[1].update(error="No space left.", partial=200_000_000)
    p.js("app.refreshEngines()")
    p.wait("document.querySelector('dialog').textContent.includes('No space left.')")
    p.click(row("speech-light") + " >> button:text-is('Delete')")
    check("half a download can be deleted", "frees 200 MB" in p.dialog(), p.dialog())
    p.button("Delete")
    p.wait(f"""!document.querySelector('{row("speech-light")}').textContent.includes('Delete')""")
    equal("deleted after a failure", p.fake.deleted, ["speech-light"] * 2)
    # After a restart there is no error, only the bytes.
    p.fake.speech[1]["partial"] = 200_000_000
    p.reload()
    p.ready()
    p.key("Control+Comma")
    p.wait(f"""Boolean(document.querySelector('{row("speech-light")} button.danger-text'))""")
    check("and offered again after a reload", "Download" in p.inner_text(row("speech-light")))
    p.fake.speech[1].update(partial=0, error="No space left.")
    p.js("app.refreshEngines()")
    p.wait("document.querySelector('dialog').textContent.includes('No space left.')")
    p.click(row("speech-light") + " >> button:text-is('Retry')")
    p.button("Always")
    equal("Always switches the network on", [p.js("app.settings.network"), p.fake.downloaded[-1]], [True, ("speech-light", "")])
    for m in p.fake.speech:
        m.update(downloaded=True, progress=None, error=None)
    p.js("app.refreshEngines()")
    p.wait(f"""document.querySelector('{row("speech-light")}').textContent.includes('Delete')""")
    check("the recommended one is used", "In use" in p.inner_text(row("speech-best")))
    p.click(row("speech-light") + " >> button:text-is('Use')")
    equal("Use", [p.js("app.prefs.get('model.en')"), "In use" in p.inner_text(row("speech-light"))], ["speech-light", True])
    p.click(row("speech-light") + " >> button:text-is('Delete')")
    check("deleting says the space freed", "frees 500 MB" in p.dialog(), p.dialog())
    p.button("Cancel")
    equal("Cancel keeps it", p.fake.deleted, ["speech-light"] * 2)
    p.click(row("speech-light") + " >> button:text-is('Delete')")
    p.button("Delete")
    p.wait("app.prefs.get('model.en') === undefined")
    equal("deleted, and not chosen any more", p.fake.deleted[-1], "speech-light")
    p.js("voice.on = true; voice.say({ state: 'listening' }); app.emit('settings')")
    check("no delete while dictating", p.is_disabled(row("speech-best") + " >> button:text-is('Delete')"))
    p.js("voice.on = false; voice.say({ state: 'idle' }); app.emit('settings')")
    p.select_option("#assistant-other", "off")
    equal("no assistant", p.js("app.prefs.get('assistant')"), "off")
    p.select_option("#engine", "cloud")
    equal("engine", p.js("app.prefs.get('engine')"), "cloud")
    check("Apple dictation is greyed with the reason", p.js("document.querySelector('#engine option[value=apple]').disabled")
          and "needs a Mac" in p.js("document.querySelector('#engine').textContent"))
    p.select_option("#lang", "tr")
    p.wait("app.settings.language === 'tr'")
    equal("language of the document and the app", p.doc()["settings"]["lang"], "tr")
    p.close()


def assistant_model(id, name, at_once, **more):
    return {**model(id, name, 4_000_000_000, downloaded=True), "purpose": "assistant", "error_rate": None, "own": 3_100_000_000,
            "cached": 1_100_000_000, "context": 8192, "context_max": 131072,
            "contexts": [{"tokens": n, "words": n * 2 // 3, "memory": 4_200_000_000 + n * 16_000, "wait": n // 100} for n in (4096, 8192, 16384)],
            "speed": {"read": 80.0, "write": 12.0, "measured": False, "tokens": {"read": 120.0, "write": 18.0}},
            "quality": {"at_once": at_once, "offered": 17, "of": 92, "story": 4, "story_of": 66}, **more}


def test_model_page(open_page):
    p = open_page()
    p.fake.assistant = [assistant_model("qwen3.5-9b", "Small helper", 56)]
    p.fake.recommended = "qwen3.5-9b"
    p.fake.others = [{"id": "huge", "name": "Huge helper", "reason": "needs about 22 GB of memory; this computer has 16"}]
    measured = []

    def measure(route):
        if route.request.method == "DELETE":
            measured.append("cancel")
            route.fulfill(json={})
            measured[0].fulfill(status=400, json={"error": "cancelled", "code": "cancelled"})
        else:
            measured.insert(0, route)

    p.context.route("**/api/models/*/measure*", measure)
    p.reload()
    p.ready()
    p.js("app.show('settings/models')")
    row = '.model[data-id="qwen3.5-9b"]'
    p.wait(f"Boolean(document.querySelector('{row} .quality'))")
    text = p.inner_text(row)
    for part in ("Understands 61 of 100 instructions at once, offers 18 more", "Writes 12 words a second here (expected)",
                 "needs 2.0 GB of memory".replace("2.0", "4.5"), "Recommended because it understands the most"):
        check("the row says " + part, part in text, text)
    check("too big ones are closed", "Huge helper" not in p.dialog() and "Too big for this computer (1)" in p.dialog(), p.dialog())
    p.click(".too-big summary")
    check("with why", "Huge helper: needs about 22 GB of memory; this computer has 16." in p.dialog(), p.dialog())
    p.focus(row + " summary")
    p.key("Enter")
    text = p.inner_text(row)
    for part in ("Reads 80 and writes 12 words a second, expected", "120 and 18 tokens a second", "Holds 3.1 GB of memory", "1.1 GB of file cache",
                 "This model could read 131,072 tokens. VocalInk gives it 8,192:", "Licence: MIT."):
        check("the details say " + part, part in text, text)
    equal("the context in use is chosen", p.js("document.getElementById('context-qwen3.5-9b').value"), "8192")
    check("with what each costs", "5,461 words: 4.3 GB of memory, 81 s to read" in p.js("document.getElementById('context-qwen3.5-9b').textContent"),
          p.js("document.getElementById('context-qwen3.5-9b').textContent"))
    p.select_option("#context-qwen3\\.5-9b", "16384")
    p.wait("app.settings.context['qwen3.5-9b'] === 16384")
    check("the choice is stored for this model", True)
    measuring = "#measure-qwen3\\.5-9b"
    p.focus(measuring)
    p.key("Enter")
    p.wait(f"Boolean(document.querySelector('{row} progress'))")
    equal("the keyboard stays on it, now to cancel", p.js("document.activeElement.textContent"), "Cancel")
    check("the details stay unfolded", p.js(f"document.querySelector('{row} details').open"))
    p.key("Enter")
    p.wait(f"!document.querySelector('{row} progress')")
    equal("cancelled", measured[1:], ["cancel"])
    check("quietly", "cancelled" not in p.toasts(), p.toasts())
    p.js("voice.on = true; voice.say({ state: 'listening' })")
    p.wait(f"document.getElementById('measure-qwen3.5-9b').disabled")
    check("not measured while dictating", True)
    p.js("voice.on = false; voice.say({ state: 'idle' })")
    p.wait(f"!document.getElementById('measure-qwen3.5-9b').disabled")
    p.click(".settings .close")
    p.wait("!document.querySelector('dialog.settings')")
    p.js("app.editing = { settings: () => { const el = document.createElement('p'); el.textContent = 'Rulesets here'; return [el]; } }")
    p.js("app.show('settings/editing')")
    p.wait("document.querySelector('dialog.settings').textContent.includes('Rulesets here')")
    check("the editing section shows what that package gives", "AI Editing" in p.dialog(), p.dialog())
    p.click(".settings .close")
    p.wait("!document.querySelector('dialog.settings')")
    p.js("app.editing = undefined")
    p.js("app.show('settings')")
    p.wait("Boolean(document.querySelector('dialog.settings nav button'))")
    check("no section for editing without it", "AI Editing" not in p.dialog(), p.dialog())
    p.close()


def test_model_advice(open_page):
    p = open_page()
    why = "Recommended because it understands the most instructions of the models that suit this computer."
    p.fake.assistant = [{**model("helper-best", "Best helper", 3_000_000_000), "purpose": "assistant", "licence": "LFM Open License 1.0", "right": 89},
                        {**model("helper-small", "Small helper", 1_500_000_000, downloaded=True), "purpose": "assistant", "right": 79}]
    p.fake.recommended = "helper-best"
    p.reload()
    p.ready()
    hint = "A better assistant is available for your computer."
    p.wait(f"document.querySelector('#toasts').textContent.includes({hint!r})")
    p.click(".toast button:has-text('Show it')")
    p.wait("Boolean(document.querySelector('.model[data-id=\\'helper-best\\']'))")
    text = p.dialog()
    check("why it is offered", why in text, text)
    check("a licence that is not open is explained", "Not an open-source licence: free unless a company earns 10 million dollars a year or more." in text, text)
    equal("open ones are not", text.count("Not an open-source"), 1)
    for theme in ("light", "dark", "sepia"):
        p.js("(t) => { app.prefs.set('theme', t); app.emit('settings') }", theme)
        p.shot(f"{theme}-model-advice")
    p.reload()
    p.ready()
    p.wait("Boolean(app.engines)")
    check("said once", hint not in p.toasts(), p.toasts())
    p.close()


def test_settings_others(open_page):
    p = open_page()
    p.new_doc("Words")
    p.js("app.show('settings/voice')")
    p.click("#commands")
    p.click("#instructions")
    p.wait("document.querySelector('#voice').options.length === 2")
    p.select_option("#voice", "Test voice")
    p.fill("#rate", "1.4")
    equal("voice choices", p.js("['commands', 'instructions', 'voice.en', 'rate'].map(k => app.prefs.get(k))"), ["0", "0", "Test voice", "1.4"])

    p.js("app.changeSettings({ phrases: [{ say: 'توقيعي', write: 'مع التحية' }] })")
    p.wait("Boolean(document.querySelector('.phrases li'))")
    equal("own commands keep their direction", p.js("[...document.querySelectorAll('.phrases b, .phrases span, #phrase-say, #phrase-write')].map(e => e.dir)"), ["auto"] * 4)
    p.js("app.changeSettings({ phrases: [] })")

    p.click(".settings nav >> text=Network & cloud")
    check("the switch is off by default and explained", not p.is_checked("#network-switch") and "nothing leaves this computer" in p.dialog())
    p.click("#network-switch")
    p.wait("app.settings.network && document.querySelector('#network').textContent === 'Network on'")
    p.click("#network-switch")
    p.wait("!app.settings.network")
    check("on and off", True)
    p.select_option("#assistant-service", "anthropic")
    equal("a suggestion fills in", [p.input_value("#assistant-kind"), p.input_value("#assistant-url")], ["anthropic", "https://api.anthropic.com/v1"])
    technical = lambda: [p.is_visible("#assistant-" + part) for part in ("kind", "url", "model")]
    equal("what is technical stays folded away", technical(), [False] * 3)
    check("the key is called what it is", "Your access key" in p.dialog(), p.dialog())
    p.fill("#assistant-key", "sk-test-secret")
    p.click("#network-switch")
    p.wait("app.settings.network && document.querySelector('#network-switch').checked")
    p.click(".settings nav >> text=Look")
    p.select_option("#theme", "sepia")
    p.click(".settings nav >> text=Network & cloud")
    p.click("#network-switch")
    p.wait("!app.settings.network")
    equal("a key not saved yet survives other changes", [p.input_value("#assistant-key"), p.input_value("#assistant-kind")], ["sk-test-secret", "anthropic"])
    # Closed while saving, which then fails: the key is not in the field next time.
    saving = held(p, "**/api/settings")
    p.click(".service >> nth=1 >> text=Save")
    until(p, lambda: saving, "the key is being saved")
    p.key("Escape")
    saving.pop().fulfill(status=500, json={"error": "no"})
    p.context.unroute("**/api/settings")
    p.pg.wait_for_timeout(200)
    p.js("app.show('settings/network')")
    equal("a key is not kept when Settings closed", p.input_value("#assistant-key"), "")
    p.errors.clear()
    p.select_option("#assistant-service", "anthropic")
    p.fill("#assistant-key", "sk-test-secret")
    p.click(".service >> nth=1 >> text=Save")
    p.wait("app.settings.cloud.assistant.has_key")
    p.wait("document.querySelector('#assistant-key').value === ''")
    check("the key is never shown back", "sk-test-secret" not in p.js("document.body.innerHTML + JSON.stringify(app.settings)"))
    equal("the service in use is named, its details folded away", [p.input_value("#assistant-service"), *technical()], ["anthropic", False, False, False])
    p.click(".settings >> text=Forget the key")
    p.wait("!app.settings.cloud.assistant.has_key")
    p.context.request.patch(p.base + "/api/settings", headers=WRITE, data={"cloud": {"assistant": {"kind": "openai", "url": "https://words.example/v1"}}})
    p.js("app.changeSettings({})")
    p.wait("document.querySelector('#assistant-url').value.includes('words.example')")
    equal("one that is not in the list shows them", technical(), [True] * 3)
    p.fill("#assistant-key", "sk-left")
    p.button("Done")
    p.js("app.show('settings/network')")
    equal("closed without saving, a key is not kept", p.input_value("#assistant-key"), "")

    p.click(".settings nav >> text=Look")
    for theme in ("dark", "sepia", "light"):
        p.select_option("#theme", theme)
        equal(theme, p.js("document.documentElement.dataset.theme"), theme)
    p.select_option("#theme", "dark")
    p.select_option("#zoom", "1.3")
    equal("zoom", p.js("document.querySelector('#mount').style.zoom"), "1.3")
    p.select_option("#zoom", "1")
    p.check("#typewriter")
    p.check("#mono")
    p.click(".settings nav >> text=Document")
    p.select_option("#docfont", "Georgia")
    p.select_option("#docsize", "14")
    p.select_option("#page-size", "a5")
    p.select_option("#orientation", "l")
    p.fill("#names", "Ayşe, Deniz")
    p.key("Tab")
    p.click(".settings nav >> text=Shortcuts")
    check("shortcuts are listed", "Ctrl+K" in p.dialog())
    p.button("Done")
    p.saved()
    s = p.context.request.get(f"{p.base}/api/docs/{p.doc()['id']}").json()["settings"]
    equal("document settings are stored", [s["font"], s["size"], s["page"], s["landscape"], s["names"]], ["Georgia", 14, "a5", True, "Ayşe, Deniz"])
    p.reload()
    equal("the theme is remembered", p.js("document.documentElement.dataset.theme"), "dark")
    p.js("app.editor.focus()")
    p.key("Control+End")
    for _ in range(30):
        p.pg.keyboard.press("Enter")
    p.type("middle")
    y = p.js("getSelection().getRangeAt(0).getBoundingClientRect().top / innerHeight")
    check("typewriter keeps the line in the middle", 0.3 < y < 0.6, y)
    p.emulate_media(media="print")
    equal("printing is black on white", p.js("(() => { const s = getComputedStyle(document.querySelector('.vi-page')); return [s.color, s.backgroundColor] })()"),
          ["rgb(0, 0, 0)", "rgb(255, 255, 255)"])
    check("bars are not printed", not any(p.is_visible(s) for s in ("#top", "#status", "#dock", "#formatbar")))
    p.emulate_media(media="screen")
    p.key("Control+Shift+F")
    p.wait("""['#top', '.vi-page > p'].every(q => getComputedStyle(document.querySelector(q)).opacity !== '1')""")
    check("focus mode hides the bars and dims", True)
    p.wait("getComputedStyle(document.querySelector('.vi-page > p:last-child')).opacity === '1'")
    check("but not the paragraph being written", True)
    p.key("Control+Shift+F")
    p.click("#goal")
    p.fill("dialog input", "4")
    p.button("Set")
    # "Words" before the reload and "middle" after it: the day's, not the session's.
    equal("word goal, counted over the day", p.inner_text("#goal-text"), "2 / 4 words")
    p.js("app.editor.focus()")
    p.type(" two three")
    p.wait("document.querySelector('#goal-text').textContent === '4 / 4 words ✓'")
    check("counts today's words", True)
    p.close()


def test_languages(open_page):
    p = open_page()
    p.new_doc("مرحبا")
    p.js("app.docs.change({ lang: 'ar' })")
    equal("a right-to-left document", p.js("getComputedStyle(document.querySelector('.vi-page')).direction"), "rtl")
    equal("language in the status line", p.inner_text("#language"), "العربية")
    p.new_doc("x")
    p.js("app.docs.change({ lang: 'en' })")
    equal("another reads left to right", p.js("getComputedStyle(document.querySelector('.vi-page')).direction"), "ltr")
    p.close()


def test_start_page(open_page):
    p = open_page()
    p.wait("Boolean(document.querySelector('.welcome'))")
    equal("ways to start", p.locator(".start").all_inner_texts()[0], "Blank page")
    equal("templates", p.js("[...document.querySelectorAll('[data-template]')].map(e => e.dataset.template)"), ["letter", "chapter", "meeting", "contract", "blog"])
    tips = p.inner_text(".say dl")
    p.click(".say button")
    check("the examples change", p.inner_text(".say dl") != tips)

    p.click("[data-template=meeting]")
    p.wait("Boolean(app.docs.current)")
    equal("a template is a document with styles", [p.doc()["mode"], p.blocks()[0]["style"], any("list" in b for b in p.blocks())], ["rich", "title", True])
    p.wait("document.querySelector('#count').textContent !== '0 words'")
    equal("its words were not written by anybody", p.js("app.prefs.get('progress') || null"), None)
    p.key("Control+w")
    p.button("Keep in VocalInk")
    p.click("[data-template=blog]")
    p.wait("app.docs.current?.mode === 'markdown'")
    p.key("Control+w")
    p.button("Keep in VocalInk")

    for n in range(30):
        p.context.request.post(p.base + "/api/docs", headers=WRITE, data={"title": f"Many {n}", "blocks": [
            {"style": "h1", "runs": [{"text": f"Heading {n}"}]}, {"style": "p", "runs": [{"text": "three more words"}]}]})
    asked = len(p.requests)
    p.reload()
    p.wait("document.querySelectorAll('.card .words:not(:empty)').length === 8")
    read = [u for u in p.requests[asked:] if "/api/docs/" in u]
    equal("only the documents shown are read", len(read), 8)
    card = p.locator(".card").first
    check("a card has title, kind, time and words", all(w in card.inner_text() for w in ("Many 29", "Word", "5 words")), card.inner_text())
    equal("and the first lines in their style", card.locator(".preview .h1").inner_text(), "Heading 29")
    check("its name for a screen reader leaves the small writing out", card.locator(".preview").get_attribute("aria-hidden") == "true")
    check("the rest is in the library", "documents" in p.inner_text("#empty .cards + button"))
    p.shot("start-page")
    card.focus()
    p.key("Enter")
    p.wait("app.docs.current?.title === 'Many 29'")
    check("a card opens with the keyboard", True)
    p.close()


def test_selection_bar(open_page):
    p = open_page()
    p.new_doc("A first line")
    p.key("Enter")
    p.type("Second line")
    bar = lambda: p.is_visible("#selbar")
    check("no bar while writing", not bar())
    p.key("Shift+Home")
    p.wait("!document.querySelector('#selbar').hidden")
    clear = """(() => { const a = document.querySelector('#selbar').getBoundingClientRect(), b = getSelection().getRangeAt(0).getBoundingClientRect();
        return a.bottom <= b.top || a.top >= b.bottom })()"""
    check("it does not cover the selection", p.js(clear))
    labels = p.js("[...document.querySelectorAll('#selbar button')].map(b => b.getAttribute('aria-label'))")
    equal("no Rewrite without an assistant", labels, ["Bold", "Italic", "Heading", "Bulleted list", "Link", "Read aloud"])
    p.key("Alt+F10")
    equal("Alt+F10 goes to it", p.js("document.activeElement.getAttribute('aria-label')"), "Bold")
    p.key("Enter")
    equal("it makes bold", p.blocks()[1]["runs"][0].get("b"), True)
    p.key("ArrowRight")
    equal("arrows move in it", p.js("document.activeElement.getAttribute('aria-label')"), "Italic")
    p.shot("selection-bar")
    p.key("Escape")
    check("Esc closes it and goes back", not bar() and p.js("document.querySelector('#mount').contains(document.activeElement)"))
    p.key("End")
    p.type("!")
    check("typing keeps it away", not bar())
    p.key("Control+a")
    p.wait("!document.querySelector('#selbar').hidden")
    check("nor does it cover all of the text", p.js(clear))

    p.js("""() => { app.assistant.model = 'm'; window.asked = [];
        app.assistant.write = async (instruction, text) => { asked.push(instruction); return 'Shorter.' } }""")
    p.key("End")
    p.key("Shift+Home")
    p.wait("!document.querySelector('#selbar').hidden")
    p.click("#selbar >> text=Rewrite…")
    p.shot("rewrite")
    check("it asks how", all(w in p.dialog() for w in ("Make it shorter", "Make it friendlier", "Correct the mistakes", "Translate…")), p.dialog())
    p.button("Translate…")
    equal("translating wants a language", p.input_value("dialog input"), "Translate into ")
    p.button("Make it shorter")
    p.wait("app.editor.blocks().at(-1).runs[0]?.text === 'Shorter.'")
    equal("the selection is rewritten", [p.js("asked"), p.texts()[0]], [["Make it shorter"], "A first line"])

    p.js("app.view.set('selbar', '0')")
    p.js("app.editor.focus()")
    p.key("Shift+Home")
    p.wait("new Promise(r => setTimeout(r, 400)).then(() => true)")
    check("it can be switched off", not bar())
    p.js("app.show('settings/look')")
    check("in Settings > Look", not p.is_checked(".settings input#selection-bar"))
    p.close()


def test_microphone_states(open_page):
    p = open_page()
    p.new_doc("text")
    state = lambda: p.get_attribute("#dictate", "data-state")
    label = lambda: p.inner_text("#mic-label")
    moving = "document.getAnimations().filter(a => a.playState === 'running' && a.effect.getTiming().iterations === Infinity).length"
    p.wait(moving + " === 0")
    check("nothing moves when idle", True)
    p.click("#dictate")
    p.js("app.emit('instruction', true)")
    equal("an instruction is being listened for", [state(), "instruction" in label()], ["instruction", True])
    p.js("app.emit('instruction', false)")
    p.js("app.run('read_aloud', { scope: 'here' })")
    equal("paused while reading", [state(), label()], ["paused", "Paused while reading aloud"])
    p.click("#pause")
    equal("listening while the reading waits", state(), "listening")
    p.click("#stop")
    p.js("voice.say({ level: 1 })")
    ring = "getComputedStyle(document.querySelector('#level'), '::before').transform"
    p.wait(ring + " !== 'none'")
    p.emulate_media(reduced_motion="reduce")
    still = p.js(ring)
    p.js("voice.say({ level: 0 })")
    equal("with reduced motion the ring stays still", p.js(ring), still)
    p.js("voice.say({ state: 'thinking' })")
    equal("and nothing turns", p.js(moving), 0)
    p.emulate_media(reduced_motion="no-preference")
    p.wait(moving + " === 1")
    check("thinking turns", True)
    p.js("voice.say({ heard: 'just said' })")
    check("the words heard show", p.is_visible("#heard"))
    p.wait("document.querySelector('#heard').hidden", timeout=10)
    check("and go again", True)
    p.close()


def test_progress(open_page):
    p = open_page()
    p.new_doc("one two three")
    today = "Object.values(JSON.parse(app.prefs.get('progress') || '{}')).at(-1)"
    p.wait(today + " === 3")
    check("typed words count", True)
    p.js("app.editor.insertDictated(' Four five.')")
    p.wait(today + " === 5")
    check("dictated words count", True)
    p.js("""() => { const data = new DataTransfer(); data.setData('text/plain', ' many pasted words here');
        document.querySelector('.vi-page').dispatchEvent(new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true })) }""")
    p.wait("document.querySelector('#count').textContent === '9 words'")
    equal("pasted ones do not", p.js(today), 5)
    p.js("app.prefs.set('goal', 5)")
    p.focus("#count")
    p.key("Enter")
    text = p.inner_text("#progress")
    check("the pop-over tells about today", all(w in text for w in ("5 of 5 words", "Last two weeks: 5 words", "9 words", "1 min read")) and "false" not in text, text)
    equal("fourteen days, today's goal met", [p.locator(".chart span").count(), p.locator(".chart span.met").count()], [14, 1])
    check("the picture has a name", "5 words on 1 day" in p.get_attribute(".chart", "aria-label"))
    p.shot("progress")
    p.key("Escape")
    check("Esc closes it", not p.is_visible("#progress"))
    p.close()


# WCAG AA: 4.5 for text, 3 for symbols and marks of controls.
CONTRAST = r"""() => {
    const probe = document.body.appendChild(document.createElement('i'));
    const light = (name) => {
        probe.style.color = `var(--${name})`;
        const [r, g, b] = getComputedStyle(probe).color.match(/[\d.]+/g).map((c) => (c /= 255) <= 0.04045 ? c / 12.92 : ((+c + 0.055) / 1.055) ** 2.4);
        return 0.2126 * r + 0.7152 * g + 0.0722 * b;
    };
    const pairs = [];
    for (const back of ['back', 'bar', 'field', 'page', 'soft']) for (const fore of ['text', 'muted']) pairs.push([fore, back, 4.5]);
    for (const back of ['back', 'bar', 'field', 'page']) pairs.push(['accent', back, 4.5]);
    pairs.push(['on-accent', 'accent', 4.5], ['error', 'bar', 4.5], ['error', 'field', 4.5], ['page', 'error', 4.5],
        ['field-edge', 'field', 3], ['field-edge', 'bar', 3], ['field-edge', 'back', 3],
        ['text', 'highlight', 4.5], ['page', 'live', 3], ['live', 'page', 3], ['accent', 'soft', 3]);
    const bad = pairs.map(([fore, back, want]) => {
        const [a, b] = [light(fore), light(back)].sort((x, y) => y - x);
        return [fore, back, +((a + 0.05) / (b + 0.05)).toFixed(2), want];
    }).filter(([, , got, want]) => got < want);
    probe.remove();
    return bad;
}"""


def test_contrast(open_page):
    p = open_page()
    for theme in ("light", "dark", "sepia"):
        p.js("(t) => app.view.set('theme', t)", theme)
        equal(f"{theme}: every colour pair is readable", p.js(CONTRAST), [])
    p.close()


def test_page_zoom(open_page):
    """The magnifier in the status bar."""
    p = open_page()
    check("nothing to zoom without a document", not p.is_visible("#zoombar"))
    p.new_doc("\n".join(f"Paragraph {i} with a few words in it." for i in range(120)))
    p.saved()
    zoom = "document.querySelector('#mount').style.zoom"
    state = lambda: [p.js(zoom), p.inner_text("#zoombar .percent"), p.input_value("#zoombar input")]
    equal("at first", state(), ["1", "100 %", "100"])
    p.click("#zoombar [aria-label='Larger page']")
    equal("plus", state(), ["1.1", "110 %", "110"])
    p.click("#zoombar [aria-label='Smaller page']")
    p.click("#zoombar [aria-label='Smaller page']")
    p.shot("zoom")
    equal("minus", state(), ["0.9", "90 %", "90"])
    middle = """(() => { const f = document.querySelector('#scroll').getBoundingClientRect();
        return [...document.querySelectorAll('.vi-page > *')].findIndex(e => e.getBoundingClientRect().bottom >= f.top + f.height / 2) })()"""
    p.js("document.querySelector('#scroll').scrollTop = 1500")
    before = p.js(middle)
    p.fill("#zoombar input", "200")
    equal("the slider", state(), ["2", "200 %", "200"])
    check("what is in the middle stays there", abs(p.js(middle) - before) <= 1, [before, p.js(middle)])
    p.hover("#mount")
    p.js("""document.querySelector('#scroll').dispatchEvent(new WheelEvent('wheel', { deltaY: -100, ctrlKey: true, bubbles: true, cancelable: true }))""")
    equal("Ctrl and the wheel", state(), ["2.1", "210 %", "210"])
    p.js("app.show('settings/look')")
    equal("the settings show it too", [p.input_value("#zoom"), p.js("document.querySelector('#zoom').selectedOptions[0].text")], ["2.1", "210 %"])
    p.button("Done")
    p.reload()
    p.ready()
    p.wait(f"{zoom} === '2.1'")
    p.js("app.run('set_option', { option: 'zoom', value: 'larger' })")
    equal("by voice from there to the next in the list", state(), ["2.5", "250 %", "250"])
    p.click("#zoombar .percent")
    equal("the percentage goes back", state(), ["1", "100 %", "100"])
    p.fill("#zoombar input", "300")
    equal("no further", p.get_attribute("#zoombar [aria-label='Larger page']", "aria-disabled"), "true")
    p.js("document.querySelector(\"#zoombar [aria-label='Larger page']\").click()")
    equal("at the end", state(), ["3", "300 %", "300"])
    p.close()


def test_small_and_large(open_page):
    p = open_page(width=360, height=740)
    outside = """[...document.querySelectorAll('#top button, #status button, #dock button, #empty button, #formatbar button, #selbar')]
        .filter(e => e.offsetParent && !e.closest('#tabs, #selbar'))
        .map(e => [e.id || e.title || e.textContent, Math.round(e.getBoundingClientRect().left), Math.round(e.getBoundingClientRect().right)])
        .filter(([, left, right]) => right > innerWidth || left < 0)
        .concat(document.documentElement.scrollWidth > innerWidth ? [['the page', 0, document.documentElement.scrollWidth]] : [])"""
    p.wait("Boolean(document.querySelector('.welcome'))")
    equal("the start page fits 360 px", p.js(outside), [])
    p.new_doc("Some words to select here")
    p.saved()
    p.key("Shift+Home")
    p.wait("!document.querySelector('#selbar').hidden")
    equal("a document fits 360 px", p.js(outside), [])
    p.js("document.head.append(Object.assign(document.createElement('style'), { textContent: '#top *, #status *, #dock *, #formatbar * { letter-spacing: 0.06em }' }))")
    equal("also with the wider letters of other systems", p.js(outside), [])
    check("and so does the bar", p.js("(() => { const r = document.querySelector('#selbar').getBoundingClientRect(); return r.left >= 0 && r.right <= innerWidth })()"))
    p.click("#count")
    check("and the pop-over", p.js("(() => { const r = document.querySelector('#progress').getBoundingClientRect(); return r.left >= 0 && r.right <= innerWidth && r.top >= 0 })()"))
    p.key("Escape")
    p.shot("360")
    # 200 % zoom of a small laptop, and a very wide screen.
    for width, height in ((640, 400), (3440, 1300)):
        p.set_viewport_size({"width": width, "height": height})
        equal(f"fits {width} × {height}", p.js(outside), [])
    p.close()


def test_cards_beside_a_review(open_page):
    p = open_page(width=1100, height=800)
    p.new_doc("text")
    p.js("""() => { for (const n of [1, 2, 3]) app.message(`Card ${n} says something that needs two lines in such a window, or three.`, { sticky: true, actions: [{ label: 'Undo', run() {} }] });
        const review = Object.assign(document.createElement('section'), { className: 'review' });
        review.append(Object.assign(document.createElement('p'), { className: 'review-text', textContent: 'New words. '.repeat(400) }));
        document.body.append(review) }""")
    p.wait("document.querySelectorAll('.toast').length === 3 && document.getAnimations().every(a => a.playState !== 'running')")
    boxes = p.js("['.review', '#toasts'].map(q => { const { left, right, top, bottom } = document.querySelector(q).getBoundingClientRect(); return { left, right, top, bottom } })")
    a, b = boxes
    check("a rewrite to decide on does not lie over the cards",
          a["left"] >= b["right"] or b["left"] >= a["right"] or a["top"] >= b["bottom"] or b["top"] >= a["bottom"], boxes)
    check("nor do they leave the window", b["top"] >= 0 and b["bottom"] <= 800, boxes)
    p.shot("cards-and-review")
    p.close()


def overlap(a, b):
    return not (a["left"] >= b["right"] or b["left"] >= a["right"] or a["top"] >= b["bottom"] or b["top"] >= a["bottom"])


BOXES = """(q) => [...document.querySelectorAll(q)].filter(e => e.offsetParent !== null || getComputedStyle(e).position === 'fixed' && e.offsetHeight)
    .map(e => { const { left, right, top, bottom } = e.getBoundingClientRect(); return { left, right, top, bottom } })"""
SETTLED = "document.getAnimations().every(a => a.playState !== 'running')"


def test_cards_on_a_small_screen(open_page):
    for width, height in ((360, 740), (600, 425)):
        p = open_page(width=width, height=height)
        p.new_doc("Some words.")
        # The wider letters of other systems: the status bar then has two lines.
        p.js("document.head.append(Object.assign(document.createElement('style'), { textContent: '#status * { letter-spacing: 0.08em }' }))")
        p.js("""() => { for (const n of [1, 2, 3]) app.message(`Card ${n}: “delete the last sentence, she said” — Removed one sentence.`,
            { sticky: true, actions: [{ label: 'Undo', run() {} }, { label: 'Write it instead', run() {} }] }) }""")
        p.wait(SETTLED)
        cards = p.js(BOXES, ".toast")
        equal(f"{width} × {height}: only the newest card is shown", len(cards), 1)
        check(f"{width} × {height}: with the count of the others", p.is_visible(".toast .more:visible") and "2" in p.inner_text(".toast .more:visible"))
        page = p.js(BOXES, "main")[0]
        check(f"{width} × {height}: most of the page stays free", cards[0]["bottom"] - cards[0]["top"] < (page["bottom"] - page["top"]) / 2, [cards, page])
        mic = p.js(BOXES, "#dictate")[0]
        check(f"{width} × {height}: and so does the microphone", not overlap(cards[0], mic), [cards, mic])
        p.key("F6")
        p.key("F6")
        check(f"{width} × {height}: the older ones are reached", "Card 2" in p.js("document.activeElement.closest('.toast')?.textContent || ''"))
        p.click(".toast .more:visible")
        check(f"{width} × {height}: also by the count", "Card 1" in p.inner_text(".toast:visible"), p.inner_text(".toast:visible"))
        p.js("""() => { const review = Object.assign(document.createElement('section'), { className: 'review' });
            const buttons = Object.assign(document.createElement('div'), { className: 'review-buttons' });
            buttons.append(...['Try again', 'Keep the old', 'Use it'].map(t => Object.assign(document.createElement('button'), { textContent: t })));
            review.append(Object.assign(document.createElement('p'), { className: 'review-text', textContent: 'New words. '.repeat(200) }), buttons);
            document.body.append(review) }""")
        p.wait(SETTLED)
        review, card, mic = [p.js(BOXES, q)[0] for q in (".review", ".toast", "#dictate")]
        check(f"{width} × {height}: the review covers no card", not overlap(review, card), [review, card])
        check(f"{width} × {height}: nor the microphone", not overlap(review, mic) and not overlap(card, mic), [review, card, mic])
        check(f"{width} × {height}: all inside the window", all(b["top"] >= 0 and b["bottom"] <= height and b["left"] >= 0 and b["right"] <= width for b in (review, card)), [review, card])
        p.shot(f"cards-{width}")
        p.close()


def test_settings_tabs_on_a_narrow_screen(open_page):
    p = open_page(width=360, height=740)
    p.js("app.show('settings/models')")
    p.wait("Boolean(document.querySelector('.settings nav button'))")
    p.wait(SETTLED)
    out = p.js("""[...document.querySelectorAll('.settings nav button')].filter(b => { const r = b.getBoundingClientRect(),
        d = b.closest('dialog').getBoundingClientRect(); return r.left < d.left || r.right > d.right || !r.width }).map(b => b.textContent)""")
    equal("every part of the settings is in view", out, [])
    p.close()


def test_messages_and_long_titles(open_page):
    p = open_page(width=600, height=800)
    p.new_doc("a", title="A very long title of a chapter that does not fit anywhere at all")
    p.js("() => { app.message('Closed the document', { sticky: true }); app.message('This one is much longer. '.repeat(6), { sticky: true }) }")
    p.set_viewport_size({"width": 1280, "height": 800})
    p.wait(SETTLED)
    boxes = p.js(BOXES, ".toast")
    equal("messages are equally wide", len({round(b["right"] - b["left"]) for b in boxes}), 1)
    lines = p.js("""[...document.querySelectorAll('.toast')].map(t => t.querySelector('[aria-label="Close message"]').getBoundingClientRect().top
        < t.querySelector('span').getBoundingClientRect().bottom)""")
    equal("the × is beside the words", lines, [True, True])
    p.js("app.sidebar.show('library')")
    p.wait("Boolean(document.querySelector('#library .name'))")
    check("a cut title ends in …", p.js("""[...document.querySelectorAll('#library .name, #library .name *')].some(e =>
        e.scrollWidth > e.clientWidth && getComputedStyle(e).textOverflow === 'ellipsis' && getComputedStyle(e).display !== 'flex')"""))
    p.close()


def test_the_active_tab_is_in_view(open_page):
    p = open_page(width=1280, height=800)
    for n in range(5):
        p.new_doc("a", title=f"Chapter {n}, with a rather long title")
    inside = """(() => { const tabs = document.querySelector('#tabs').getBoundingClientRect(),
        x = document.querySelector('#tabs .tab.on .shut').getBoundingClientRect(), t = document.querySelector('#tabs .tab.on').getBoundingClientRect();
        return t.left >= tabs.left - 1 && t.right <= tabs.right + 1 && x.width > 0 })()"""
    p.set_viewport_size({"width": 600, "height": 800})
    p.wait(inside)
    check("after the window got narrow", True)
    p.js("app.docs.show(app.docs.tabs[0].id)")
    p.js("app.docs.show(app.docs.tabs.at(-1).id)")
    p.js("app.docs.setTitle(app.docs.current.id, 'An even longer title than the one before, to widen the tab')")
    p.wait("document.querySelector('#tabs .tab.on').textContent.includes('to widen the tab')")
    p.wait(inside)
    check("after its title grew", True)
    p.set_viewport_size({"width": 360, "height": 740})
    p.wait(inside)
    check("also on a phone", True)
    p.close()


def test_prefs_survive_a_quick_reload(open_page):
    p = open_page()
    refuse = lambda route: route.abort() if route.request.method == "PATCH" else route.continue_()
    p.context.route("**/api/prefs", refuse)
    p.js("() => { app.view.set('theme', 'sepia'); app.view.set('theme', 'dark'); app.view.set('selbar', '0') }")
    p.reload()
    equal("what did not reach the server is not forgotten", p.js("['theme', 'selbar'].map(app.prefs.get)"), ["dark", "0"])
    p.context.unroute("**/api/prefs", refuse)
    p.reload()
    p.wait("fetch('/api/prefs', {headers: {'x-vocalink': sessionStorage.getItem('vocalink.secret')}}).then(r => r.json()).then(({ prefs }) => prefs?.theme === 'dark' && prefs.selbar === '0')")
    check("and reaches it the next time", True)
    p.close()


def test_prefs(open_page):
    """Another port is another page to the browser: what it remembers is the server's."""
    p = open_page()
    check("the microphone can be had at this address", p.js("isSecureContext && Boolean(navigator.mediaDevices?.getUserMedia)"))
    p.js("app.view.set('theme', 'dark')")
    def stored(context, base, theme):
        end = time.time() + 10
        while (context.request.get(base + "/api/prefs").json()["prefs"] or {}).get("theme") != theme:
            if time.time() > end:
                raise TimeoutError(f"the server has no theme {theme}")
            time.sleep(0.05)

    stored(p.context, p.base, "dark")
    # A browser context of its own has nothing stored, as at another address.
    other = open_page(color_scheme="light")
    equal("found again", [other.js("app.prefs.get('theme')"), other.js("document.documentElement.dataset.theme")], ["dark", "dark"])
    # What an older start left in the browser is taken over, once.
    tmp = Path(tempfile.mkdtemp(prefix="vocalink-prefs-"))
    server, port = start_server(tmp)
    try:
        context = p.context.browser.new_context()
        session.sign_in(context, f"{address(port)}/?k={(tmp / 'data' / 'session').read_text()}")
        context.add_init_script("if (!sessionStorage.seen) { localStorage.setItem('vocalink.theme', 'sepia'); sessionStorage.seen = 1; }")
        page = context.new_page()
        page.goto(f"{address(port)}/?k={(tmp / 'data' / 'session').read_text()}")
        page.wait_for_selector("body[data-ready]")
        stored(context, address(port), "sepia")
        check("what the browser held is taken over", True)
        context.close()
    finally:
        server.kill()
        server.wait()
        shutil.rmtree(tmp, ignore_errors=True)
    p.close()
    other.close()


def test_screens(open_page):
    for theme, scheme in (("light", "light"), ("dark", "dark"), ("sepia", "light")):
        p = open_page(color_scheme=scheme)
        if theme == "sepia":
            p.js("app.view.set('theme', 'sepia')")
        p.shot(f"{theme}-empty")
        p.new_doc(title="The Secret Garden")
        p.type("Chapter One")
        p.key("Control+Alt+1")
        p.key("End")
        p.key("Enter")
        p.type("“It was a nightmare,” they said. The door was open. Nobody answered, and the harbour stayed quiet until morning.")
        p.saved()
        p.shot(f"{theme}-rich")
        if theme != "sepia":
            p.new_doc(mode="markdown", title="Notes")
            for line in ("# Shopping", "", "Some **bold** and *italic* words.", "", "- milk", "- [ ] bread", "", "> A quotation."):
                p.type(line)
                p.key("Enter", 20)
            p.js("app.sidebar.show('library')")
            p.shot(f"{theme}-markdown")
            p.set_viewport_size({"width": 720, "height": 760})
            p.js("app.sidebar.toggle()")
            p.shot(f"{theme}-narrow")
            check(f"{theme}: nothing is cut off at 720 px", p.js("document.documentElement.scrollWidth <= innerWidth && [...document.querySelectorAll('#top button, #status button, #dictate')].filter(e => e.offsetParent && !e.closest('#tabs')).every(e => e.getBoundingClientRect().right <= innerWidth)"))
            p.key("Control+Comma")
            p.shot(f"{theme}-narrow-settings")
        p.close()
    check("screenshots saved", len(list(SCREENS.glob("*.png"))) >= 8)


# ------------------------------------------------------------------ nothing is lost, and the rest of round 3

# A microphone the test speaks into: blocks of samples, as the recorder sends them.
# (On the prototype: WebKit forgets what is put on navigator.mediaDevices itself.)
MIC = """MediaDevices.prototype.getUserMedia = async () => ({ getTracks: () => [], getAudioTracks: () => [window.track = {}] });
AudioContext.prototype.createMediaStreamSource = () => ({ connect() {} });
window.AudioWorkletNode = class { constructor() { window.mic = this; this.port = {}; } connect() {} };"""
# Stretches of [seconds, loudness].
SPEAK = """(parts) => { const rate = new AudioContext().sampleRate, n = Math.round(rate / 10);
  for (const [seconds, level] of parts) for (let i = 0; i < seconds * 10; i++)
    mic.port.onmessage({ data: Float32Array.from({ length: n }, (_, k) => level * Math.sin(k)) }); }"""


def real_voice(open_page):
    """The real voice modules, with a microphone of the test's."""
    p = open_page()
    p.context.unroute("**/js/voice/*.js")
    p.context.add_init_script(MIC)
    p.fake.speech[0]["downloaded"] = True
    p.reload()
    return p


def held(p, pattern):
    """Requests to `pattern` that wait until the test lets them go."""
    waiting = []
    p.context.route(pattern, waiting.append)
    return waiting


def until(p, ready, what):
    end = time.time() + 10
    while not ready():
        if time.time() > end:
            raise TimeoutError(what)
        p.wait_for_timeout(50)


def test_typed_while_closing(open_page):
    p = open_page()
    path = server_dir / "slow.txt"
    path.write_text("Old.\n")
    p.open_outside(path)
    p.js("app.editor.focus()")
    p.key("Control+End")
    p.type("First.")
    saving = held(p, "**/api/docs/*/save")
    p.key("Control+w")
    p.button("Save")
    until(p, lambda: saving, "the file is being written")
    p.type("Meanwhile.")
    saving.pop().continue_()
    p.wait("Boolean(document.querySelector('dialog[open]'))")
    check("typed while the file was written: asked again", "Save the changes" in p.dialog(), p.dialog())
    p.context.unroute("**/api/docs/*/save")
    p.button("Save")
    p.wait("app.docs.tabs.length === 0")
    check("and it is in the file", "Meanwhile." in path.read_text(), path.read_text())

    id = p.new_doc("kept words", title="Draft")
    keeping = held(p, "**/api/docs/*/keep")
    p.key("Control+w")
    p.button("Keep in VocalInk")
    until(p, lambda: keeping, "kept")
    p.type(" and more")
    keeping.pop().continue_()
    p.wait("app.docs.tabs.length === 0")
    doc = p.context.request.get(f"{p.base}/api/docs/{id}").json()
    equal("typed while it was kept: stored before it goes", doc["blocks"][0]["runs"][0]["text"], "kept words and more")
    p.close()


def test_trashed_in_another_window(open_page):
    p = open_page()
    id = p.new_doc("words", title="Gone")
    p.saved()
    p.context.request.delete(f"{p.base}/api/docs/{id}", headers=WRITE)
    p.errors.clear()
    p.type(" and more")
    p.wait("app.docs.current.title === 'Gone (copy)' && app.docs.stored")
    equal("what is on the page is saved as a copy", p.stored(), ["words and more"])
    p.errors.clear()
    p.close()


def test_damaged_while_open(open_page):
    p = open_page()
    id = p.new_doc("words", title="Hurt")
    p.saved()
    [path] = [f for f in (server_dir / "data").rglob(f"{id}.json") if "versions" not in str(f)]
    path.write_text("{ not a document")
    p.type(" and more")
    p.wait("app.docs.current.title === 'Hurt (copy)' && app.docs.stored")
    equal("what is on the page is saved as a copy", p.stored(), ["words and more"])
    check("and it says why", "copy of this document is damaged" in p.toasts() and "another window" not in p.toasts(), p.toasts())
    path.unlink()
    p.close()


def test_a_recording_is_written_once(open_page):
    p = real_voice(open_page)
    id = p.new_doc("Mine.", title="Talk")
    listed = [{"doc": id, "n": 7, "title": "Talk", "at": 0, "seconds": 2, "state": "waiting"}]
    p.context.route("**/api/recordings", lambda r: r.fulfill(json=listed))
    p.context.route("**/api/docs/*/recordings/done", lambda r: r.fulfill(json={}))
    asked = held(p, "**/api/transcribe?*")
    show = lambda: (p.js("app.run('recordings')"), p.wait("Boolean(document.querySelector('.kept li .actions'))"))
    answer = lambda: asked.pop().fulfill(json={"text": "Hello there.", "raw": "Hello there.", "action": None, "warning": None})
    again = ".kept button:text-is('Try again')"
    show()
    p.click(again)
    until(p, lambda: asked, "asked")
    check("it is seen to work", "Writing down the recording…" in p.toasts(), p.toasts())
    show()
    check("the list says so, and offers no second time", "Being written down now" in p.dialog() and p.locator(again).count() == 0, p.dialog())
    p.button("Close")
    twice = "(id) => app.dictation.again(id, 'en', 7, () => (window.twice = true)).then(() => '', (e) => e.message)"
    check("nor does a list that is older", "already" in p.js(twice, id))
    answer()
    p.wait("app.editor.blocks().length === 2")
    equal("its words are there once", p.texts(), ["Mine.", "Hello there."])
    check("also when the server still lists it", "in the document already" in p.js(twice, id) and not p.js("window.twice"))
    check("the progress goes", "Writing down" not in p.toasts(), p.toasts())

    # Passages of the microphone, still on their way.
    p.context.route("**/api/docs/*/recordings", lambda r: r.fulfill(json={"n": 8, "stored": True}))
    listed[0]["n"] = 8
    p.js("app.dictation.start()")
    p.js(SPEAK, [[1, 0.3]])
    p.js("app.dictation.stop()")
    until(p, lambda: asked, "dictated")
    show()
    check("a passage on its way is not offered", p.locator(again).count() == 0, p.dialog())
    p.button("Close")
    asked.pop().fulfill(status=400, json={"error": "it broke", "code": None})
    p.wait("document.querySelector('#toasts').textContent.includes('it broke')")
    show()
    p.click(again)
    until(p, lambda: asked, "tried from the list")
    check("its card cannot write it a second time", "Try again" not in p.inner_text("#toasts"), p.inner_text("#toasts"))
    answer()
    p.wait("!app.dictation.busy && app.editor.blocks().length === 3")
    equal("once", p.texts(), ["Mine.", "Hello there.", "Hello there."])
    p.errors.clear()
    p.close()


def test_recordings_are_stored_first(open_page):
    p = real_voice(open_page)
    p.new_doc(title="Talk")
    stored, asked, done = [], [], []
    answers = {"store": [500], "text": [{"text": "Hello there.", "raw": "Hello there."}, {"text": "", "raw": "", "empty": True}]}

    def store(route):
        if answers["store"]:
            return route.fulfill(status=answers["store"].pop(), json={"error": "The disk is full.", "code": None})
        stored.append(len(route.request.post_data_buffer))
        route.fulfill(json={"n": len(stored), "stored": True})

    def transcribe(route):
        asked.append((route.request.url, route.request.post_data))
        route.fulfill(json={"action": None, "warning": None, **answers["text"].pop(0)})

    p.context.route("**/api/docs/*/recordings", store)
    p.context.route("**/api/docs/*/recordings/done", lambda r: (done.extend(r.request.post_data_json["done"]), r.fulfill(json={})))
    p.context.route("**/api/transcribe?*", transcribe)
    say = lambda parts: (p.js("app.dictation.start()"), p.js(SPEAK, parts), p.js("app.dictation.stop()"))
    say([[1, 0.3]])
    p.wait("document.querySelector('#toasts').textContent.includes('Try again')")
    text = p.toasts()
    check("not stored: not said to be kept", "only in this window" in text and "kept" not in text, text)
    equal("nothing is written down before it is stored", asked, [])
    p.locator(".toast [aria-label='Close message']").click()
    check("closing the message does not drop the sound", p.js("app.dictation.holding === 1 && !dispatchEvent(new Event('beforeunload', {cancelable: true}))"))
    p.js("app.dictation.retry()")
    p.wait("app.editor.blocks()[0].runs[0]?.text === 'Hello there.'")
    until(p, lambda: done, "said to be written")
    check("stored, then written down by its number, without the sound", len(stored) == 1 and "n=1" in asked[0][0] and asked[0][1] is None, asked)
    equal("and called done", done, [1])
    say([[1, 0.3]])
    p.wait("document.querySelector('#toasts').textContent.includes('no words to write down')")
    equal("a passage without words says so, and stays", done, [1])

    stored.clear()
    answers["text"] += [{"text": "One.", "raw": "One."}, {"text": "Two.", "raw": "Two."}, {"text": "Three.", "raw": "Three."}]
    # Short breaks between words, as speech has, and one softer stretch at 18 s.
    words = lambda n: [[0.9, 0.3], [0.1, 0.002]] * n
    say(words(18) + [[0.4, 0.02]] + words(21))
    until(p, lambda: len(stored) >= 2, "cut")
    seconds = (stored[0] - 44) / 32000
    check("speech without a pause is cut at its quietest moment", 17.9 < seconds < 18.6, [seconds, stored])
    p.wait("!app.dictation.busy")

    # Later, from the list of those not written down.
    id = p.doc()["id"]
    p.new_doc("Elsewhere.", title="Other")
    p.context.route("**/api/recordings", lambda r: r.fulfill(json=[{"doc": id, "n": 7, "title": "Talk", "at": 0, "seconds": 2, "state": "failed"}]))
    answers["text"][:] = [{"text": "Found again.", "raw": "Found again."}]
    p.js("app.sidebar.show('library')")
    p.click("#unwritten")
    p.click(".kept button:text-is('Try again')")
    p.wait("app.docs.current.title === 'Talk' && app.editor.blocks().at(-1).runs[0]?.text === 'Found again.'")
    until(p, lambda: done[-1] == 7, "said to be written")
    check("written at the end of its own document", "n=7" in asked[-1][0], asked[-1])
    p.errors.clear()
    p.close()


def test_a_muted_microphone_is_said(open_page):
    p = real_voice(open_page)
    p.new_doc()
    p.js("app.dictation.start()")
    muted = "document.querySelector('#toasts').textContent.includes('muted the microphone')"
    p.js("track.onmute?.()")
    check("muted by the computer: said", p.js(muted), p.toasts())
    p.js("track.onunmute?.()")
    check("until it is heard again", not p.js(muted), p.toasts())
    p.js("track.onmute?.()")
    p.js("app.dictation.stop()")
    check("or dictation ends", not p.js(muted), p.toasts())
    p.close()


def test_words_wait_behind_a_rewrite(open_page):
    p = real_voice(open_page)
    p.fake.assistant[0]["downloaded"] = True
    p.js("app.refreshEngines()")
    p.new_doc("Send me the file.", title="Letter")
    n, texts = [0], ["Make this friendlier, please.", "And thank you."]

    def store(route):
        n[0] += 1
        route.fulfill(json={"n": n[0], "stored": True})

    p.context.route("**/api/docs/*/recordings", store)
    p.context.route("**/api/docs/*/recordings/done", lambda r: r.fulfill(json={}))
    p.context.route("**/api/assistant/prepare", lambda r: r.fulfill(json={}))
    p.context.route("**/api/assistant/jobs/*", lambda r: r.fulfill(json={}))
    p.context.route("**/api/transcribe?*", lambda r: r.fulfill(json=(lambda t: {"text": t, "raw": t, "action": None, "warning": None})(texts.pop(0))))
    p.context.route("**/api/assistant", lambda r: r.fulfill(json={"warning": None, "calls": [
        {"tool": "rewrite", "args": {"target": {"unit": "paragraph", "which": "current"}, "instruction": "friendlier"}}]}))
    writing = held(p, "**/api/assistant/write")
    p.js("app.dictation.start()")
    p.js(SPEAK, [[1, 0.3], [1.2, 0.001]])
    until(p, lambda: writing, "the rewrite was asked for")
    check("nothing waits: only that it works", "Working…" in p.toasts() and "dictate meanwhile" not in p.toasts(), p.toasts())
    p.js(SPEAK, [[1, 0.3], [1.2, 0.001]])
    p.wait("document.querySelector('#toasts').textContent.includes('Working… What you dictate meanwhile is kept, and written afterwards.')")
    check("something waits: said on the card", True)
    p.click(".toast button:text-is('Cancel')")
    p.wait("app.editor.blocks()[0].runs.map(r => r.text).join('').endsWith('And thank you.')")
    check("and it is written afterwards", "Working…" not in p.toasts(), p.toasts())
    p.js("app.dictation.stop()")
    p.close()


def test_sound_file_takes_the_cursor_first(open_page):
    p = real_voice(open_page)
    p.new_doc("Mine.", title="Mine")
    p.js("""() => { const decode = OfflineAudioContext.prototype.decodeAudioData;
        OfflineAudioContext.prototype.decodeAudioData = function (data) {
          return new Promise((go) => (window.decoded = () => go(decode.call(this, data)))); }; }""")
    p.set_input_files("#file", files=[{"name": "Long.wav", "mimeType": "audio/wav", "buffer": wav_bytes(1)}])
    p.button("Write it down")
    p.wait("Boolean(window.decoded)")
    equal("its document is there before the long reading", p.doc()["title"], "Long")
    p.js("decoded()")
    p.wait("!app.recording")
    equal("and goes again when the file has no sound", p.tabs(), ["Mine"])
    p.close()


def test_leaving_measures_bytes(open_page):
    p = open_page()
    p.new_doc()
    p.js("""() => { window.leaving = []; const api = app.api;
        app.api = (path, options) => (options?.method === 'PUT' && leaving.push(options.keepalive), api(path, options));
        app.editor.edit((tr) => { tr.insertText('ж'.repeat(40000)) }); dispatchEvent(new Event('pagehide')) }""")
    p.wait("app.docs.stored")
    equal("40,000 Cyrillic letters are more than a browser sends while leaving", p.js("leaving"), [False])
    p.close()


def test_a_damaged_document_is_listed(open_page):
    p = open_page()
    broken = {"id": "broken", "title": "", "damaged": True, "versions": 1}
    asked = []
    p.context.route("**/api/docs", lambda r: r.fulfill(json=[broken]) if r.request.method == "GET" else r.fallback())
    p.context.route("**/api/docs/broken/**", lambda r: (asked.append(r.request.method), r.fulfill(json=[5] if r.request.method == "GET" else {})))
    p.context.route("**/api/docs/broken", lambda r: r.fulfill(json={"id": "broken", "title": "Back", "mode": "rich", "rev": 1, "home": {"kind": "library"},
                                                                    "settings": {"lang": "en"}, "blocks": [{"style": "p", "runs": [{"text": "here"}]}]}))
    p.reload()
    p.js("app.sidebar.show('library')")
    p.wait("document.querySelector('#library').textContent.includes('A damaged document')")
    p.click("#library button:text-is('Bring back')")
    p.wait("app.docs.current?.title === 'Back'")
    equal("its newest version is brought back", asked[:2], ["GET", "POST"])
    p.close()


def test_reading_keeps_little_sound(open_page):
    p = real_voice(open_page)
    spoken = []
    silence = wav_bytes(0.02)
    p.context.route("**/api/speak", lambda r: (spoken.append(r.request.post_data_json["text"]), r.fulfill(body=silence, content_type="audio/wav")))
    p.new_doc("One. Two. Three. Four. Five. Six.")
    start = "app.editor.select({ from: 1 }); app.reading.start('here')"
    p.js(f"() => {{ {start} }}")
    p.wait("!app.reading.on")
    equal("each sentence once", len(spoken), 6)
    spoken.clear()
    # The last is held back, so that the first can be gone back to.
    last = []
    p.context.route("**/api/speak", lambda r: last.append(r) if r.request.post_data_json["text"] == "Six." and not last else r.fallback())
    p.js(f"() => {{ {start} }}")
    until(p, lambda: last, "the last sentence is asked for")
    p.wait_for_timeout(200)
    spoken.clear()
    p.js("app.reading.skip(-10)")
    last[0].fulfill(body=silence, content_type="audio/wav")
    p.wait("!app.reading.on")
    check("sound that was played is let go: it is made again", "One." in spoken, spoken)
    p.close()


def wav_bytes(seconds, rate=16000):
    data = bytes(int(rate * seconds) * 2)
    return (b"RIFF" + struct.pack("<I", 36 + len(data)) + b"WAVEfmt " + struct.pack("<IHHIIHH", 16, 1, 1, rate, rate * 2, 2, 16)
            + b"data" + struct.pack("<I", len(data)) + data)


KEPT = {
    "trash": [{"id": "a1", "title": "Old letter", "words": 12, "deleted": 1_700_000_000_000}, {"id": "b2", "title": "רשימה", "words": 1, "deleted": 1_700_000_000_000}],
    "recordings": [{"doc": "a1", "n": 3, "title": "Old letter", "at": 1_700_000_000_000, "seconds": 8.2, "state": "failed"}],
}


def kept_routes(p):
    seen = []
    kept = json.loads(json.dumps(KEPT))

    def answer(route):
        url, method = route.request.url.split("/api/")[1], route.request.method
        seen.append(f"{method} {url}")
        if method == "GET" and url in kept:
            return route.fulfill(json=kept[url])
        if url == "trash":
            kept["trash"].clear()
        elif url.startswith(("trash/", "docs/")):
            kept["trash"] = [d for d in kept["trash"] if d["id"] != url.split("/")[1]]
        elif method == "GET":
            return route.fulfill(body=wav_bytes(0.05), content_type="audio/wav")
        else:
            kept["recordings"].clear()
        route.fulfill(json={})

    for pattern in ("**/api/trash", "**/api/trash/*", "**/api/recordings", "**/api/recordings/**", "**/api/docs/*/untrash"):
        p.context.route(pattern, answer)
    return seen


def test_kept_lists(open_page):
    p = open_page()
    seen = kept_routes(p)
    p.js("app.sidebar.show('library')")
    p.click("#deleted")
    p.wait("document.querySelectorAll('.kept li .actions').length === 2")
    check("deleted documents with words", "Old letter" in p.dialog() and "12 words" in p.dialog(), p.dialog())
    equal("titles keep their direction", p.get_attribute(".kept li b", "dir"), "auto")
    p.click("[aria-label='Put back: Old letter']")
    p.wait("document.querySelectorAll('.kept li .actions').length === 1")
    check("put back", "POST docs/a1/untrash" in seen, seen)
    check("the keyboard stays in the list", p.js("Boolean(document.activeElement.closest('.kept li'))"))
    p.click("[aria-label='Delete for good: רשימה']")
    check("deleting for good asks", "cannot be undone" in p.dialog(), p.dialog())
    p.button("Cancel")
    check("Cancel keeps it", "DELETE trash/b2" not in seen, seen)
    p.click(".kept button:text-is('Delete all for good')")
    p.button("Delete all")
    p.wait("document.querySelector('.kept ul').textContent.includes('Nothing has been deleted')")
    check("emptied", "DELETE trash" in seen, seen)
    p.button("Close")
    check("the list closes", p.no_dialog(), p.js("document.querySelectorAll('dialog[open]').length"))

    p.key("Control+k")
    p.type("not written down")
    p.key("Enter")
    p.wait("Boolean(document.querySelector('.kept li .actions'))")
    equal("the palette opens only what was chosen", p.locator("dialog[open]").count(), 1)
    check("recordings, from the palette", "Could not be written down" in p.dialog() and "8 seconds" in p.dialog(), p.dialog())
    p.click(".kept button:text-is('Play')")
    until(p, lambda: "GET recordings/a1/3" in seen, "played")
    p.click(".kept button:text-is('Delete')")
    p.click("dialog[open] >> nth=-1 >> button:text-is('Delete')")
    p.wait("document.querySelector('.kept ul').textContent.includes('Every recording is written down')")
    check("deleted", "DELETE recordings/a1/3" in seen, seen)
    p.close()


def test_damaged_in_the_trash(open_page):
    p = open_page()
    lost = {"title": "", "words": 0, "deleted": 1_700_000_000_000, "damaged": True}
    p.context.route("**/api/trash", lambda r: r.fulfill(json=[{"id": "a1", "versions": 2, **lost}, {"id": "b2", "versions": 0, **lost}]))
    p.context.route("**/api/docs/a1/untrash", lambda r: r.fulfill(json={}))
    p.js("app.run('trash')")
    p.wait("document.querySelectorAll('.kept li .actions').length === 2")
    text = p.dialog()
    check("not told as empty", "0 words" not in text and "Untitled" not in text, text)
    check("but what is left of it", "It cannot be read, but 2 earlier versions can" in text and "has no earlier version" in text, text)
    p.locator("[aria-label='Put back: A damaged document']").first.click()
    p.wait("document.querySelector('#toasts').textContent.includes('Bring back')")
    check("put back, it says how to see its words", p.locator(".toast button:text-is('Open')").count() == 0, p.toasts())
    p.close()


def test_kept_screens(open_page):
    for name, options, size in (("light", {}, None), ("dark", {"color_scheme": "dark"}, None), ("sepia", {}, None),
                                ("narrow", {"width": 360, "height": 740}, None), ("forced", {"forced_colors": "active"}, None)):
        p = open_page(**options)
        if name == "sepia":
            p.js("app.view.set('theme', 'sepia')")
        kept_routes(p)
        p.js("app.sidebar.show('library')")
        p.shot(f"{name}-library-kept")
        for which, button in (("trash", "deleted"), ("recordings", "unwritten")):
            p.click(f"#{button}")
            p.wait("Boolean(document.querySelector('.kept li .actions'))")
            check(f"{name}: {which} fits", p.js("[...document.querySelectorAll('.kept button')].every(b => { const r = b.getBoundingClientRect(); return r.left >= 0 && r.right <= innerWidth })"))
            p.shot(f"{name}-{which}")
            p.button("Close")
        p.close()


def test_messages_stay_usable(open_page):
    p = open_page()
    p.pg.clock.install()
    p.reload()
    p.js("app.changeSettings({ phrases: [{ say: 'sign off', write: 'Kind regards' }] })")
    p.js("app.show('settings/voice')")
    p.click(".phrases button:text-is('Delete')")
    p.click(".toast button:text-is('Undo')", timeout=3000)
    p.wait("app.settings.phrases.length === 1")
    check("Undo can be pressed while a dialog is open", p.is_visible("dialog.settings"))
    p.button("Done")
    check("the cards outlive the dialog", p.js("document.querySelector('#toasts').parentNode === document.body"))

    p.js("""() => { window.pressed = 0; app.message('Only here: the words', { kind: 'error', actions: [{ label: 'Copy', run: () => pressed++ }] });
        for (const n of [1, 2, 3, 4, 5]) app.message('Message ' + n, { sticky: true }) }""")
    check("a card with something to press is not pushed out", "Only here" in p.toasts() and "Message 5" in p.toasts(), p.toasts())
    p.js("document.querySelector('#toasts').replaceChildren()")

    p.js("() => { app.message('Held', { actions: [{ label: 'Undo', run() {} }] }) }")
    p.pg.focus(".toast button:text-is('Undo')")
    p.pg.clock.run_for(20000)
    check("the time stops while the keyboard is on it", "Held" in p.toasts(), p.toasts())
    p.js("document.activeElement.blur()")
    p.pg.hover(".toast > span")
    p.pg.clock.run_for(20000)
    check("and while the pointer is", "Held" in p.toasts(), p.toasts())
    p.pg.mouse.move(2, 2)
    p.pg.clock.run_for(20000)
    check("then it goes", "Held" not in p.toasts(), p.toasts())
    p.close()


def test_progress_keeps_focus_and_fields(open_page):
    p = open_page()
    p.new_doc()
    p.fake.speech[0].update(downloaded=True)
    p.fake.speech[1].update(progress=100_000_000)
    p.js("app.refreshEngines()")
    p.js("app.show('settings/models')")
    delete = '.model[data-id="speech-best"] button.danger-text'
    p.wait(f"Boolean(document.querySelector('{delete}'))")
    p.pg.focus(delete)
    p.fake.speech[1]["progress"] = 250_000_000
    p.wait("""document.querySelector('.model[data-id="speech-light"]').textContent.includes('50 %')""")
    equal("focus stays on Delete", p.js("document.activeElement.getAttribute('aria-label')"), "Delete Best speech")
    p.click(".settings nav >> text=Network & cloud")
    p.fill("#assistant-key", "sk-half")
    p.pg.focus(".settings .close")
    p.fake.speech[1]["progress"] = 300_000_000
    p.wait("app.engines.speech[1].progress === 300000000")
    equal("a half-typed key stays", p.input_value("#assistant-key"), "sk-half")
    p.button("Done")

    p.fake.speech[0].update(downloaded=False, progress=240_000_000)
    p.js("app.run('setup')")
    p.wait("Boolean(document.querySelector('dialog.setup[open]'))")
    p.button("Continue")
    p.wait("Boolean(document.querySelector('.setup .primary'))")
    p.click(".setup .primary")
    p.button("Just this once")
    p.wait("Boolean(document.querySelector('.setup progress'))")
    cancel = ".setup [data-id='speech-best'] button"
    p.pg.focus(cancel)
    p.fake.speech[0]["progress"] = 1_200_000_000
    p.js("app.refreshEngines()")
    p.wait("document.querySelector('.setup').textContent.includes('50 %')")
    equal("in the setup too", p.js("document.activeElement.getAttribute('aria-label')"), "Cancel Best speech")
    for _ in range(3):
        p.key("Escape")
    check("Esc three times does not end the first run", p.is_visible("dialog.setup"))
    p.close()


def test_a_fault_is_said_once(open_page):
    p = open_page()
    faults = ("app.on('selection', () => { null.x }); app.emit('selection')", "Promise.reject(new DOMException('full', 'QuotaExceededError'))",
              "setTimeout(() => { null.x }); setTimeout(() => { null.y }); Promise.reject(new Error('z'))")
    for n, fault in enumerate(faults):
        if n:
            p.errors.clear()
            p.reload()
        p.js("() => { " + fault + " }")
        p.wait("document.querySelector('#toasts').textContent.includes('Something went wrong inside VocalInk')")
        check("said: " + fault, True)
    p.wait_for_timeout(200)
    equal("one plain message", p.locator(".toast").count(), 1)
    equal("one line in the console of ours", len([e for e in p.errors if "VocalInk fault" in e]), 1)
    p.errors.clear()
    p.close()


def test_interface_size(open_page):
    p = open_page(width=1280, height=800)
    p.new_doc("Some words to see")
    p.js("app.show('settings/look')")
    p.select_option("#size", "2")
    p.wait("getComputedStyle(document.documentElement).zoom === '2'")
    inside = """(q) => [...document.querySelectorAll(q)].filter(e => e.checkVisibility()).filter(e => { const r = e.getBoundingClientRect();
        return r.left < -1 || r.right > innerWidth + 1 || r.top < -1 || r.bottom > innerHeight + 1 }).map(e => e.textContent || e.id)"""
    equal("200 %: the settings fit", p.js(inside, ".settings nav button, .settings .close, dialog.settings"), [])
    p.shot("size-200-settings")
    p.button("Done")
    equal("200 %: the bars and the microphone fit", p.js(inside, "#top > button, #status button, #dictate"), [])
    check("200 %: nothing sticks out sideways", p.js("document.documentElement.scrollWidth <= document.documentElement.clientWidth"))
    p.js("app.editor.focus()")
    p.key("Shift+Home")
    p.wait("!document.querySelector('#selbar').hidden")
    equal("200 %: the bar at selected text too", p.js(inside, "#selbar"), [])
    near = p.js("(() => { const a = getSelection().getRangeAt(0).getBoundingClientRect(), b = document.querySelector('#selbar').getBoundingClientRect(); return [a.top - b.bottom, b.top - a.bottom] })()")
    check("and beside the selection", any(0 <= gap < 40 for gap in near), near)
    p.shot("size-200")
    p.reload()
    equal("it is remembered", p.js("getComputedStyle(document.documentElement).zoom"), "2")
    p.close()


def test_for_every_eye_and_hand(open_page):
    p = open_page(forced_colors="active")
    p.new_doc("Words", title="One")
    p.new_doc("More words", title="Two")
    p.key("Shift+Home")
    p.click("#formatbar [data-mark=b]")
    p.wait("document.querySelector('#formatbar [data-mark=b]').getAttribute('aria-pressed') === 'true'")
    outline = lambda q: p.js("(q) => getComputedStyle(document.querySelector(q)).outlineStyle", q)
    equal("contrast theme: Bold on and Italic off look different", [outline("#formatbar [data-mark=b]"), outline("#formatbar [data-mark=i]")], ["solid", "none"])
    p.key("Control+k")
    equal("contrast theme: the chosen entry shows", outline(".palette li[aria-selected=true]"), "solid")
    p.key("Escape")
    p.key("Control+Shift+F")
    for bar, button in (("#formatbar", "#formatbar [data-mark=b]"), ("#status", "#language")):
        p.pg.focus(button)
        p.wait(f"getComputedStyle(document.querySelector('{bar}')).opacity === '1'", timeout=3)
        check(f"focus mode: {bar} shows while the keyboard is in it", True)
    p.key("Control+Shift+F")
    equal("the save status does not chatter", p.js("document.querySelector('#saved').closest('[role=status], [aria-live]')"), None)
    small = p.js("""[...document.querySelectorAll('#top button, #status button, #dock button')].filter(e => e.checkVisibility())
        .map(e => [e.ariaLabel || e.id || e.textContent, e.offsetWidth, e.offsetHeight]).filter(([, w, h]) => w < 24 || h < 24)""")
    equal("targets of 24 px", small, [])
    p.pg.focus("#tabs [aria-selected=true]")
    p.key("Alt+Shift+ArrowLeft")
    equal("a tab moves by keyboard", [p.tabs(), p.js("document.activeElement.textContent")], [["Two", "One"], "Two"])
    p.key("Control+k")
    p.type("move tab right")
    p.key("Enter")
    p.wait("app.docs.tabs[1].title === 'Two'")
    check("and from the palette", True)
    equal("titles keep their direction", p.get_attribute("#tabs .name span", "dir"), "auto")
    equal("the microphone says its state in its name only", p.get_attribute("#dictate", "aria-pressed"), None)
    p.js("() => void app.allowNetwork('words.example', 'Why.')")
    p.wait("Boolean(document.querySelector('dialog[open]'))")
    check("the network question is read with who sees the address",
          "words.example" in p.js("document.getElementById(document.querySelector('dialog[open]').getAttribute('aria-describedby'))?.textContent || ''"))
    p.button("Not now")
    accuracy = p.js("async () => { const m = await import('/js/shell/models.js'); return ['ja', 'en'].map(l => m.accuracy({ error_rate: 4 }, l)) }")
    equal("characters where characters are counted", accuracy, ["about 96 of 100 characters right", "about 96 of 100 words right"])
    p.close()


def test_spelling_and_version(open_page):
    p = open_page()
    window = [False]
    def settings(route):
        answer = route.fetch()
        route.fulfill(json={**answer.json(), "window": window[0], "version": "9.8.7"})
    p.context.route("**/api/settings", settings)
    p.reload()
    p.new_doc("words")
    spelling = "document.querySelector('#mount .vi-page').getAttribute('spellcheck')"
    equal("in a browser spelling is not checked", p.js(spelling), "false")
    p.new_doc("more", mode="markdown")
    equal("in the next document neither", p.js(spelling), "false")
    p.js("app.show('settings/look')")
    check("the setting names the risk", "send what you write to their maker" in p.dialog(), p.dialog())
    p.click("#spelling")
    p.wait(spelling + " === 'true'")
    check("on when asked for", True)
    check("the version is at the end of the settings", "VocalInk 9.8.7" in p.dialog(), p.dialog())
    p.click(".settings >> text=Releases page")
    p.wait("document.querySelectorAll('dialog[open]').length === 2")
    check("the releases page asks first", "github.com" in p.dialog() and "IP address" in p.dialog(), p.dialog())
    p.button("Not now")
    window[0] = True
    p.reload()
    equal("the app's window checks spelling", p.js(spelling), "true")
    p.close()


def main():
    global server_dir, server_port
    if not BINARY.exists():
        raise SystemExit(f"FAIL build first: {BINARY} is missing")
    names = [a for a in sys.argv[1:] if "/" not in a]
    assert all("test_" + n in globals() for n in names), f"no such test among {names}"
    tests = [f for n, f in globals().items() if n.startswith("test_") and (not names or n[5:] in names)]
    # "2/3": the second of three equal parts, so that parts can run side by side.
    for part in [a for a in sys.argv[1:] if "/" in a]:
        i, n = map(int, part.split("/"))
        tests = tests[i - 1::n]
    tmp = Path(tempfile.mkdtemp(prefix="vocalink-ui-"))
    server, port = start_server(tmp)
    server_dir, server_port = tmp, port
    key = (tmp / "data" / "session").read_text()
    try:
        with sync_playwright() as pw:
            browser = launch(pw)
            for test in can_run(tests):
                print("--", test.__name__[5:], flush=True)
                opened = []

                def open_page(**options):
                    opened.append(Page(browser, f"{address(port)}/?k={key}", **options))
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
