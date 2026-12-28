#!/usr/bin/env python3
"""Browser tests of the page and the voice together: the real page with the real
voice modules; only what the models answer is given here. Needs what run.py
needs:  python tests/ui/joined.py [name...] [part/parts]"""

import shutil, sys, tempfile, traceback
from pathlib import Path
from urllib.parse import parse_qs, urlparse

from playwright.sync_api import sync_playwright

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE / "voice")]
import run  # noqa: E402
import harness  # noqa: E402
from run import BINARY, WRITE, check, equal, failed, model, start_server  # noqa: E402
from sound import speech_like  # noqa: E402

Base = run.Fake


class Fake(Base):
    """run.py's computer with every model here, voice.py's answers, and the real voice."""

    def __init__(self):
        super().__init__()
        self.ai = harness.Fake()
        for m in self.all():
            m["downloaded"] = True

    def attach(self, context):
        super().attach(context)
        context.unroute("**/js/voice/*.js")
        self.ai.attach(context)


run.Fake = Fake


def call(tool, **args):
    return {"tool": tool, "args": args}


LAST = call("delete", target={"unit": "sentence", "which": "final"})
OFFLINE = {"status": 403, "json": {"error": "The network is off.", "code": "offline"}}


# ------------------------------------------------------------------ helpers

def wait_held(p, n=1):
    for _ in range(600):
        if len(p.fake.ai.held) >= n:
            return
        p.wait_for_timeout(50)
    raise TimeoutError("nothing held")


def speak(p):
    """A passage is on its way: recorded, the microphone off, not yet written down."""
    p.fake.ai.hold.add("transcribe")
    p.js("app.dictation.start()")
    wait_held(p)
    p.js("app.dictation.stop()")


def arrive(p, text):
    p.fake.ai.hold.discard("transcribe")
    p.fake.ai.answer(p.fake.ai.held.pop(0), text)


def hear(p, said, calls=None):
    if calls is not None:
        p.fake.ai.calls.append(calls)
    p.js("(s) => app.assistant.handle({docId: app.docs.current.id, lang: app.lang, text: s, raw: s})", said)


def press(p, label):
    p.locator(".toast button", has_text=label).last.click()
    p.wait_for_timeout(250)


def waits(p, what):
    p.wait("Boolean(document.querySelector('dialog[open]'))")
    check(what + ": waits for the words, visibly", "Writing down the last words" in p.dialog(), p.dialog())


def asks(p, text):
    p.wait(f"Boolean(document.querySelector('dialog[open]')?.textContent.includes({text!r}))")


def new(p, text="", title="Test", lang="en"):
    id = p.new_doc(text, title=title)
    # A new document takes the language of the one shown before.
    if p.doc()["settings"]["lang"] != lang:
        p.js("(lang) => app.docs.change({ lang })", lang)
    return id


def server_text(p, id):
    doc = p.context.request.get(f"{p.base}/api/docs/{id}").json()
    return " ".join("".join(r["text"] for r in b["runs"]) for b in doc.get("blocks", []))


# ------------------------------------------------------------------ closing and quitting

def test_close_after_stopping(open_page):
    p = open_page()
    id = new(p, title="Fresh")
    speak(p)
    p.js("() => void app.run('close_document')")
    waits(p, "closing")
    equal("nothing is gone yet", [p.tabs(), id in p.listed()], [["Fresh"], True])
    p.button("Cancel")
    equal("cancel keeps it open", [p.tabs(), p.no_dialog()], [["Fresh"], True])
    p.js("() => void app.run('close_document')")
    waits(p, "closing again")
    arrive(p, "The last words.")
    asks(p, "Save “Fresh”?")
    equal("asked with the words in it", p.texts(), ["The last words."])
    p.button("Keep in VocalInk")
    equal("and they are kept", server_text(p, id), "The last words.")

    id = new(p, title="Open mic")
    p.fake.ai.hold.add("transcribe")
    p.js("app.dictation.start()")
    wait_held(p)
    p.js("() => void app.run('close_document')")
    waits(p, "with the microphone on")
    equal("which stops listening", p.js("app.dictation.on"), False)
    p.fake.ai.hold.clear()
    p.fake.ai.replies = ["", ""]
    p.fake.ai.answer(p.fake.ai.held.pop(0), "Spoken.")
    asks(p, "Save “Open mic”?")
    p.button("Keep in VocalInk")
    equal("kept too", server_text(p, id), "Spoken.")
    p.close()


