#!/usr/bin/env python3
"""Browser tests of the page and the voice together: the real page with the real
voice modules; only what the models answer is given here. Needs what run.py
needs:  python tests/ui/joined.py [name...] [part/parts]"""

import random, shutil, sys, tempfile, traceback
from pathlib import Path
from urllib.parse import parse_qs, urlparse

from playwright.sync_api import sync_playwright

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE / "voice")]
import run  # noqa: E402
import editing  # noqa: E402
import harness  # noqa: E402
from run import BINARY, WRITE, address, can_run, check, chromium_only, equal, failed, launch, model, reset_prefs, start_server  # noqa: E402
from sound import speech_like, wav  # noqa: E402

NO_MICROPHONE = "it cannot be given a sound file as its microphone"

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

def until(p, ready, what):
    for _ in range(600):
        if ready():
            return
        p.wait_for_timeout(50)
    raise TimeoutError(what)


def wait_held(p, n=1):
    until(p, lambda: len(p.fake.ai.held) >= n, "nothing held")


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
    p.answered()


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

@chromium_only(NO_MICROPHONE)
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


@chromium_only(NO_MICROPHONE)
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
    p.wait("Boolean(document.querySelector('.stopped'))")
    equal("quit keeps them", server_text(p, d), "Before leaving.")
    p.close()


@chromium_only(NO_MICROPHONE)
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
    until(p, lambda: len(p.fake.ai.stored) > 1, "nothing more was spoken")
    p.fake.ai.hold.clear()
    p.fake.ai.held.pop().fulfill(json={"calls": [call("close_document")], "warning": None})
    asks(p, "Close “Still talking”?")
    p.button("Yes")
    p.wait("document.querySelector('#toasts').textContent.includes('went on speaking')")
    p.js("app.dictation.finished()")
    equal("but words spoken after it keep it open", p.tabs(), ["Still talking"])
    p.close()


@chromium_only(NO_MICROPHONE)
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
    p.key("Control+s")
    p.wait("Boolean(document.querySelector('dialog[open]'))")
    p.button("Take over the file")
    waits(p, "taking over the file")
    arrive(p, "Spoken late.")
    p.wait("app.editor.blocks()[0].runs[0]?.text === 'Theirs.'")
    versions = p.context.request.get(f"{p.base}/api/docs/{id}/versions").json()
    kept = p.context.request.post(f"{p.base}/api/docs/{id}/versions/{versions[0]}", headers=WRITE).json()
    check("the late words are in the version that was kept", "Spoken late." in str(kept["blocks"]), kept["blocks"])
    p.close()


# ------------------------------------------------------------------ the internet

@chromium_only(NO_MICROPHONE)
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
    run.grant(p.context, "clipboard-read", "clipboard-write")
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
    equal("they can be copied", run.copied(p), "Cut the end once more.")
    p.js("() => { delete app.editor.insertDictated }")
    press(p, "Write it instead")
    check("or written later", p.texts()[0].endswith("Cut the end once more."), p.texts())
    p.close()


def test_a_closed_offer_is_gone(open_page):
    p = open_page()
    new(p, "One. Two.")
    hear(p, "Remove that previous sentence.", {"parts": [{"text": "Remove that previous sentence.", "maybe": [LAST]}], "calls": []})
    p.click(".toast:has-text('was written') [aria-label='Close message']")
    hear(p, "Yes, do it.")
    equal("yes after closing the card is only words", p.texts(), ["One. Two. Remove that previous sentence. Yes, do it."])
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


def suggested(p):
    """A document with three suggestions; returns its text."""
    server = editing.Server()
    p.context.route("**/api/docs/*/editing**", server.handle)
    text = "The dor was red. Nobody answerd teh bell."
    id = new(p, text)
    p.saved()
    server.job(id, [editing.change(text, a, b) for a, b in (("dor", "door"), ("answerd", "answered"), ("teh", "the"))])
    p.js("(id) => app.prefs.set('editing', JSON.stringify([id]))", id)
    p.js("(id) => app.emit('document', id)", id)
    p.wait("app.editing.open === 3")
    p.js("app.editing.next()")
    p.js("app.editor.select({ from: app.editor.size - 1 })")
    return text


