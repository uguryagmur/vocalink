#!/usr/bin/env python3
"""Browser tests of diagrams in Markdown documents, and of the setting for
recordings, in the real app. Needs
Python Playwright (with Chromium) and a built target/release/vocalink:
  python tests/ui/diagram.py [name...]

It starts its own server with temporary folders. What a model would answer is
given by the test."""

import re, shutil, sys, tempfile, time, traceback
from pathlib import Path

from playwright.sync_api import sync_playwright

sys.path.insert(0, str(Path(__file__).resolve().parent))
import session  # noqa: E402

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from run import BINARY, ENGINE, SCREENS, address, can_run, check, chromium_only, equal, failed, grant, launch, reset_prefs, start_server  # noqa: E402

BLOCK = 'flowchart LR\n  a["Ayşe<br>the pilot"] -->|"mother of"| b["Deniz"]'
DOC = f"# Family\n\n```mermaid\n{BLOCK}\n```\n\nThe end."

# Everything a diagram could try.
HOSTILE = """%%{init: {"securityLevel": "loose", "imageLabels": true, "themeCSS": "rect{fill:url(https://evil.example/c.png)}"}}%%
flowchart TD
  a["<img src=https://evil.example/a.png onerror=window.hacked=1>"] --> b
  b@{ img: "https://evil.example/b.png" }
  click a href "javascript:window.hacked=1"
  b --> c["a link"]
  click c "https://evil.example/link"
"""


class Page:
    def __init__(self, browser, url):
        self.context = browser.new_context(viewport={"width": 1100, "height": 900}, accept_downloads=True)
        session.sign_in(self.context, url)
        grant(self.context, "clipboard-read", "clipboard-write")
        self.errors, self.requests, self.asked = [], [], []
        self.answers = []
        self.context.route("**/api/assistant/diagram", self.diagram)
        self.context.route("**/api/assistant/jobs/*", self.cancel)
        self.pg = self.context.new_page()
        self.pg.on("pageerror", lambda e: self.errors.append(str(e)))
        self.pg.on("console", lambda m: m.type == "error" and "Failed to load resource" not in m.text and self.errors.append(m.text))
        self.pg.on("request", lambda r: self.requests.append(r.url))
        self.pg.goto(url)
        self.wait("document.body.dataset.ready")
        self.js("app.changeSettings({setup_done: true})")
        self.js("document.querySelector('dialog[open]')?.close()")

    def diagram(self, route):
        self.asked.append(route.request.post_data_json)
        answer = self.answers.pop(0)
        if answer is None:  # never answered
            return
        if isinstance(answer, str):
            return route.fulfill(status=400, json={"error": answer, "code": None})
        route.fulfill(json={"title": "Characters of Story", "mermaid": BLOCK, "note": None, **answer})

    def cancel(self, route):
        self.asked.append("cancel " + route.request.url.rsplit("/", 1)[1])
        route.fulfill(json={})

    def js(self, expr, arg=None):
        return self.pg.evaluate(expr, arg)

    def wait(self, expr, arg=None):
        # Not wait_for_function: it uses eval, which the page's policy forbids.
        end = time.time() + 20
        while not self.js(expr, arg):
            if time.time() > end:
                raise TimeoutError(expr)
            self.pg.wait_for_timeout(30)

    def open(self, source, mode="markdown", title="Story"):
        lines = [{"style": "p", "runs": [{"text": t}] if t else []} for t in source.split("\n")]
        self.js("(d) => app.docs.create(d)", {"title": title, "mode": mode, "blocks": lines})
        self.js("app.editor.focus()")

    def source(self):
        return self.js("app.editor.blocks().map(b => b.runs.map(r => r.text).join('')).join('\\n')")

    def cursor(self, line, offset=0):
        self.js("""([line, offset]) => {
            const at = app.editor.blocks().slice(0, line).reduce((n, b) => n + b.runs.reduce((m, r) => m + r.text.length, 0) + 2, 1);
            app.editor.focus(); app.editor.select({ from: at + offset });
        }""", [line, offset])

    def drawn(self, state="drawn", count=1):
        self.wait("([s, n]) => document.querySelectorAll(`.vi-diagram[data-state=${s}]`).length === n", [state, count])

    def lines(self):
        """How many lines of the diagram's source are shown."""
        return self.js("[...document.querySelectorAll('.md-diagram-line')].filter(p => p.offsetHeight).length")

    def picture(self):
        return self.js("decodeURIComponent(document.querySelector('.vi-diagram-screen').src.split(',')[1])")

    def toasts(self):
        return self.js("[...document.querySelectorAll('.toast span')].map(e => e.textContent)")

    def shot(self, name):
        SCREENS.mkdir(exist_ok=True)
        self.pg.screenshot(path=SCREENS / f"diagram-{name}.png")

    def close(self):
        check("no script errors", not self.errors, self.errors)
        outside = [u for u in self.requests if not u.startswith(("http://127.0.0.1", "data:", "blob:"))]
        equal("nothing is loaded from outside", outside, [])
        self.context.close()