def test_close_another_tab(open_page):
    p = open_page()
    a = new(p, "words", title="A")
    b = new(p, title="B")
    speak(p)
    p.js("(id) => app.docs.show(id)", a)
    p.click(f'#tabs .tab[data-id="{b}"] .shut')
    waits(p, "a tab that is not shown")
    arrive(p, "Only in B.")
    asks(p, "Save “B”?")
    p.button("Keep in VocalInk")
    equal("its words are not trashed", [b in p.listed(), server_text(p, b), server_text(p, a)], [True, "Only in B.", "words"])

    c = new(p, title="C")
    speak(p)
    p.js("([a, c]) => { app.docs.show(a); app.docs.remove(c) }", [a, c])
    waits(p, "removing")
    arrive(p, "Into the trash, whole.")
    p.wait("document.querySelector('#toasts').textContent.includes('to the trash')")
    p.context.request.post(f"{p.base}/api/docs/{c}/untrash", headers=WRITE)
    equal("with its words", server_text(p, c), "Into the trash, whole.")

    d = new(p, title="D")
    speak(p)
    p.js("(id) => app.docs.show(id)", a)
    p.context.route("**/api/quit", lambda r: r.fulfill(json={}))
    p.js("() => void window.quitApp()")
    waits(p, "quitting")
    arrive(p, "Before leaving.")
    asks(p, "Save “")
    p.button("Keep in VocalInk")
    asks(p, "Save “D”?")
    p.button("Keep in VocalInk")
    p.wait("document.body.textContent.startsWith('VocalInk has stopped')")
    equal("quit keeps them", server_text(p, d), "Before leaving.")
    p.close()


def test_close_by_voice(open_page):
    p = open_page()
    new(p, "words", title="Said")
    p.fake.ai.calls.append([call("close_document")])
    p.js("() => void (window.job = app.assistant.handle({docId: app.docs.current.id, lang: 'en', text: 'Close it', raw: 'Close this document', ticket: 1}))")
    asks(p, "Close “Said”?")
    p.button("Yes")
    asks(p, "Save “Said”?")
    p.button("Keep in VocalInk")
    p.js("job")
    equal("an instruction does not wait for itself", p.tabs(), [])

    # The same through the microphone, which goes on meanwhile.
    new(p, "words", title="Still talking")
    p.fake.ai.hold.add("assistant")
    p.fake.ai.replies = ["Close this document now"]
    p.js("app.dictation.start()")
    wait_held(p)
    p.wait_for_timeout(4000)
    p.fake.ai.hold.clear()
    p.fake.ai.held.pop().fulfill(json={"calls": [call("close_document")], "warning": None})
    asks(p, "Close “Still talking”?")
    p.button("Yes")
    p.wait("document.querySelector('#toasts').textContent.includes('went on speaking')")
    p.js("app.dictation.finished()")
    equal("but words spoken after it keep it open", p.tabs(), ["Still talking"])
    p.close()


def test_taking_over_the_file(open_page):
    p = open_page()
    path = run.server_dir / "taken.txt"
    path.write_text("Old.\n")
    p.open_outside(path)
    id = p.doc()["id"]
    p.js("app.editor.focus()")
    p.key("Control+End")
    p.type(" Mine.")
    p.saved()
    speak(p)
    path.write_text("Theirs.\n")
    p.key("Control+s", 400)
    p.button("Take over the file")
    waits(p, "taking over the file")
    arrive(p, "Spoken late.")
    p.wait("app.editor.blocks()[0].runs[0]?.text === 'Theirs.'")
    versions = p.context.request.get(f"{p.base}/api/docs/{id}/versions").json()
    kept = p.context.request.post(f"{p.base}/api/docs/{id}/versions/{versions[0]}", headers=WRITE).json()
    check("the late words are in the version that was kept", "Spoken late." in str(kept["blocks"]), kept["blocks"])
    p.close()


# ------------------------------------------------------------------ the internet