def test_undo_of_rejecting(open_page):
    p = open_page()
    text = suggested(p)
    p.js("app.editor.focus()")
    p.type(" My own new words.")
    hear(p, "Reject this one and the next one, would you", [call("reject_change"), call("reject_change")])
    equal("two rejected", p.js("app.editing.open"), 1)
    press(p, "Undo")
    equal("Undo brings both back, and what was typed stays", [p.js("app.editing.open"), p.texts()], [3, [text + " My own new words."]])
    hear(p, "Reject this and delete the final sentence", [call("reject_change"), LAST])
    equal("rejected and deleted", ["own" in p.texts()[0], p.js("app.editing.open")], [False, 2])
    press(p, "Undo")
    equal("both taken back, not more", [p.js("app.editing.open"), p.texts()], [3, [text + " My own new words."]])
    p.close()


def test_undo_after_a_decision(open_page):
    p = open_page()
    text = suggested(p)
    hear(p, "Delete the first one", [call("delete", target={"unit": "sentence", "which": "first"})])
    left = p.texts()
    p.js("app.editing.next()")
    p.js("app.editing.reject()")
    equal("then one is rejected by key", p.js("app.editing.open"), 1)
    press(p, "Undo")
    equal("the card takes back nothing else", [p.texts(), p.js("app.editing.open")], [left, 1])
    check("and does not say it did", "Undone." not in p.toasts() and "changed since" in p.toasts(), p.toasts())
    p.js("app.editor.undo()")
    press(p, "Undo")
    equal("once that is undone, it can", p.texts(), [text])
    p.close()


def test_another_document_during_the_second_step(open_page):
    p = open_page()
    alpha = new(p, "One.", title="Alpha")
    beta = new(p, "Two.", title="Beta")
    for then in (call("rename_document", title="Winter"), call("set_paper", value="letter")):
        p.js("(id) => app.docs.show(id)", alpha)
        p.fake.ai.calls.append([call("other_command", what="a wish")])
        p.fake.ai.hold.clear()
        p.context.route("**/api/assistant", lambda r: r.fulfill(json={"calls": [call("other_command", what="a wish")], "warning": None})
                        if not r.request.post_data_json.get("other") else p.fake.ai.held.append(r))
        p.js("() => void (window.job = app.assistant.handle({docId: app.docs.current.id, lang: 'en', text: 'Change it, would you.', raw: 'Change it, would you.'}))")
        wait_held(p)
        p.js("(id) => app.docs.show(id)", beta)
        p.fake.ai.held.pop().fulfill(json={"calls": [then], "warning": None})
        p.js("job")
        equal(f"{then['tool']}: not on the document shown meanwhile", p.js("app.docs.tabs.map(d => [d.title, d.settings.page])"), [["Alpha", "a4"], ["Beta", "a4"]])
        check("and it says so", "You changed documents" in p.toasts(), p.toasts())
    p.close()


def test_choosing_a_recording_by_voice(open_page):
    p = open_page()
    new(p, "One.")
    p.js("() => { HTMLInputElement.prototype.click = function () { window.clicked = navigator.userActivation.isActive; } }")
    p.fake.ai.calls += [[call("other_command", what="a sound file")], [call("write_down")]]
    p.js("() => void (window.job = app.assistant.handle({docId: app.docs.current.id, lang: 'en', text: 'Use my file, would you.', raw: 'Use my file, would you.'}))")
    asks(p, "Choose a recording")
    equal("nothing is opened that the browser would refuse", p.js("window.clicked"), None)
    p.button("Yes")
    p.js("job")
    equal("opened by a click", p.js("window.clicked"), True)
    check("the card does not say it is written down", "Choose the file" in p.toasts(), p.toasts())
    p.close()


def test_opening_a_file_by_voice(open_page):
    """In a browser on a computer whose system has no dialog for files."""
    p = open_page()
    new(p, "One.")
    p.route("**/api/files/open", lambda r: r.fulfill(json={"dialog": False}))
    p.js("() => { HTMLInputElement.prototype.click = function () { window.clicked = navigator.userActivation.isActive; } }")
    p.fake.ai.calls += [[call("open_document")]]
    p.js("() => void (window.job = app.assistant.handle({docId: app.docs.current.id, lang: 'en', text: 'Open a file.', raw: 'Open a file.'}))")
    asks(p, "Open another file?")
    equal("nothing is opened that the browser would refuse", p.js("window.clicked"), None)
    p.button("Yes")
    p.js("job")
    equal("the chooser opens by that click", p.js("window.clicked"), True)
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


@chromium_only(NO_MICROPHONE)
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
    until(p, lambda: tr in p.fake.ai.stored, "nothing was spoken in the other language")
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