def test_pictures(open_page):
    p = open_page()
    p.open("# No diagram\n\n```js\nlet a\n```")
    check("Mermaid is loaded only for a diagram", not any("mermaid" in u for u in p.requests), p.requests)
    p.open(DOC)
    p.cursor(7)
    p.drawn()
    equal("elsewhere: only the picture", p.lines(), 0)
    for word in ("Ayşe", "mother of", "Deniz"):
        check(f"the picture says {word}", word in p.picture(), p.picture()[:300])
    p.wait("document.querySelector('.vi-diagram-screen').naturalWidth > 50")
    equal("showing changes nothing", p.source(), DOC)

    p.pg.click(".vi-diagram-open")
    equal("a click goes into the source", p.js("app.editor.textAround(9).after"), "flowchart")
    equal("inside: all its lines and the picture", [p.lines(), p.pg.is_visible(".vi-diagram-screen")], [4, True])

    before = p.picture()
    p.cursor(4, len('  a["Ayşe<br>the pilot"] -->|"mother of"| b["Deniz"]'))
    p.pg.keyboard.press("Enter")
    p.pg.keyboard.type("  b --> c[Can")
    p.drawn("mistake")
    check("a mistake is said", "mistake" in p.pg.inner_text(".vi-diagram-problem"), p.pg.inner_text(".vi-diagram-problem"))
    equal("the last good picture stays", p.picture(), before)
    p.pg.keyboard.type("]")
    p.drawn()
    check("and is redrawn", "Can" in p.picture() and not p.pg.is_visible(".vi-diagram-problem"))

    p.open("```mermaid\nnot a diagram\n```\n\nx")
    p.cursor(4)
    p.drawn("mistake")
    check("never an empty place", p.pg.is_visible(".vi-diagram-problem"))
    p.open("```mermaid\nflowchart LR\n  a-->b")
    equal("an unfinished block is left as it is", p.js("document.querySelectorAll('.vi-diagram').length"), 0)

    # A very large one is not drawn unasked: it would freeze the window.
    for large in ("\n".join(f"  a{i}-->b{i}" for i in range(301)), "  a[" + "x" * 10000 + "]", "  " + "a-->b;" * 301):
        p.open(f"```mermaid\nflowchart LR\n{large}\n```\n\nx")
        p.wait("document.querySelector('.vi-diagram').dataset.state === 'large'")
        check("said instead of drawn", "very large" in p.pg.inner_text(".vi-diagram-problem")
              and not p.pg.is_visible(".vi-diagram-open"))
    p.open("```mermaid\nflowchart LR\n" + "  a-->b\n" * 301 + "```\n\nx")
    p.pg.click(".vi-diagram-anyway")
    p.drawn()
    check("drawn when asked", not p.pg.is_visible(".vi-diagram-problem") and not p.pg.is_visible(".vi-diagram-anyway"))

    # The arrow keys reach the lines behind a picture, from both sides.
    p.open(DOC)
    for start, key in ((1, "ArrowDown"), (6, "ArrowUp")):
        p.cursor(start)
        p.pg.keyboard.press(key)
        p.wait("document.querySelector('.md-diagram-line.md-source')")
        equal(f"{key} goes into the diagram", p.lines(), 4)
    p.close()


@chromium_only("only its debugger can count what is kept")
def test_old_pictures_are_let_go(open_page):
    p = open_page()
    p.open(f"```mermaid\n{BLOCK}\n```\n")
    p.wait("document.querySelector('.vi-diagram[data-state=drawn]')")
    cdp = p.context.new_cdp_session(p.pg)

    def evaluate(method, **params):
        result = cdp.send(method, params)
        assert "exceptionDetails" not in result, result
        return result

    def kept():
        cdp.send("HeapProfiler.collectGarbage")
        proto = evaluate("Runtime.evaluate", expression="HTMLElement.prototype")["result"]["objectId"]
        found = evaluate("Runtime.queryObjects", prototypeObjectId=proto)["objects"]["objectId"]
        return evaluate("Runtime.callFunctionOn", objectId=found, returnByValue=True, functionDeclaration="""function() {
            // The prototypes of elements are found too; they have no tag.
            return this.filter((e) => !Object.hasOwn(e, 'constructor') && e.classList?.contains('vi-diagram')).length }""")["result"]["value"]

    # Each change of the first line makes a new picture.
    p.js("app.editor.select({from: 11}); app.editor.focus()")
    for c in " abcdefgh":
        p.pg.keyboard.type(c)
        p.wait("document.querySelector('.vi-diagram[data-state=drawn]')")
    end = time.time() + 20
    while kept() > 2 and time.time() < end:
        p.pg.wait_for_timeout(100)
    check("old pictures are let go", kept() <= 2, kept())
    p.close()