def test_no_to_the_network(open_page):
    p = open_page()
    p.context.request.patch(p.base + "/api/settings", headers=WRITE, data={"cloud": {
        "speech": {"kind": "openai", "url": "https://speech.example/v1"}, "assistant": {"kind": "openai", "url": "https://words.example/v1"}}})
    p.reload()
    new(p, "One. Two.")
    p.js("app.prefs.set('assistant', 'cloud')")
    p.context.route("**/api/assistant", lambda r: r.fulfill(**OFFLINE))
    p.js("() => void (window.job = app.assistant.handle({docId: app.docs.current.id, lang: 'en', text: 'Delete the end.', raw: 'Delete the end'}))")
    asks(p, "words.example")
    p.button("Not now")
    p.js("job")
    equal("not asked: the words are written", p.texts(), ["One. Two. Delete the end."])
    p.js("() => void (window.job = app.assistant.handle({docId: app.docs.current.id, lang: 'en', text: 'VocalInk, tidy up.', raw: 'VocalInk, tidy up'}))")
    asks(p, "words.example")
    p.button("Not now")
    p.js("job")
    equal("surely an instruction: not written unasked", p.texts(), ["One. Two. Delete the end."])
    press(p, "Write it instead")
    p.wait("app.editor.blocks()[0].runs[0].text.includes('idy up')")

    p.js("app.prefs.set('engine', 'cloud')")
    refuse = lambda r: r.fulfill(**OFFLINE)
    p.context.route("**/api/transcribe?*", refuse)
    p.js("app.dictation.start()")
    asks(p, "list of names")
    p.js("app.dictation.stop()")
    while not p.no_dialog():
        p.button("Not now")
    p.js("app.dictation.finished()")
    text = p.toasts()
    check("cloud speech: the recording is said to be kept", "recording is kept" in text and "say it again" not in text, text)
    p.context.unroute("**/api/transcribe?*", refuse)
    p.fake.ai.replies = ["Tried again."]
    press(p, "Try again")
    p.wait("app.editor.blocks()[0].runs[0].text.endsWith('Tried again.')")
    check("Try again writes it", True)
    # One that was closed by hand is not sent along with the next.
    p.context.route("**/api/transcribe?*", refuse)
    for i in range(2):
        p.js("app.dictation.start()")
        asks(p, "list of names")
        p.js("app.dictation.stop()")
        while not p.no_dialog():
            p.button("Not now")
        p.js("app.dictation.finished()")
        if i == 0:
            p.locator(".toast", has_text="recording is kept").get_by_label("Close message").click()
    tried = []
    p.context.unroute("**/api/transcribe?*", refuse)
    p.pg.on("request", lambda r: "/api/transcribe?" in r.url and tried.append(r.url))
    p.fake.ai.replies = ["Second one.", "Not this one."]
    press(p, "Try again")
    p.wait("app.editor.blocks()[0].runs[0].text.endsWith('Second one.')")
    p.js("app.dictation.finished()")
    equal("a closed one is not sent along with the next", len(tried), 1)

    p.context.route("**/api/engines?*", lambda r: r.fulfill(json={
        "speech": p.fake.speech, "assistant": [], "recommended": {"speech": "speech-best", "assistant": None},
        "apple": {"available": True, "reason": None}, "helper": {"available": True, "reason": None}, "hidden": 0}))
    p.js("app.refreshEngines()")
    p.js("app.prefs.set('engine', 'apple')")
    sent = []

    def apple(route):
        query = parse_qs(urlparse(route.request.url).query)
        sent.append(query)
        if query.get("once") != ["1"]:
            return route.fulfill(**OFFLINE)
        route.fulfill(json={"text": "From Apple.", "raw": "From Apple.", "action": None, "warning": None})

    p.context.route("**/api/transcribe?*", apple)
    p.js("app.dictation.start()")
    asks(p, "Apple")
    check("Apple: says what for", "download" in p.dialog() and "IP address" in p.dialog(), p.dialog())
    p.js("app.dictation.stop()")
    p.button("Just this once")
    p.wait("app.editor.blocks()[0].runs[0].text.includes('From Apple.')")
    equal("and asks again with once=1", [sent[1]["engine"], sent[1]["once"]], [["apple"], ["1"]])
    while not p.no_dialog():
        p.button("Not now")
    p.close()


# ------------------------------------------------------------------ the card