# ------------------------------------------------------------------ recordings

def recording(passages=3, rate=16000):
    """A sound file with bursts of noise and pauses between them."""
    random.seed(2)
    burst = lambda: [random.uniform(-0.5, 0.5) for _ in range(rate * 3)]
    samples = []
    for _ in range(passages):
        samples += burst() + [0.0] * rate
    return wav(samples, rate)


def drop(p, data, name="Interview.wav"):
    p.set_input_files("#file", files=[{"name": name, "mimeType": "audio/wav", "buffer": data}])


def test_recording(open_page):
    p = open_page()
    new(p, "Mine.", title="Mine")
    drop(p, recording())
    asks(p, "Write down “Interview.wav”?")
    p.button("Cancel")
    equal("nothing happens without a yes", [p.tabs(), p.fake.ai.queries], [["Mine"], []])

    p.fake.ai.replies = ["The first, comma.", "Delete the last sentence.", "The third."]
    drop(p, recording())
    asks(p, "Write down")
    p.button("Write it down")
    p.wait("document.querySelector('#toasts').textContent.includes('is written down')")
    equal("a new document, passage after passage, nothing carried out", [p.doc()["title"], p.texts(), p.fake.ai.asked],
          ["Interview", ["The first, comma.", "Delete the last sentence.", "The third."], []])
    equal("without spoken punctuation", [(q["commands"], q["smart"], q["doc"] == p.doc()["id"]) for q in p.fake.ai.queries], [("0", "", True)] * 3)
    check("the progress goes", p.js("!document.querySelector('.recording-job')"))
    p.js("app.editor.undo()")
    equal("a passage is one Undo step", p.texts(), ["The first, comma.", "Delete the last sentence."])

    p.fake.ai.replies = ["A.", 500, "C."]
    with p.pg.expect_file_chooser() as chooser:
        p.js("() => void app.run('write_down')")
    chooser.value.set_files(files=[{"name": "Two.wav", "mimeType": "audio/wav", "buffer": recording()}])
    asks(p, "Write down “Two.wav”?")
    p.locator("dialog[open] #stamps").check()
    p.button("Write it down")
    p.wait("document.querySelector('#toasts').textContent.includes('“Two.wav” is written down')")
    texts = p.texts()
    check("times, and a passage that failed is marked", texts[0] == "[00:00:00] A." and texts[1].startswith("[Not written down: 00:00:0")
          and texts[2].startswith("[00:00:0") and texts[2].endswith("C."), texts)
    p.errors.clear()  # the failure was on purpose

    # Cancelled, with another document shown meanwhile.
    p.fake.ai.hold.add("transcribe")
    drop(p, recording(), "Three.wav")
    asks(p, "Write down")
    p.button("Write it down")
    wait_held(p)
    id = p.doc()["id"]
    p.js("app.docs.create({ title: 'Meanwhile' })")
    p.fake.ai.answer(p.fake.ai.held.pop(0), "Into its own document.")
    wait_held(p)
    equal("the shown one is left alone", p.texts(), [""])
    equal("the words go into theirs", p.js("(id) => app.editor.blocks(id)[0].runs[0].text", id), "Into its own document.")
    p.click(".recording-job button:has-text('Cancel')")
    p.fake.ai.answer(p.fake.ai.held.pop(0), "Too late.")
    p.wait("document.querySelector('#toasts').textContent.includes('Stopped. What was written')")
    kept = p.js("(id) => app.editor.blocks(id).map(b => b.runs[0].text)", id)
    check("cancel keeps what was written and marks what is missing",
          len(kept) == 2 and kept[1].startswith("[Not written down: 00:00:") and "Too late" not in kept[1], kept)

    # Three failures in a row end it: the mark says how much is missing.
    p.fake.ai.hold.discard("transcribe")
    p.fake.ai.replies = [500, 500, 500]
    drop(p, recording(), "Broken.wav")
    asks(p, "Write down")
    p.button("Write it down")
    p.wait("document.querySelector('#toasts').textContent.includes('Writing down stopped')")
    marks = p.texts()
    check("the last mark reaches the end of the file", len(marks) == 3 and marks[2].split(" to ")[1] > marks[1].split(" to ")[1], marks)
    p.errors.clear()

    # While it is written down, leaving asks first.
    p.fake.ai.hold.add("transcribe")
    drop(p, recording(), "Leaving.wav")
    asks(p, "Write down")
    p.button("Write it down")
    wait_held(p)
    check("leaving the page would ask", p.js("app.voiceBusy() && !dispatchEvent(new Event('beforeunload', {cancelable: true}))"))
    p.js("() => void app.run('quit')")
    asks(p, "Stop writing down the recording?")
    p.button("Cancel")
    p.click(".recording-job button:has-text('Cancel')")
    p.fake.ai.answer(p.fake.ai.held.pop(0), "Too late.")
    p.wait("!app.recording")
    p.fake.ai.hold.clear()

    # A file that does not say how long it is may not be large.
    p.js("async () => { const {offer} = await import('/js/voice/recordings.js'); "
         "void offer(app, new File([new Uint8Array(201 << 20)], 'Huge.webm')).catch((e) => app.report(e)); }")
    asks(p, "Write down “Huge.webm”?")
    p.button("Write it down")
    p.wait("document.querySelector('#toasts').textContent.includes('up to 2 hours')")
    p.js("document.querySelector('#toasts').replaceChildren()")

    drop(p, wav([0.0] * (3000 * 7300), 3000), "Long.wav")
    asks(p, "Write down")
    p.button("Write it down")
    p.wait("document.querySelector('#toasts').textContent.includes('up to 2 hours')")
    check("a very long one is refused with the limit", True)
    pieces = p.js("""async () => { const { cut } = await import('/js/voice/recordings.js');
        const s = new Float32Array(16000 * 60).map((_, i) => Math.sin(i) * 0.3);
        return cut(s).map(([a, b]) => [a, b]); }""")
    check("speech without a pause is cut at 25 s at most, and nothing is left out", pieces[0][0] == 0 and pieces[-1][1] == 16000 * 60
          and all(a[1] == b[0] for a, b in zip(pieces, pieces[1:])) and max(b - a for a, b in pieces) <= 25 * 16000, pieces)

    # A service on the internet: asked about once for the whole file.
    p.context.request.patch(p.base + "/api/settings", headers=WRITE,
                            data={"cloud": {"speech": {"kind": "openai", "url": "https://speech.example/v1"}}})
    p.reload()
    p.js("app.prefs.set('engine', 'cloud')")
    sent = []

    def cloud(route):
        query = parse_qs(urlparse(route.request.url).query)
        if query.get("once") != ["1"]:
            return route.fulfill(**OFFLINE)
        sent.append(query)
        route.fulfill(json={"text": "Heard.", "raw": "Heard.", "action": None, "warning": None})

    p.context.route("**/api/transcribe?*", cloud)
    drop(p, recording(), "Cloud.wav")
    asks(p, "Write down")
    p.button("Write it down")
    asks(p, "speech.example")
    p.button("Just this once")
    p.wait("document.querySelector('#toasts').textContent.includes('“Cloud.wav” is written down')")
    equal("asked once, all passages sent", [len(sent), p.no_dialog()], [3, True])
    p.errors.clear()  # the refusal was on purpose
    p.close()