def test_safe(open_page):
    p = open_page()
    p.open(f"```mermaid\n{HOSTILE}\n```\n\nx")
    p.cursor(9)
    p.wait("document.querySelector('.vi-diagram').dataset.state !== 'drawing'")
    equal("it is drawn", p.js("document.querySelector('.vi-diagram').dataset.state"), "drawn")
    svg = p.picture()
    for word in ("<script", "<image", "<a ", "href=\"http", "javascript:", " onerror=", "url(https", "<style", "<foreignObject"):
        check(f"no {word} in the picture", word not in svg, svg[-600:])
    equal("nothing ran", p.js("window.hacked || 0"), 0)
    check("nothing was asked for", not any("evil" in u for u in p.requests), p.requests)
    p.close()


def test_themes(open_page):
    p = open_page()
    p.pg.set_viewport_size({"width": 1100, "height": 1700})
    p.open(DOC + "\n\n```mermaid\ntimeline\n  title T\n  1999 : born : moved\n  2000 : left\n```\n\n"
           "```mermaid\nmindmap\n  root((\"Book\"))\n    n1[\"People\"]\n      n2[\"Ann\"]\n    n3[\"Places\"]\n```\n")
    p.cursor(1)
    seen = []
    for theme in ("light", "dark", "sepia"):
        p.js("(t) => { app.prefs.set('theme', t); app.emit('settings') }", theme)
        p.drawn(count=3)
        seen.append(p.picture())
        p.wait("[...document.querySelectorAll('.vi-diagram-screen')].every(i => i.complete && i.naturalWidth)")
        p.shot(theme)
    p.light = seen[0]
    equal("each theme has its picture", len(set(seen)), 3)
    check("boxes are rounded and lettered in a serif", all('rx="10"' in s and "Georgia" in s for s in seen), seen[0][:600])
    p.pg.emulate_media(media="print")
    equal("printing shows the light picture and no source", p.js("""[...document.querySelectorAll('.vi-diagram img')].slice(0, 2)
        .map(i => getComputedStyle(i).display !== 'none' && i.offsetHeight > 0)"""), [False, True])
    equal("no source in print", p.lines(), 0)
    paper = p.js("decodeURIComponent(document.querySelector('.vi-diagram-paper').src.split(',')[1])")
    plain = lambda svg: re.sub(r"vi-diagram-\d+", "", svg)
    equal("printed in the light colours", plain(paper), plain(p.light))
    p.close()


def test_buttons(open_page):
    p = open_page()
    p.open(DOC)
    p.cursor(7)
    p.drawn()
    p.pg.hover(".vi-diagram")
    p.pg.click("text=Copy picture")
    p.wait("[...document.querySelectorAll('.toast span')].some(e => e.textContent === 'Copied the picture.')")
    if ENGINE == "chromium":
        equal("a PNG is on the clipboard", p.js("navigator.clipboard.read().then(i => i[0].types)"), ["image/png"])
    else:
        print(f"SKIPPED the picture on the clipboard in {ENGINE}: only Chromium lets a test read it")
    for kind, start in (("SVG", b"<svg"), ("PNG", b"\x89PNG")):
        p.pg.hover(".vi-diagram")
        p.pg.click(f"text=Save as {kind}")
        p.wait("(k) => [...document.querySelectorAll('.toast span')].some(e => e.textContent.startsWith('Saved as ') && e.textContent.endsWith(k))", kind.lower())
        path = Path(next(t for t in p.toasts() if t.endswith(kind.lower()))[len("Saved as "):])
        check(f"the {kind} file is there", path.name.startswith("Story diagram") and path.read_bytes().startswith(start), path)
    p.close()


def test_templates(open_page):
    p = open_page()
    names = ["Character map", "Story flow", "Timeline", "Mind map", "Flowchart"]
    for n, name in enumerate(names):
        p.open("One.\nTwo.")
        p.cursor(0, 4)
        p.js("void app.run('diagram')")
        p.pg.click(f"dialog button:text-is('{name}')")
        p.drawn()
        check(f"{name}: inserted after the paragraph", p.source().startswith("One.\n\n```mermaid\n") and p.source().endswith("\n```\n\nTwo."), p.source())
        check(f"{name}: the cursor is inside", p.lines() > 2, p.lines())
        p.js("app.editor.undo()")
        equal(f"{name}: one Undo takes it back", p.source(), "One.\nTwo.")
    p.close()