def test_card_keeps_the_words(open_page):
    p = open_page()
    p.context.grant_permissions(["clipboard-read", "clipboard-write"])
    new(p, "One. Two.")
    hear(p, "Cut the end, she said.", [LAST])
    press(p, "Undo")
    equal("Undo takes it back", p.texts(), ["One. Two."])
    press(p, "Write it instead")
    equal("and the words can still be written", p.texts(), ["One. Two. Cut the end, she said."])

    hear(p, "Cut the end again.", [LAST])
    p.js("app.editor.edit((tr) => { tr.insertText(' More.', tr.doc.content.size - 1) })")
    press(p, "Undo")
    check("an Undo that cannot be done leaves the card", p.locator(".toast button", has_text="Write it instead").count() == 1, p.toasts())
    press(p, "Write it instead")
    check("after later changes it writes at the cursor", p.texts()[0].endswith("Cut the end again."), p.texts())
    check("and says so", "written at the cursor" in p.toasts(), p.toasts())

    hear(p, "Cut the end once more.", [LAST])
    p.js("() => { app.editor.insertDictated = () => 'No room.' }")
    press(p, "Write it instead")
    check("words that cannot be written stay at hand", "Cut the end once more." in p.toasts() and "No room." in p.toasts(), p.toasts())
    press(p, "Copy")
    equal("they can be copied", p.js("navigator.clipboard.readText()"), "Cut the end once more.")
    p.js("() => { delete app.editor.insertDictated }")
    press(p, "Write it instead")
    check("or written later", p.texts()[0].endswith("Cut the end once more."), p.texts())
    p.close()


def test_taking_back(open_page):
    p = open_page()
    a = new(p, "Alpha.", title="A")
    hear(p, "Switch to Turkish", [call("set_language", language="tr")])
    b = new(p, "Beta.", title="B")
    press(p, "Undo")
    equal("the language of its own document goes back", [p.doc()["title"], p.doc()["settings"]["lang"]], ["A", "en"])
    p.js("(id) => app.docs.show(id)", b)
    equal("not that of the other", p.doc()["settings"]["lang"], "en")

    empty = new(p, title="Empty")
    p.fake.ai.calls.append([call("close_document")])
    p.js("() => void (window.job = app.assistant.handle({docId: app.docs.current.id, lang: 'en', text: 'Close', raw: 'Close this document'}))")
    asks(p, "Close “Empty”?")
    p.button("Yes")
    p.js("job")
    check("an empty draft goes to the trash", empty not in p.listed())
    press(p, "Undo")
    equal("and Undo brings it out again", [p.doc()["id"], empty in p.listed()], [empty, True])

    new(p, "Kept.", title="Redo")
    p.js("app.editor.undo()")
    hear(p, "Redo.")
    p.js("app.editor.edit((tr) => { tr.insertText(' Later.', tr.doc.content.size - 1) })")
    press(p, "Undo")
    equal("Undo of a redo leaves later words", p.texts(), ["Kept. Later."])
    check("and says why", "changed since" in p.toasts(), p.toasts())

    # A take-back that fails is said.
    gone = new(p, title="Gone")
    p.fake.ai.calls.append([call("new_document")])
    p.js("() => void (window.job = app.assistant.handle({docId: app.docs.current.id, lang: 'en', text: 'New', raw: 'Start a new one please'}))")
    asks(p, "start a new one?")
    p.button("Yes")
    p.js("job")
    p.js("(id) => app.docs.close(id)", gone)
    p.context.route("**/api/docs/*/untrash", lambda r: r.fulfill(status=404, json={"error": "Nor in the trash.", "code": None}))
    press(p, "Undo")
    check("a failure is said", "could not be taken back" in p.toasts(), p.toasts())
    p.close()


def test_undo_keeps_what_was_typed(open_page):
    p = open_page()
    new(p, "One.")
    release = []
    p.context.route("**/api/assistant/write", lambda r: release.append(r))
    p.fake.ai.calls.append([call("compose", instruction="a poem")])
    p.js("() => void (window.job = app.assistant.handle({docId: app.docs.current.id, lang: 'en', text: 'Write a poem', raw: 'Write a poem'}))")
    for _ in range(200):
        if release:
            break
        p.wait_for_timeout(50)
    p.js("app.editor.focus()")
    p.type(" Typed.")
    release[0].fulfill(json={"text": "Rain falls."})
    p.js("job")
    check("both are there", "Typed." in p.texts()[0] and "Rain falls." in " ".join(p.texts()), p.texts())
    press(p, "Undo")
    p.wait("!app.editor.blocks().some(b => b.runs.some(r => r.text.includes('Rain')))")
    equal("Undo takes back only the assistant's words", p.texts(), ["One. Typed."])
    p.close()