# ------------------------------------------------------------------ names

def test_names(open_page):
    p = open_page()
    new(p, title="Names")
    hear(p, "We met Heidi at the old Harbour.")
    p.js("app.editor.replaceText({ find: 'old', with: 'cold' })")
    p.js("app.editor.replaceText({ find: 'Heidi', with: 'Haydee' })")
    p.wait("document.querySelector('#toasts').textContent.includes('Remember „Haydee“ for this document?')")
    equal("never without asking", p.doc()["settings"].get("names", ""), "")
    press(p, "Remember")
    equal("added to the document's names", p.doc()["settings"]["names"], "Haydee")
    hear(p, "Then Heidi left.")
    p.js("app.editor.replaceText({ find: 'Heidi', with: 'Haydee', all: true })")
    p.wait_for_timeout(2500)
    check("offered once", "Remember „" not in p.toasts(), p.toasts())
    p.close()


# ------------------------------------------------------------------ settings

def test_better_assistant_hint(open_page):
    hint = "A better assistant is available for your computer."
    # (what is used, its share of passages wholly right, retired, whether the hint comes)
    for used, right, retired, said in (("e2b", 79, False, True), ("close", 87, True, False),
                                       ("unmeasured", None, False, False), ("old", None, True, True)):
        p = open_page()
        p.fake.assistant = [{**model("best-" + used, "Best", 3000, downloaded=False), "right": 89, "retired": False},
                            {**model(used, "Used", 2000, downloaded=True), "right": right, "retired": retired}]
        p.fake.recommended = "best-" + used
        p.context.request.patch(p.base + "/api/settings", headers=WRITE, data={"setup_done": True})
        p.reload()
        p.ready()
        p.js("app.refreshEngines()")
        equal(f"hint when {used} ({right}) is used and 89 is recommended", hint in p.toasts(), said)
        p.close()