def test_commands(open_page):
    p = open_page()
    p.js("app.assistant = { get model() { return window.model ?? 'helper' } }")
    run = "(a) => app.actions.find(x => x.id === 'diagram').run(app, a).then(s => s, e => 'error: ' + e.message)"
    p.open("Ayşe has a son, Deniz.\nMore.")
    p.cursor(0, 3)
    p.answers.append({})
    equal("drawn", p.js(run, {"kind": "characters", "about": "the family"}), "Drew the diagram.")
    asked = p.asked[-1]
    equal("the whole document is read", [asked["text"], asked["title"], asked["about"], asked["model"]],
          ["Ayşe has a son, Deniz.\nMore.", "Story", "the family", "helper"])
    want = f"Ayşe has a son, Deniz.\n\n```mermaid\n{BLOCK}\n```\n\nMore."
    equal("after the paragraph with the cursor", p.source(), want)
    p.drawn()

    # With the cursor in it, it is replaced.
    p.cursor(3, 2)
    p.answers.append({"mermaid": "flowchart LR\n  a --> b", "note": "Only the first part was read."})
    equal("updated", p.js(run, {"kind": "characters"}), "Updated the diagram. Only the first part was read.")
    equal("old diagrams are not read", p.asked[-1]["text"], "Ayşe has a son, Deniz.\n\n\nMore.")
    equal("replaced", p.source(), "Ayşe has a son, Deniz.\n\n```mermaid\nflowchart LR\n  a --> b\n```\n\nMore.")
    p.js("app.editor.undo()")
    equal("one Undo", p.source(), want)

    p.answers.append("I found no characters in this text, so there is nothing to draw.")
    equal("nothing to draw is said", p.js(run, {"kind": "characters"}), "error: I found no characters in this text, so there is nothing to draw.")
    equal("and nothing changes", p.source(), want)

    p.answers.append(None)
    p.js("""() => { window.result = null; app.actions.find(x => x.id === 'diagram').run(app, {kind: 'story'})
        .then(s => window.result = s, e => window.result = e.message) }""")
    p.pg.click(".toast button:text-is('Cancel')")
    p.wait("window.result")
    equal("cancelled", p.js("window.result"), "Cancelled, so nothing was changed.")
    equal("the server is told which job", p.asked[-1], "cancel " + p.asked[-2]["job"])

    # A Word or text document gets a new Markdown document.
    p.open("Ann met Bo.", mode="text")
    old = p.js("app.docs.current.id")
    p.answers.append({})
    equal("said", p.js(run, {"kind": "characters"}), "Made a new Markdown document “Characters of Story” with the diagram.")
    equal("the new one", p.js("[app.docs.current.title, app.docs.current.mode]"), ["Characters of Story", "markdown"])
    equal("its text", p.source(), f"# Characters of Story\n\n```mermaid\n{BLOCK}\n```\n")
    equal("the old one is unchanged", p.js("(id) => app.editor.blocks(id)[0].runs[0].text", old), "Ann met Bo.")

    p.js("window.model = ''")
    check("without a model: said what to do", "download an assistant model" in p.js(run, {"kind": "story"}))

    # A service on the internet: only after the user agrees to what is named.
    p.js("window.model = 'cloud'; app.settings.cloud.assistant.url = 'https://words.example/v1'")
    p.js("app.withNetwork = async (host, why, fn) => { window.why = [host, why]; return null }")
    p.open("Ann met Bo.")
    asked = len(p.asked)
    equal("no: nothing is sent", p.js(run, {"kind": "characters"}), "error: Nothing was sent, so nothing was changed.")
    equal("nothing", len(p.asked), asked)
    why = p.js("window.why")
    check("the notice names what is sent", why[0] == "words.example" and "the text of the whole document" in why[1], why)
    p.close()


def test_recordings_setting(open_page):
    p = open_page()
    p.js("app.show('settings/voice')")
    note = "document.querySelector('#recordings').closest('.row').querySelector('small').textContent"
    equal("said plainly", p.js(note), "Recordings are deleted after 1 day. One that could not be written down is kept for 30 days.")
    p.pg.select_option("#recordings", "0")
    p.wait("app.settings.recordings === 0")
    equal("or never", p.js(note), "Recordings are never deleted.")
    p.js("app.changeSettings({recordings: 1})")
    p.close()


def main():
    if not BINARY.exists():
        raise SystemExit(f"FAIL build first: {BINARY} is missing")
    names = sys.argv[1:]
    assert all("test_" + n in globals() for n in names), f"no such test among {names}"
    tests = [f for n, f in globals().items() if n.startswith("test_") and (not names or n[5:] in names)]
    tmp = Path(tempfile.mkdtemp(prefix="vocalink-diagram-"))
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