def test_quit_does_not_cover_a_question(open_page):
    p = open_page()
    new(p, "One.")
    p.js("() => void app.ask({ title: 'First?', buttons: [{ label: 'Yes', value: true, kind: 'primary' }] }).then((v) => (window.answer = v))")
    p.js("window.quitApp()")
    equal("the question stays the only one", p.js("[...document.querySelectorAll('dialog[open]')].length"), 1)
    p.button("Yes")
    p.wait("window.answer === true")
    p.close()


def test_changed_while_thinking(open_page):
    p = open_page()
    new(p, "One. Two.")
    p.fake.ai.hold.add("assistant")
    p.js("() => void (window.job = app.assistant.handle({docId: app.docs.current.id, lang: 'en', text: 'Delete it', raw: 'Delete the second one'}))")
    wait_held(p)
    p.js("app.editor.edit((tr) => { tr.insertText(' Three.', tr.doc.content.size - 1) })")
    p.fake.ai.held.pop().fulfill(json={"calls": [LAST], "warning": None})
    p.js("job")
    equal("nothing is carried out on a changed text", p.texts(), ["One. Two. Three."])
    check("and the card says why", "The text changed meanwhile." in p.toasts() and "Write it instead" in p.toasts() + p.inner_text("#toasts"), p.inner_text("#toasts"))
    press(p, "Do it now")
    equal("unless asked for now", p.texts(), ["One. Two."])
    p.close()


def test_language_of_a_waiting_passage(open_page):
    p = open_page()

    def engines(route):
        lang = parse_qs(urlparse(route.request.url).query)["lang"][0]
        only = [model("speech-" + lang, "Speech " + lang, 1000, downloaded=True)]
        route.fulfill(json={"speech": only, "assistant": [], "recommended": {"speech": "speech-" + lang, "assistant": None},
                            "apple": {"available": False, "reason": "needs a Mac"}, "helper": {"available": True, "reason": None}, "hidden": 0})

    p.context.route("**/api/engines?*", engines)
    p.js("app.refreshEngines()")
    en = new(p, title="English")
    tr = new(p, title="Turkish", lang="tr")
    p.js("app.docs.change({ names: 'Ayşe' })")
    p.js("(id) => app.docs.show(id)", en)
    p.wait("app.engines.speech[0].id === 'speech-en'")
    p.fake.ai.hold.add("transcribe")
    p.js("app.dictation.start()")
    wait_held(p)
    p.js("(id) => app.docs.show(id)", tr)
    p.wait("app.engines.speech[0].id === 'speech-tr'")
    p.wait_for_timeout(3500)
    p.js("(id) => app.docs.show(id)", en)
    p.wait("app.engines.speech[0].id === 'speech-en'")
    p.js("app.dictation.stop()")
    p.fake.ai.hold.clear()
    p.fake.ai.answer(p.fake.ai.held.pop(0), "")
    p.js("app.dictation.finished()")
    turkish = [q for q in p.fake.ai.queries if q["lang"] == "tr"]
    check("a passage waiting its turn keeps its language's model and names",
          turkish and all(q["model"] == "speech-tr" and q["names"] == "Ayşe" for q in turkish), p.fake.ai.queries)
    p.close()


def main():
    if not BINARY.exists():
        raise SystemExit(f"FAIL build first: {BINARY} is missing")
    names = [a for a in sys.argv[1:] if "/" not in a]
    tests = [f for n, f in globals().items() if n.startswith("test_") and (not names or n[5:] in names)]
    for part in [a for a in sys.argv[1:] if "/" in a]:
        i, n = map(int, part.split("/"))
        tests = tests[i - 1::n]
    tmp = Path(tempfile.mkdtemp(prefix="vocalink-joined-"))
    server, port = start_server(tmp)
    run.server_dir, run.server_port = tmp, port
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

                def open_page():
                    opened.append(run.Page(browser, f"http://localhost:{port}/?k={key}"))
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