def test_voice_settings(open_page):
    p = open_page()
    new(p, "Start.")
    p.js("app.show('settings/voice')")
    p.wait("Boolean(document.querySelector('#phrase-say'))")
    check("changes are shown first unless switched off", p.pg.is_checked("#review"))
    p.pg.fill("#phrase-say", "my sign off")
    p.pg.fill("#phrase-write", "Kind regards, Ayşe")
    p.locator(".phrase button[type=submit]").click()
    p.wait("app.settings.phrases.length === 1 && document.querySelectorAll('.phrases li').length === 1")
    equal("kept by the server", p.context.request.get(p.base + "/api/settings").json()["phrases"], [{"say": "my sign off", "write": "Kind regards, Ayşe"}])
    p.locator(".phrases button", has_text="Delete").click()
    p.wait("app.settings.phrases.length === 0")
    p.js("document.querySelector('dialog[open]').close()")
    press(p, "Undo")
    p.wait("app.settings.phrases.length === 1")
    hear(p, "My sign off.")
    equal("and used", p.texts(), ["Start. Kind regards, Ayşe"])
    p.js("app.show('settings/shortcuts')")
    p.wait("Boolean(document.querySelector('#wordkeys'))")
    p.pg.check("#wordkeys")
    equal("Word's keys", p.js("app.prefs.get('word_keys')"), "1")
    p.js("app.prefs.set('word_keys', '0')")
    p.close()


# ------------------------------------------------------------------ the keyboard and the cards

FOCUS = """() => { const a = document.activeElement;
    return a.closest('.vi-page') ? 'page' : a.closest('.review') ? 'review ' + a.textContent
        : a.closest('.toast') ? 'card ' + a.closest('.toast').dataset.text : a.tagName }"""


def focused(p, name, want):
    got = p.js(FOCUS)
    check(name, got.startswith(want), got)


def test_cards_by_keyboard(open_page):
    p = open_page()
    new(p, "One. Two.")
    p.js("app.message('Older news.', { sticky: true })")
    hear(p, "Cut the end.", [LAST])
    p.key("F6")
    focused(p, "F6 goes to the newest card", "card “Cut the end.”")
    p.key("Escape")
    focused(p, "Esc goes back to the text", "page")
    p.key("F6")
    p.key("F6")
    focused(p, "F6 again goes to the card before", "card Older news.")
    p.key("Escape")
    p.key("F6")
    p.key("Enter", 300)
    focused(p, "after a card's button the page has the focus", "page")
    equal("and Undo was done", p.texts(), ["One. Two."])
    p.js("app.message('Newest.', { sticky: true })")
    p.key("F6")
    p.key("Enter", 300)
    focused(p, "closing one card goes on to the next", "card “Cut the end.”")
    for _ in range(2):
        p.locator(".toast button[aria-label='Close message']").last.focus()
        p.key("Enter", 300)
    focused(p, "and after the last to the page", "page")
    p.close()


def rewrite(p, text="Send me the file.", wording="Please send me the file."):
    new(p, text)
    p.fake.ai.new_text.append(wording)
    hear(p, "Make this friendlier.", [call("rewrite", target={"unit": "paragraph", "which": "first"}, instruction="friendlier")])
    p.wait("Boolean(document.querySelector('.review'))")


def review_key(p, label):
    p.locator(".review button", has_text=label).focus()
    p.key("Enter", 300)


def buttons(p):
    return p.locator("#toasts .toast button.link:not(.more)").all_inner_texts()


def test_review_by_keyboard(open_page):
    p = open_page()
    rewrite(p)
    p.fake.ai.new_text.append("Could I have the file?")
    review_key(p, "Try again")
    p.wait("document.querySelector('.review-text').textContent.includes('Could')")
    focused(p, "Try again keeps the focus", "review Try again")
    p.key("Escape")
    focused(p, "Esc leaves the review for the text", "page")
    review_key(p, "Use it")
    focused(p, "after Use it the page has the focus", "page")
    p.js("document.querySelector('#toasts').replaceChildren()")
    rewrite(p)
    review_key(p, "Keep the old")
    focused(p, "after Keep the old too", "page")
    p.close()


def test_the_card_of_a_review_is_not_left_behind(open_page):
    p = open_page()
    stale = lambda: "Have a look" in p.toasts()
    rewrite(p)
    press_in = lambda label: (p.click(f".review button:has-text('{label}')"), p.wait_for_timeout(200))
    press_in("Keep the old")
    check("Keep the old is said", "Kept the old wording" in p.toasts() and not stale(), p.toasts())
    equal("nothing to undo any more", buttons(p), ["Write it instead"])

    p.js("document.querySelector('#toasts').replaceChildren()")
    rewrite(p)
    p.js("app.editor.replaceText({ find: 'Send', with: 'Hand' })")
    press_in("Use it")
    check("so is a change that came between", "changed meanwhile" in p.toasts() and not stale(), p.toasts())
    equal("and again no Undo", buttons(p), ["Write it instead"])

    p.js("document.querySelector('#toasts').replaceChildren()")
    rewrite(p)
    press_in("Use it")
    check("Use it replaces the card", "Rewrote the passage" in p.toasts() and not stale(), p.toasts())

    # Among other words: the card of the whole passage.
    p.js("document.querySelector('#toasts').replaceChildren()")
    new(p, "Long old words.")
    p.fake.ai.new_text.append("Short.")
    heard = "Make the first paragraph shorter."
    hear(p, "Before. " + heard, {"calls": [], "parts": [{"text": "Before."}, {"heard": heard, "calls": [
        call("rewrite", target={"unit": "paragraph", "which": "first"}, instruction="shorter")]}]})
    p.wait("Boolean(document.querySelector('.review'))")
    press_in("Keep the old")
    check("also among other words", "Kept the old wording" in p.toasts() and not stale(), p.toasts())
    p.close()


def confirm(p, said, calls):
    p.fake.ai.calls.append(calls)
    p.js("(s) => void (window.job = app.assistant.handle({docId: app.docs.current.id, lang: 'en', text: s, raw: s}))", said)


def test_undo_takes_a_made_document_away(open_page):
    p = open_page()
    p.context.route("**/api/assistant/diagram", lambda r: r.fulfill(json={"title": "Family", "mermaid": "flowchart LR\n  a --> b", "note": None}))
    home = new(p, "Ann is Ben's mother.", title="Story")
    for said, tool in (("Start a new document", call("new_document")), ("Draw the characters", call("diagram", kind="characters"))):
        p.js("document.querySelector('#toasts').replaceChildren()")
        confirm(p, said, [tool])
        if tool["tool"] == "new_document":
            asks(p, "start a new one?")
            p.button("Yes")
        p.js("job")
        made = p.doc()["id"]
        press(p, "Undo")
        p.wait("!app.docs.tabs.some(d => d.id !== '%s')" % home)
        equal(f"{said}: Undo takes it to the trash", [p.doc()["id"], made in p.listed()], [home, False])
        check(f"{said}: and says so", "Undone." in p.toasts() and "to the trash" in p.toasts(), p.toasts())

        p.js("document.querySelector('#toasts').replaceChildren()")
        confirm(p, said, [tool])
        if tool["tool"] == "new_document":
            asks(p, "start a new one?")
            p.button("Yes")
        p.js("job")
        made = p.doc()["id"]
        p.js("() => { app.editor.focus(); app.editor.select({ from: 1 }) }")
        p.type("Mine ")
        press(p, "Undo")
        check(f"{said}: a changed one stays", made in p.listed() and len(p.tabs()) == 2, p.tabs())
        check(f"{said}: which is said, not 'Undone.'", "stays" in p.toasts() and "Undone." not in p.toasts(), p.toasts())
        p.js("async (id) => { await app.docs.remove(id) }", made)
    p.close()


def main():
    if not BINARY.exists():
        raise SystemExit(f"FAIL build first: {BINARY} is missing")
    names = [a for a in sys.argv[1:] if "/" not in a]
    assert all("test_" + n in globals() for n in names), f"no such test among {names}"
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
            browser = launch(pw, microphone=tmp / "mic.wav")
            for test in can_run(tests):
                print("--", test.__name__[5:], flush=True)
                opened = []

                def open_page():
                    opened.append(run.Page(browser, f"{address(port)}/?k={key}"))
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
