#!/usr/bin/env python3
"""Browser tests of AI editing: suggestions in the text, the panel, the start
dialog and the rulesets, against a stand-in for the server's editing routes.
  python tests/ui/editing.py [name...] [part/parts]
`speed` runs only when named; alone."""

import json, os, re, shutil, subprocess, sys, tempfile, time, traceback
from pathlib import Path
from urllib.parse import parse_qs, urlparse

from playwright.sync_api import sync_playwright

sys.path.insert(0, str(Path(__file__).resolve().parent))
import run  # noqa: E402
from run import wav_bytes, address, can_run, check, equal, failed, launch, reset_prefs, start_server  # noqa: E402

IDS = "edit_with_ai next_change previous_change accept_change reject_change accept_all_changes reject_all_changes stop_editing rulesets"



RULES = [("proofreading", "Proofreading", "Spelling, grammar and punctuation.", "mistakes"),
         ("article", "Article", "Clear and to the point.", "light")]
STRATEGIES = [("quick", "Quick", "One look: for a last check."), ("careful", "Careful", "Every change is looked at twice."),
              ("thorough", "Thorough", "Reads everything first."), ("house", "Publishing house", "For a whole book.")]


class Server:
    """Stands in for the editing routes of section 3."""

    def __init__(self):
        self.rules = [{"id": i, "name": n, "about": a, "text": "Change only mistakes.", "level": level, "shipped": True, "changed": False}
                      for i, n, a, level in RULES]
        self.shipped = {r["id"]: dict(r) for r in self.rules}
        self.jobs, self.decided, self.asked, self.started, self.gone = {}, [], [], [], []
        # What the next job will find.
        self.next = []
        self.state = "done"
        # Whether the one model of "house" is there.
        self.large = False
        self.began, self.tells = 1000, True

    def job(self, doc, changes=None, state=None):
        changes = self.next if changes is None else changes
        # `began` tells one job from the next; 0.2.0's server does not send it.
        self.began += 1
        self.jobs[doc] = {**({"began": self.began} if self.tells else {}), "state": state or self.state, "words": 8200, "done": 1900, "seconds_left": 360, "changes": [
            {"id": i + 1, "p": 0, "before": "", "after": "", "kind": "wording", "why": "it reads better", "state": "open", **c}
            for i, c in enumerate(changes)]}

    def facts(self, doc, after=0):
        job = self.jobs.get(doc)
        if not job:
            return {"state": "none"}
        return {**job, "ruleset": "article", "strategy": "careful", "model": "helper-small", "notes": [], "error": None,
                "changes": [c for c in job["changes"] if c["id"] > after]}

    def states(self, doc):
        return [c["state"] for c in self.jobs[doc]["changes"]]

    def handle(self, route):
        request = route.request
        url = urlparse(request.url)
        path, method = url.path, request.method
        body = request.post_data_json if request.post_data else None
        if path == "/api/editing":
            return route.fulfill(json={
                "strategies": [{"id": i, "name": n, "about": a, "needs": {"id": "large", "name": "Large 35B", "downloaded": self.large} if i == "house" else None}
                               for i, n, a in STRATEGIES], "rulesets": self.rules,
                "jobs": [{"doc": d, "title": "Waiting text", "state": j["state"], "open": sum(c["state"] == "open" for c in j["changes"])}
                         for d, j in self.jobs.items()]})
        if path.startswith("/api/rulesets"):
            id = path.removeprefix("/api/rulesets").strip("/")
            rule = next((r for r in self.rules if r["id"] == id), None)
            if method == "POST":
                rule = {"id": body.get("id") or f"own{len(self.rules)}{len(self.asked)}", **{k: body[k] for k in ("name", "about", "text", "level")},
                        "shipped": False, "changed": False}
                self.rules.append(rule)
            elif method == "PUT":
                rule.update(body, changed=rule["shipped"])
            else:
                gone = dict(rule)
                if rule["shipped"]:
                    rule.update(self.shipped[id])
                else:
                    self.rules.remove(rule)
                rule = gone
            return route.fulfill(json=rule)
        doc, _, what = path.removeprefix("/api/docs/").partition("/editing")
        if what == "/estimate":
            return route.fulfill(json={"words": 40 if "from" in body else 8200, "seconds": {"quick": 100, "careful": 360, "thorough": 7200, "house": 30000}[body["strategy"]],
                                       "measured": body["strategy"] != "thorough"})
        if what == "/decide":
            if doc not in self.jobs:
                return route.fulfill(status=400, json={"error": "this document is not being edited"})
            if body.get("began") != self.jobs[doc].get("began"):
                return route.fulfill(status=409, json={"error": "these suggestions are of an earlier time", "code": "other_job"})
            self.decided.append(body["changes"])
            for d in body["changes"]:
                self.jobs[doc]["changes"][d["id"] - 1]["state"] = d["state"]
            return route.fulfill(json={})
        if what == "/notes":
            return route.fulfill(json={"title": "Test", "markdown": "# Notes for this text\n\n- British spelling\n\n## People and things\n\n- Ann: has green eyes\n"})
        if what in ("/pause", "/resume"):
            self.jobs[doc]["state"] = "paused" if what == "/pause" else "running"
            return route.fulfill(json={})
        if method == "POST":
            self.started.append(body)
            self.job(doc)
        if method == "DELETE":
            self.gone.append(doc)
            self.jobs.pop(doc, None)
            return route.fulfill(json={})
        after = int(parse_qs(url.query).get("after", ["0"])[0])
        if method == "GET":
            self.asked.append((time.time(), doc, after))
        route.fulfill(json=self.facts(doc, after))


def change(text, old, new, p=0, **more):
    at = text.index(old)
    return {"p": p, "old": old, "new": new, "before": text[max(0, at - 40):at], "after": text[at + len(old):at + len(old) + 40], **more}


TEXT = "The colour of the door was very very red, and nobody answerd."
CHANGES = [change(TEXT, "colour", "color", kind="consistency", why="the text uses American spelling"),
           change(TEXT, "very very ", "very ", kind="repetition", why="the word is there twice"),
           change(TEXT, "answerd", "answered", kind="spelling", why="a letter is missing")]
AFTER = "The color of the door was very red, and nobody answered."

SHOWN = """() => ({old: [...document.querySelectorAll('.vi-page del.vi-del')].map(e => e.textContent),
                  new: [...document.querySelectorAll('.vi-page ins.vi-ins')].map(e => e.textContent)})"""


# What a screen reader is told: nothing from inside a hidden panel.
SAID = """[...document.querySelectorAll("p.sr-only[role=status]")].filter(e => !e.closest('[hidden]')).map(e => e.textContent).join()"""


class Page(run.Page):
    def __init__(self, browser, url, **options):
        super().__init__(browser, url, **options)
        self.server = Server()
        self.fake.assistant[0]["downloaded"] = True
        for pattern in ("**/api/editing", "**/api/rulesets**", "**/api/docs/*/editing**"):
            self.context.route(pattern, self.server.handle)
        self.reload()

    def shown(self):
        return self.js(SHOWN)

    def shot(self, name):
        super().shot("editing-" + name)

    def suggest(self, changes, blocks=(TEXT,), mode="rich", state="done"):
        """A new document with these paragraphs, and a finished job for it."""
        self.js("([mode, blocks]) => app.docs.create({mode, title: 'Test', blocks: blocks.map(b => typeof b === 'string' ? {style: 'p', runs: b ? [{text: b}] : []} : b)})",
                [mode, list(blocks)])
        self.saved()
        doc = self.doc()["id"]
        self.server.next, self.server.state = list(changes), state
        self.js("app.editor.focus()")
        self.js("void app.run('edit_with_ai')")
        self.pg.wait_for_selector("dialog.editing[open]")
        self.button("Suggest changes")
        self.wait("!document.querySelector('#changes').hidden && !document.querySelector('dialog[open]')")
        return doc

    def told(self, doc, want):
        end = time.time() + 10
        while self.server.states(doc) != want and time.time() < end:
            self.pg.wait_for_timeout(50)
        equal("the server is told", self.server.states(doc), want)

    def count(self, n):
        self.wait(f"app.editing.open === {n} && document.querySelectorAll('#changes li').length === {n}")

    def panel(self, name, nth=0):
        self.pg.locator("#changes").get_by_role("button", name=re.compile("^" + name)).nth(nth).click()

    def end(self, at=0):
        """The cursor at the end of this paragraph."""
        self.js("""(at) => { let pos = 0; const blocks = app.editor.blocks();
            for (let i = 0; i <= at; i++) pos += blocks[i].runs.reduce((n, r) => n + r.text.length, 0) + (i < at ? 2 : 1);
            app.editor.select({from: pos}); app.editor.focus() }""", at)

    def cursor(self, offset):
        self.js("(o) => { app.editor.select({from: 1 + o}); app.editor.focus() }", offset)


# ------------------------------------------------------------------ tests

def test_start(open_page):
    p = open_page()
    p.new_doc(TEXT)
    p.server.next = CHANGES
    p.js("void app.run('edit_with_ai')")
    p.wait_for_selector("dialog.editing[open]")
    p.wait("document.querySelectorAll('dialog .time')[2].textContent !== ''")
    said = p.dialog()
    check("first use explains", "Nothing changes until you accept" in said, said)
    check("each strategy has its sentence and time", "Every change is looked at twice." in said and "About 6 minutes for 8,200 words." in said
          and "About 2 hours for 8,200 words (a first guess)." in said, said)
    check("no selection to choose", "you selected" not in said, said)
    p.shot("dialog")
    p.locator("dialog input[value=here]").check()
    p.wait("document.querySelector('dialog .time').textContent.includes('40 words')")
    p.fill("#editing-wish", "keep it short")
    p.button("Suggest changes")
    p.count(3)
    equal("what is asked for", p.server.started, [{"ruleset": "proofreading", "strategy": "careful", "wish": "keep it short",
                                                  "model": "helper-small", "from": 0}])
    equal("shown in the text", p.shown(), {"old": ["colour", "very ", "answerd"], "new": ["color", "answered"]})
    # Finished: there is nothing left to stop, and what is open is asked about.
    controls = p.locator("#changes .controls button, #changes [data-is] > button")
    check("a finished job is closed, not stopped", "Close" in controls.all_inner_texts() and "Stop" not in controls.all_inner_texts(), controls.all_inner_texts())
    p.locator("#changes").get_by_role("button", name="Close").click()
    p.wait_for_selector("dialog[open]")
    p.button("Stop and remove")
    p.wait("document.querySelector('#changes').hidden")
    equal("stopped, nothing left in the text", p.shown(), {"old": [], "new": []})
    check("the job is removed", p.server.gone == [p.doc()["id"]], p.server.gone)
    p.js("void app.run('edit_with_ai')")
    p.wait_for_selector("dialog.editing[open]")
    check("explained only once", "Nothing changes until" not in p.dialog(), p.dialog())
    p.key("Escape")
    p.fake.assistant[0]["downloaded"] = False
    p.js("app.refreshEngines()")
    p.js("void app.run('edit_with_ai')")
    p.wait_for_selector("dialog.editing[open]")
    check("without a model it says so", "needs an assistant model" in p.dialog(), p.dialog())
    p.shot("missing")
    p.button("Open Settings")
    p.wait_for_selector("dialog.settings[open]")
    p.close()


def test_not_in_the_document(open_page):
    p = open_page()
    p.suggest(CHANGES)
    p.count(3)
    equal("the document", p.texts(), [TEXT])
    equal("saved", p.stored(), [TEXT])
    equal("counted", p.js("app.editor.stats()"), {"words": 12, "characters": len(TEXT), "paragraphs": 1})
    equal("find does not see new words", p.js("app.editor.find('answered').length"), 0)
    equal("find sees the old", p.js("app.editor.find('very very').length"), 1)
    equal("read aloud", p.js("app.editor.sentences('all').list.map(s => s.text)"), [TEXT])
    out = p.context.request.post(f"{p.base}/api/docs/{p.doc()['id']}/export?format=text", headers=run.WRITE).json()
    equal("exported", Path(out["path"]).read_text().strip(), TEXT)
    p.js("app.editor.select({from: 1, to: 20})")
    run.grant(p.context, "clipboard-read", "clipboard-write")
    p.key("Control+c")
    equal("copied", run.copied(p), TEXT[:19])
    p.close()


def test_accept_and_undo(open_page):
    p = open_page()
    runs = [{"text": "The "}, {"text": "colour", "b": True}, {"text": " of ", "i": True},
            {"text": "teh", "link": "https://example.org/", "i": True}, {"text": " door¹ is red"}]
    text = "The colour of teh door¹ is red"
    doc = p.suggest([change(text, "colour", "color"), change(text, "teh", "the"), change(text, "red", "red,")],
                    blocks=[{"style": "p", "runs": runs}])
    p.count(3)
    rev = p.js("app.docs.current.rev")
    p.panel("Reject:", 2)
    p.count(2)
    p.told(doc, ["open", "open", "rejected"])
    equal("rejecting saves nothing", (p.js("app.docs.current.rev"), p.js("app.docs.stored")), (rev, True))
    p.key("Control+z")
    p.count(3)
    p.told(doc, ["open", "open", "open"])
    p.panel("Accept:", 0)
    p.count(2)
    p.panel("Accept:", 0)
    p.count(1)
    accepted = p.blocks()[0]["runs"]
    equal("bold, italic and links stay", accepted, [{"text": "The "}, {"text": "color", "b": True}, {"text": " of ", "i": True},
          {"text": "the", "link": "https://example.org/", "i": True}, {"text": " door¹ is red"}])
    p.told(doc, ["accepted", "accepted", "open"])
    p.js("app.editor.focus()")
    p.key("Control+z")
    p.count(2)
    equal("one Undo takes one back", p.texts(), ["The color of teh door¹ is red"])
    p.told(doc, ["accepted", "open", "open"])
    p.key("Control+z")
    p.count(3)
    equal("and the other, with its marks", p.blocks()[0]["runs"], runs)
    p.told(doc, ["open", "open", "open"])
    p.key("Control+Shift+z")
    p.count(2)
    p.told(doc, ["accepted", "open", "open"])
    p.panel("Accept:", 1)
    p.count(1)
    equal("an added comma", p.texts(), ["The color of teh door¹ is red,"])
    p.js("app.editor.focus()")
    p.key("Control+z")
    p.count(2)
    equal("taken back", p.texts(), ["The color of teh door¹ is red"])
    p.close()


def test_all_and_kinds(open_page):
    p = open_page()
    doc = p.suggest(CHANGES)
    p.count(3)
    p.select_option("#changes select", "spelling")
    p.wait("document.querySelectorAll('#changes li').length === 1")
    p.panel("Accept all 1")
    p.wait("app.editing.open === 2 && document.querySelectorAll('#changes li').length === 2")
    equal("only that kind", p.texts(), ["The colour of the door was very very red, and nobody answered."])
    p.panel("Accept all 2")
    p.count(0)
    equal("all", p.texts(), [AFTER])
    p.told(doc, ["accepted"] * 3)
    p.wait("document.querySelector('.changes-status').textContent.startsWith('Finished')")
    p.js("app.editor.focus()")
    p.key("Control+z")
    p.count(2)
    equal("one step", p.texts(), ["The colour of the door was very very red, and nobody answered."])
    p.panel("Reject all 2")
    p.count(0)
    p.told(doc, ["rejected", "rejected", "accepted"])
    p.js("app.editor.focus()")
    p.key("Control+z")
    p.count(2)
    p.told(doc, ["open", "open", "accepted"])
    p.close()


def test_places(open_page):
    p = open_page()
    doc = p.suggest(CHANGES, blocks=[TEXT, "Another line."])
    p.count(3)
    there = {"old": ["colour", "very ", "answerd"], "new": ["color", "answered"]}
    p.cursor(0)
    p.type("So. ")
    p.end()
    p.type(" Then.")
    equal("typing before and after", p.shown(), there)
    p.cursor(7)
    p.js("""() => { const data = new DataTransfer(); data.setData('text/plain', 'pasted words ');
        document.querySelector('.vi-page').dispatchEvent(new ClipboardEvent('paste', {clipboardData: data, bubbles: true, cancelable: true})) }""")
    equal("pasting", p.shown(), there)
    p.cursor(0)
    p.key("Enter")
    equal("a new paragraph before", p.shown(), there)
    other = p.js("app.docs.create()")
    p.wait("document.querySelector('#changes').hidden")
    equal("another document has none", p.shown(), {"old": [], "new": []})
    p.js("(id) => app.docs.open(id)", doc)
    p.count(3)
    equal("and back", p.shown(), there)
    p.saved()
    p.reload()
    p.js("(id) => app.docs.open(id)", doc)
    p.count(3)
    equal("after a reload, a paragraph further down", p.shown(), there)
    # Editing the old words takes the suggestion away, Undo brings it back.
    at = p.js("app.editor.find('answerd')[0].from")
    p.js("(at) => { app.editor.select({from: at + 3}); app.editor.focus() }", at)
    p.type("zz")
    p.count(2)
    equal("an edited one goes quietly", p.shown()["old"], ["colour", "very "])
    p.told(doc, ["open", "open", "rejected"])
    p.key("Control+z")
    p.count(3)
    p.told(doc, ["open", "open", "open"])
    p.js("(at) => { app.editor.select({from: at + 7}); app.editor.focus() }", at)
    p.type("s")
    p.count(2)
    p.key("Backspace")
    p.count(3)
    p.close()


def test_not_in_another_paragraph(open_page):
    p = open_page()
    blocks = ["I dont care.", "I dont know why nobody told me about the garden.", "And I dont mind."]
    p.suggest([change(blocks[1], "dont", "do not", p=1)], blocks=blocks, state="running")
    p.count(1)
    p.js("void app.editing.stop()")
    p.button("Stop and remove")
    p.wait("document.querySelector('#changes').hidden")
    # Both sides of it are edited before the change arrives.
    for edited, found in (("I really do see it.", 0), ("I really dont see it.", 1), ("Then I dont know why nobody told me about the garden.", 1)):
        doc = p.suggest([], blocks=blocks, state="running")
        p.js("([a, b]) => app.editor.edit((tr) => { const at = tr.doc.child(0).nodeSize + 1; tr.insertText(b, at, at + a.length) })", [blocks[1], edited])
        p.server.jobs[doc]["changes"] = [{"id": 1, "kind": "wording", "why": "x", "state": "open", **change(blocks[1], "dont", "do not", p=1)}]
        p.server.jobs[doc]["state"] = "done"
        p.wait("document.querySelector('.changes-status').textContent !== '' && !app.editing.busy")
        p.count(found)
        if found:
            p.js("app.editing.acceptAll()")
        equal(f"after “{edited}” only its own paragraph can change", p.texts(), [blocks[0], edited.replace("dont", "do not") if found else edited, blocks[2]])
        p.server.jobs.pop(doc)
    p.close()


def test_two_jobs(open_page):
    for tells in (False, True):
        p = open_page()
        p.server.tells = tells
        doc = p.suggest([change(TEXT, "colour", "color")])
        p.count(1)
        p.panel("Accept:")
        p.told(doc, ["accepted"])
        p.panel("Close")
        p.wait("document.querySelector('#changes').hidden")
        after = TEXT.replace("colour", "color")
        p.server.next = [change(after, "answerd", "answered")]
        p.js("void app.run('edit_with_ai')")
        p.wait_for_selector("dialog.editing[open]")
        p.button("Suggest changes")
        p.count(1)
        p.js("app.editor.focus()")
        p.key("Control+z")
        p.key("Control+Shift+z")
        p.count(1)
        equal(f"began {tells}: Undo and Redo of the first job decide nothing in the second", [p.texts(), p.server.states(doc), p.shown()["old"]], [[after], ["open"], ["answerd"]])
        if tells:
            # Stopped and begun anew in another window.
            p.server.job(doc, [change(after, "door", "gate"), change(after, "red", "blue")])
            p.panel("Reject:")
            p.count(2)
            equal("a late decision decides nothing in another job", p.server.states(doc), ["open", "open"])
            equal("the old suggestions go, those of the new job come", p.shown()["old"], ["door", "red"])
            equal("quietly", p.toasts(), "")
            # Nor does a button pressed for the first reach the second.
            p.server.gone.clear()
            for button in ("Resume", "Stop"):
                p.server.job(doc, [change(after, "door", "gate")], state="paused")
                p.reload()
                p.js("(id) => app.docs.open(id)", doc)
                p.count(1)
                p.server.job(doc, [change(after, "door", "gate"), change(after, "red", "blue")], state="paused")
                p.panel(button)
                if button == "Stop":
                    p.wait_for_selector("dialog[open]")
                    p.button("Stop and remove")
                p.count(2)
                equal(f"{button} does not reach a newer job", [p.server.jobs[doc]["state"], p.server.gone], ["paused", []])
                equal(f"{button}: said", "in another window" in p.toasts(), True)
        p.close()


def test_publishing_house(open_page):
    """Only with its model; asks, reads more than once, and shows its notes."""
    p = open_page()
    p.new_doc(TEXT)
    p.js("void app.run('edit_with_ai')")
    p.wait_for_selector("dialog.editing[open]")
    house = "dialog input[value=house]"
    check("without its model it cannot be chosen", p.is_disabled(house) and "Works only with Large 35B" in p.dialog(), p.dialog())
    p.shot("house-missing")
    p.key("Escape")
    p.server.large = True
    question = {**change(TEXT, "the door", "the door"), "kind": "question", "why": "The door was blue before. Which is right?"}
    p.server.next = [*CHANGES, question]
    p.js("void app.run('edit_with_ai')")
    p.wait_for_selector("dialog.editing[open]")
    p.locator(house).check()
    p.button("Suggest changes")
    p.wait("app.editing.open === 4")
    equal("asked for with its own model", [p.server.started[-1][k] for k in ("strategy", "model")], ["house", "large"])
    equal("a question changes nothing", [p.shown(), p.js("document.querySelector('.vi-question').textContent")],
          [{"old": ["colour", "very ", "answerd"], "new": ["color", "answered"]}, "the door"])
    p.click(".vi-question")
    p.wait("!document.querySelector('#change-card').hidden")
    card = p.inner_text("#change-card")
    check("the question is asked at its place", "The door was blue before." in card and "Accept" not in card and "Done" in card, card)
    p.shot("question")
    p.js("app.run('accept_all_changes')")
    p.wait("app.editing.open === 1")
    equal("accepting all answers no question", p.js("app.editor.blocks()[0].runs.map(r => r.text).join('')"), AFTER)
    p.click(".vi-question")
    p.js("app.run('accept_change')")
    equal("nor does accepting it", p.js("app.editing.open"), 1)
    check("which is said", "choose Done" in p.toasts(), p.toasts())
    p.locator("#change-card").get_by_role("button", name="Done").click()
    p.wait("app.editing.open === 0")
    p.close()


def test_review_bar(open_page):
    """As tracked changes: views, the window at a change, and what is read."""
    p = run.real_voice(open_page)
    doc = p.suggest(CHANGES)
    p.count(3)
    check("the bar is there", p.is_visible("#reviewbar"))
    seen = "() => document.querySelector('.vi-page p').innerText"
    p.locator("#reviewbar").get_by_role("button", name="New", exact=True).first.click()
    equal("New: as it would be", p.js(seen), AFTER)
    p.locator("#reviewbar").get_by_role("button", name="Old", exact=True).first.click()
    equal("Old: as it is", p.js(seen), TEXT)
    equal("the text itself is the same in every view", p.js("app.editor.blocks()[0].runs.map(r => r.text).join('')"), TEXT)
    # Nothing is deleted that is not seen.
    p.js("app.editor.select({from: 1, to: 6})")
    p.js("app.editor.focus()")
    p.key("Backspace")
    equal("deleting shows all changes first", [p.js("document.querySelector('#mount').dataset.suggestions"), p.js("app.editor.blocks()[0].runs.map(r => r.text).join('')")], ["marked", TEXT])
    check("a line in the margin", p.js("getComputedStyle(document.querySelector('.vi-has-change'), '::after').borderInlineStartWidth") == "2px")
    p.click("del.vi-del >> nth=0")
    p.wait("!document.querySelector('#change-card').hidden")
    check("the window says what and why", "the text uses American spelling" in p.inner_text("#change-card"), p.inner_text("#change-card"))
    p.shot("card")
    equal("which one of how many", p.inner_text("#reviewbar .count"), "1 of 3")

    spoken, silence = [], wav_bytes(0.02)
    p.context.route("**/api/speak", lambda r: (spoken.append(r.request.post_data_json["text"]), r.fulfill(body=silence, content_type="audio/wav")))
    p.locator("#change-card").get_by_role("button", name="Hear the sentence with the change").click()
    p.wait("app.reading.on === false")
    equal("this change alone", spoken, [TEXT.replace("colour", "color")])
    spoken.clear()
    p.js("app.reading.start('chapter')")
    p.wait("!app.reading.on")
    equal("reading says the old words at first", spoken, [TEXT])
    spoken.clear()
    p.locator("#reviewbar").get_by_role("group", name="Read aloud").get_by_role("button", name="New").click()
    p.js("app.reading.start('chapter')")
    p.wait("!app.reading.on")
    equal("and the new ones when chosen", spoken, [AFTER])

    # Markdown is read without its signs, and two sentences keep the space between them.
    p.close()
    p = run.real_voice(open_page)
    p.context.route("**/api/speak", lambda r: (spoken.append(r.request.post_data_json["text"]), r.fulfill(body=silence, content_type="audio/wav")))
    two = "She **saw** teh sea. It were grey."
    doc = p.suggest([change(two, "teh", "the"), change(two, "were", "was"), change(two, "grey", "blue")], blocks=[two], mode="markdown")
    p.count(3)
    p.js("app.prefs.set('read_changes', 'new')")
    spoken.clear()
    p.js("app.reading.start('chapter')")
    p.wait("!app.reading.on")
    equal("Markdown with the new words", spoken, ["She saw the sea.", "It was blue."])
    p.key("F8")
    p.wait("!document.querySelector('#change-card').hidden")

    p.locator("#change-card").get_by_role("button", name="Close").click()
    check("closed it stays closed", not p.is_visible("#change-card"))
    p.locator("#reviewbar").get_by_role("button", name="Next suggestion").click()
    p.wait("!document.querySelector('#change-card').hidden")
    p.locator("#change-card").get_by_role("button", name="Accept").click()
    check("one is accepted", sorted(p.server.states(doc)) == ["accepted", "open", "open"] or p.wait("app.editing.open === 2") is None)
    equal("the next one is shown", p.inner_text("#reviewbar .count"), "2 of 2")
    p.locator("#reviewbar").get_by_role("button", name="List of suggestions").click()
    p.wait("document.querySelector('#changes').hidden")
    check("the list goes, the bar stays", p.is_visible("#reviewbar"))
    p.key("F8")
    check("also at the next one", not p.is_visible("#changes"))
    p.locator("#reviewbar").get_by_role("button", name="List of suggestions").click()
    p.wait("!document.querySelector('#changes').hidden")
    p.js("void app.run('stop_editing')")
    p.wait_for_selector("dialog[open]")
    p.button("Stop and remove")
    p.wait("document.querySelector('#reviewbar').hidden")
    check("nothing of it is left", not p.is_visible("#change-card") and p.js("!document.querySelector('#mount').dataset.suggestions"))
    p.close()


def test_notes_shown(open_page):
    p = open_page()
    p.server.large = True
    p.server.facts, facts = (lambda doc, after=0: {**facts(doc, after), "strategy": "house", "round": "again", "again": 2}), p.server.facts
    p.suggest(CHANGES, state="running")
    p.wait("document.querySelector('.changes-status').textContent.includes('Going over what changed')")
    p.locator("#reviewbar").get_by_role("button", name="Notes of the editor").click()
    p.wait_for_selector("dialog[open]")
    check("the notes", "Ann: has green eyes" in p.dialog(), p.dialog())
    p.shot("notes")
    p.button("Keep as a document")
    p.wait("app.docs.current.title === 'Notes on Test'")
    equal("kept as a document", p.js("app.editor.blocks().length"), 7)
    p.close()


def test_heard_while_hidden(open_page):
    p = open_page()
    p.suggest(CHANGES)
    p.count(3)
    p.panel("Hide")
    p.wait("document.querySelector('#changes').hidden")
    p.js("""() => { const live = document.querySelector("p.sr-only[role=status]"); live.textContent = "";
        new MutationObserver(() => (window.heard = !live.closest("[hidden]"))).observe(live, { childList: true }) }""")
    p.key("F8")
    p.wait("window.heard !== undefined")
    equal("F8 is read out as soon as it is pressed", p.js("window.heard"), True)
    p.close()


def test_lifecycle(open_page):
    p = open_page()
    doc = p.suggest(CHANGES, blocks=[TEXT, "Another line."])
    p.count(3)
    p.saved()
    p.js("(id) => void app.docs.close(id)", doc)
    p.wait_for_selector("dialog[open]")
    p.button("Keep in VocalInk")
    p.wait("document.querySelector('#changes').hidden")
    p.js("(id) => app.docs.open(id)", doc)
    p.count(3)
    # What another program or window changed is read anew.
    p.js("(id) => { app.editor.replace({...app.docs.current, blocks: app.editor.blocks()}); app.emit('document', id) }", doc)
    p.count(3)
    p.cursor(len(TEXT) - len(" nobody answerd."))
    p.js("app.editor.insertDictated('then')")
    p.count(3)
    equal("dictated words beside a change leave it", p.shown()["old"], ["colour", "very ", "answerd"])
    check("and are written", "then" in p.texts()[0], p.texts())
    # Stopped in another window: the next decision here finds out.
    p.server.jobs.pop(doc)
    p.panel("Accept:")
    p.wait("document.querySelector('#changes').hidden")
    equal("its suggestions go", p.shown(), {"old": [], "new": []})
    equal("without an error", p.toasts(), "")
    p.close()


def test_modes(open_page):
    p = open_page()
    source = "A **bold** teh word and a [link](https://example.org/)."
    for mode in ("markdown", "text"):
        doc = p.suggest([change(source, "teh", "the"), change(source, "**bold**", "**brave**", p=0)], blocks=[source, "Next line."], mode=mode)
        p.count(2)
        p.end(1)
        p.wait("document.querySelector('.vi-page > p').innerText.includes('**')")
        check(f"{mode}: the source and the change show", "**" in p.js("document.querySelector('.vi-page > p').innerText"))
        p.panel("Accept all 2")
        p.count(0)
        equal(f"{mode}: accepted", p.texts(), [source.replace("teh", "the").replace("bold", "brave"), "Next line."])
    p.close()


def test_keyboard(open_page):
    p = open_page()
    doc = p.suggest(CHANGES)
    p.count(3)
    what = "document.activeElement.getAttribute('aria-label')"
    equal("what a change says", p.get_attribute("#changes li button.what", "aria-label"),
          "Replace “colour” with “color”, because the text uses American spelling. Consistency")
    check("it is a list", p.js("document.querySelector('#changes ol').getAttribute('aria-label')") == "Suggested changes")
    p.end()
    p.key("F8")
    equal("F8 chooses, from the cursor on round", p.js("app.editor.currentChange"), 1)
    check("the page keeps the keyboard", p.js("Boolean(document.activeElement.closest('.vi-page'))"))
    check("it is read out", "Replace “colour”" in p.js(SAID), p.js(SAID))
    p.key("F8")
    p.key("Shift+F8")
    equal("and back", p.js("app.editor.currentChange"), 1)
    p.key("Control+Alt+a")
    p.count(2)
    equal("accept goes on to the next", (p.js("app.editor.currentChange"), p.texts()[0][4:9]), (2, "color"))
    p.key("Control+Alt+r")
    p.count(1)
    equal("reject too", p.js("app.editor.currentChange"), 3)
    p.key("Control+z")
    p.key("Control+z")
    p.count(3)
    p.focus("#changes li button.what")
    p.key("ArrowDown")
    check("arrows move in the list", "very very" in p.js(what), p.js(what))
    equal("one stop for Tab", p.js("document.querySelectorAll('#changes ol button[tabindex=\"0\"]').length"), 3)
    p.key("Tab")
    equal("to its Accept", p.js(what), "Accept: Replace “very very ” with “very ”")
    p.key("Enter")
    p.count(2)
    check("the focus goes on to the next change", "answerd" in p.js(what), p.js(what))
    p.key("Tab")
    p.key("Tab")
    p.key("Enter")
    p.count(1)
    check("the last one gone, the one before has it", "colour" in p.js(what), p.js(what))
    p.key("Escape")
    check("Esc goes back to the text", p.js("Boolean(document.activeElement.closest('.vi-page'))"))
    p.panel("Accept:")
    p.count(0)
    p.close()


def test_nothing_found(open_page):
    p = open_page()
    p.suggest([])
    equal("said plainly", p.inner_text(".changes-status"), "Nothing to change was found.")
    p.js("void app.run('edit_with_ai')")
    p.wait_for_selector("dialog.editing[open]")
    p.key("Escape")
    p.close()


def test_progress(open_page):
    p = open_page()
    doc = p.suggest(CHANGES[:1], state="running")
    p.count(1)
    equal("progress", p.inner_text(".changes-status"), "1,900 of 8,200 words, about 6 minutes left.")
    before = len(p.server.asked)
    p.wait_for_timeout(3200)
    asked = len(p.server.asked) - before
    check("about once a second", 2 <= asked <= 4, asked)
    p.server.jobs[doc]["changes"].append({"id": 2, "p": 0, "before": "was very very red, and nobody ", "after": ".",
                                          "old": "answerd", "new": "answered", "kind": "spelling", "why": "", "state": "open"})
    p.count(2)
    equal("only what is new is asked for", p.server.asked[-1][2] >= 1, True)
    p.panel("Pause")
    p.wait("document.querySelector('.changes-status').textContent.startsWith('Paused')")
    before = len(p.server.asked)
    p.wait_for_timeout(2200)
    equal("not while paused", len(p.server.asked), before)
    p.panel("Resume")
    p.wait("document.querySelector('.changes-status').textContent.includes('left')")
    p.js("""Object.defineProperty(document, 'hidden', {configurable: true, get: () => true});
            document.dispatchEvent(new Event('visibilitychange'))""")
    p.wait_for_timeout(300)
    before = len(p.server.asked)
    p.wait_for_timeout(2200)
    equal("not while hidden", len(p.server.asked), before)
    p.js("delete document.hidden; document.dispatchEvent(new Event('visibilitychange'))")
    p.server.jobs[doc]["state"] = "done"
    p.wait("document.querySelector('.changes-status').textContent.startsWith('Finished')")
    before = len(p.server.asked)
    p.wait_for_timeout(2200)
    equal("not when done", len(p.server.asked), before)
    p.close()


def test_rulesets(open_page):
    p = open_page()
    server = p.server
    p.new_doc("Words.")
    server.job("elsewhere", CHANGES)
    p.js("void app.run('rulesets')")
    p.wait_for_selector(".rulesets li")
    names = lambda: p.js("[...document.querySelectorAll('.rulesets li .about b')].map(b => b.textContent)")
    press = lambda label: p.locator(".rulesets").get_by_role("button", name=label, exact=True).click()
    check("where suggestions wait", "Waiting text\n3 to decide on" in p.inner_text(".rulesets"), p.inner_text(".rulesets"))
    press("Copy: Article")
    p.wait("document.activeElement.getAttribute('aria-label') === 'Rename: Article (copy)'")
    check("copied with one click", "Article (copy)" in names(), names())
    press("Rename: Article (copy)")
    p.wait_for_selector(".rulesets input")
    p.type("My blog")
    p.key("Enter")
    p.wait("document.activeElement.getAttribute('aria-label') === 'Rename: My blog'")
    equal("renamed", server.rules[-1]["name"], "My blog")
    press("Change: My blog")
    p.wait_for_selector("#rules-text")
    equal("at most 4,000 characters", p.get_attribute("#rules-text", "maxlength"), "4000")
    p.fill("#rules-text", "Leave slang alone.")
    p.select_option("#rules-level", "free")
    p.shot("rules")
    p.button("Save")
    p.wait("!document.querySelector('#rules-text')")
    equal("changed", (server.rules[-1]["text"], server.rules[-1]["level"]), ("Leave slang alone.", "free"))
    press("Delete: My blog")
    p.wait("!document.querySelector('.rulesets').textContent.includes('My blog')")
    id = server.rules[-1]["id"]
    p.locator("#toasts").get_by_role("button", name="Undo").click()
    p.wait("document.querySelector('.rulesets').textContent.includes('My blog')")
    equal("Undo puts the same one back", len(server.rules), 3)
    check("shipped rules cannot be deleted", p.locator(".rulesets").get_by_role("button", name="Delete: Article").count() == 0)
    press("Change: Article")
    p.fill("#rules-name", "Articles")
    p.button("Save")
    p.wait("document.querySelector('.rulesets').textContent.includes('Articles')")
    press("Put back: Articles")
    p.wait("!document.querySelector('.rulesets').textContent.includes('Articles')")
    equal("as shipped", server.rules[1]["name"], "Article")
    p.locator(".rulesets").get_by_role("button", name="New rules…").click()
    p.fill("#rules-name", "Poems")
    p.fill("#rules-text", "Keep every line.")
    p.button("Save")
    p.wait("document.querySelector('.rulesets').textContent.includes('Poems')")
    refuse = lambda r: r.fulfill(status=400, json={"error": "The disk is full."}) if r.request.method != "GET" else r.fallback()
    p.context.route("**/api/rulesets**", refuse)
    for open_it in (lambda: press("Change: Poems"), lambda: p.locator(".rulesets").get_by_role("button", name="New rules…").click()):
        open_it()
        p.fill("#rules-name", "Songs")
        p.fill("#rules-text", "Keep the rhyme.")
        p.button("Save")
        p.wait("document.querySelector('#toasts').textContent.includes('The disk is full.')")
        equal("not stored: what was written stays", p.input_value("#rules-text"), "Keep the rhyme.")
        p.context.unroute("**/api/rulesets**", refuse)
        p.button("Save")
        p.wait("!document.querySelector('#rules-text')")
        check("and can be stored again", server.rules[-1]["name"] == "Songs", server.rules)
        server.rules[-1]["name"] = "Poems"
        p.js("app.emit('settings')")
        p.wait("document.querySelector('.rulesets').textContent.includes('Poems')")
        p.js("() => document.querySelector('#toasts').replaceChildren()")
        p.context.route("**/api/rulesets**", refuse)
    p.shot("settings")
    p.close()


def test_screens(open_page):
    p = open_page()
    text = "The colour of the door was very very red, and nobody answerd."
    p.suggest(CHANGES, blocks=[text, "Another paragraph without any change."])
    p.count(3)
    p.key("F8")
    contrast = """() => [...document.querySelectorAll('.vi-page del, .vi-page ins')].every(e => {
        const s = getComputedStyle(e); return s.textDecorationLine === (e.tagName === 'DEL' ? 'line-through' : 'underline') })"""
    for theme in ("light", "dark", "sepia"):
        p.js("(t) => app.view.set('theme', t)", theme)
        check(f"{theme}: told apart without colour", p.js(contrast))
        p.shot(theme)
    p.js("app.view.set('theme', 'light')")
    p.emulate_media(forced_colors="active")
    p.shot("forced")
    p.emulate_media(forced_colors="none")
    p.js("app.view.set('size', '2')")
    p.wait_for_timeout(300)
    wide = "document.body.scrollWidth <= document.body.offsetWidth"
    check("200 %: nothing runs out of the window", p.js(wide))
    check("200 %: the button stays", p.is_visible("#formatbar [data-action=edit_with_ai]"))
    p.shot("200")
    p.js("app.view.set('size', '1')")
    p.set_viewport_size({"width": 360, "height": 740})
    p.wait_for_timeout(300)
    check("360 px: nothing runs out of the window", p.js(wide))
    check("360 px: the list is enough, no window over the page", not p.is_visible("#change-card"))
    check("360 px: the page stays usable", p.js("document.querySelector('#scroll').offsetHeight > 150"))
    p.shot("360")
    check("360 px: the button stays", p.is_visible("#formatbar [data-action=edit_with_ai]"))
    p.js("void app.run('stop_editing')")
    p.wait_for_selector("dialog[open]")
    p.button("Stop and remove")
    p.js("void app.run('edit_with_ai')")
    p.wait_for_selector("dialog.editing[open]")
    p.shot("360-dialog")
    p.key("Escape")
    p.set_viewport_size({"width": 1280, "height": 860})
    rtl = "הדלת היתה אדומה מאד מאד."
    p.suggest([change(rtl, "מאד מאד", "מאוד")], blocks=[rtl])
    p.count(1)
    p.shot("rtl")
    p.close()


# ------------------------------------------------------------------ the real server

def real_server(tmp):
    """The program with the shell script of tests/editing.rs in the place of the model."""
    helper = re.search(r'const HELPER: &str = r#"(.*?)"#;', (run.ROOT / "tests" / "editing.rs").read_text(), re.S)[1]
    spec = next(m for m in json.loads(subprocess.check_output([run.BINARY, "models"])) if m["id"] == "gemma-4-e4b")
    (tmp / "bin").mkdir()
    (tmp / "models").mkdir()
    shutil.copy(run.BINARY, tmp / "bin" / "vocalink")
    (tmp / "bin" / "vocalink-assistant").symlink_to("/bin/sh")
    model = tmp / "models" / spec["files"][0]["name"]
    model.write_text(helper)
    # A file of the right size counts as downloaded.
    os.truncate(model, spec["files"][0]["bytes"])
    binary, run.BINARY = run.BINARY, tmp / "bin" / "vocalink"
    os.environ["HELPER"] = str(tmp)
    try:
        return start_server(tmp)
    finally:
        run.BINARY = binary
        del os.environ["HELPER"]


def test_real(open_page):
    """Page and server together: nothing of the editing is faked."""
    if os.name == "nt":
        return
    tmp = Path(tempfile.mkdtemp(prefix="vocalink-real-"))
    server, port = real_server(tmp)
    try:
        key = (tmp / "data" / "session").read_text()
        p = run.Page(open_page.browser, f"{address(port)}/?k={key}")
        p.context.unroute("**/api/engines?*")
        p.reload()
        for mode in ("rich", "markdown", "text"):
            real(p, tmp, mode)
        p.close()
    finally:
        server.kill()
        server.wait()
        shutil.rmtree(tmp, ignore_errors=True)


def real(p, tmp, mode):
    lines = ["It was teh first.", "Nothing wrong here.", "It was teh second."]
    blocks = [{"style": "p", "runs": [{"text": t}]} for t in lines]
    if mode == "rich":
        blocks[0]["style"] = "h1"
        blocks[2] = {"style": "p", "list": {"kind": "bullet", "level": 0}, "runs": [{"text": "It was teh second¹."}]}
        lines[2] = "It was teh second¹."
    fixed = [t.replace("teh", "the") for t in lines]
    # What was decided is kept on purpose (settled.json); of the job itself nothing.
    left = lambda: len({f.parent for name in ("progress.json", "memory.md", "prompt.md") for f in (tmp / "data" / "editing").glob("*/" + name)})
    status = lambda word: p.wait(f"document.querySelector('.changes-status')?.textContent.includes({json.dumps(word)})", 30)
    pressed = lambda want: p.wait(f"document.querySelector('#formatbar [data-action=edit_with_ai]').getAttribute('aria-pressed') === '{want}'")
    changes = lambda n: p.wait(f"app.editing.open === {n} && document.querySelectorAll('#changes li').length === {n}", 30)

    def begin():
        p.click("#formatbar [data-action=edit_with_ai]")
        p.wait_for_selector("dialog.editing[open]")
        p.button("Suggest changes")
        p.wait("!document.querySelector('#changes').hidden && !document.querySelector('dialog[open]')")

    def gone(what):
        end = time.time() + 10
        while left() and time.time() < end:
            p.wait_for_timeout(50)
        equal(f"{mode}: {what}: no files left", left(), 0)

    p.js("([mode, blocks]) => app.docs.create({mode, title: 'Real', blocks})", [mode, blocks])
    p.saved()
    doc = p.doc()["id"]
    (tmp / "hold").touch()
    begin()
    status(" words")
    pressed("true")
    p.shot("editing-running")
    p.reload()
    p.js("(id) => app.docs.open(id)", doc)
    status(" words")
    pressed("true")
    p.locator("#changes").get_by_role("button", name="Pause").click()
    status("Paused")
    (tmp / "hold").unlink()
    p.locator("#changes").get_by_role("button", name="Resume").click()
    changes(2)
    status("Finished. 2 suggestions")
    pressed("false")
    equal(f"{mode}: nothing is changed yet", p.stored(), lines)
    p.locator("#changes li button", has_text="Accept").first.click()
    changes(1)
    p.saved()
    p.reload()
    p.js("(id) => app.docs.open(id)", doc)
    changes(1)
    p.locator("#changes li button", has_text="Reject").click()
    changes(0)
    gone("all decided")
    equal(f"{mode}: one taken, one not", p.stored(), [fixed[0], lines[1], lines[2]])
    p.js("app.editor.focus()")
    p.key("Control+z")
    changes(1)
    end = time.time() + 10
    while not left() and time.time() < end:
        p.wait_for_timeout(50)
    equal(f"{mode}: Undo brings the job back", left(), 1)
    p.locator("#changes").get_by_role("button", name=re.compile("^Accept all")).click()
    changes(0)
    gone("accept all")
    equal(f"{mode}: accepted", p.stored(), fixed)
    p.js("app.editor.focus()")
    p.key("Control+z")
    changes(1)
    # Stop, with one still open.
    p.js("void app.editing.stop()")
    p.wait_for_selector("dialog[open]")
    p.button("Stop and remove")
    gone("stopped")
    # A new job on the same document shows its own changes, and can be stopped while it runs.
    (tmp / "hold").touch()
    begin()
    pressed("true")
    p.js("void app.editing.stop()")
    p.wait("document.querySelector('#changes').hidden")
    (tmp / "hold").unlink()
    gone("stopped while running")
    begin()
    changes(1)
    p.locator("#changes li button", has_text="Accept").click()
    gone("done again")
    equal(f"{mode}: what the new job found", p.stored(), fixed)
    # Nothing to find.
    begin()
    status("Nothing to change was found.")
    p.shot("editing-nothing")
    p.locator("#changes").get_by_role("button", name="Close").click()
    p.wait("document.querySelector('#changes').hidden")
    # The model fails, and can be asked again.
    p.js("app.docs.create({title: 'Broken', blocks: [{style: 'p', runs: [{text: 'It was teh end.'}]}]})")
    p.saved()
    (tmp / "dead").touch()
    begin()
    status("The assistant did not work")
    p.shot("editing-model-fails")
    (tmp / "dead").unlink()
    p.locator("#changes").get_by_role("button", name="Try again").click()
    changes(1)
    p.js("void app.editing.stop()")
    p.wait_for_selector("dialog[open]")
    p.button("Stop and remove")
    gone("the failed one")


LONG = """() => {
  const words = 'the door was open and nobody answered when they called into the dark garden'.split(' ');
  return Array.from({length: 2500}, (_, i) => ({style: 'p', runs: [{text:
    Array.from({length: 40}, (_, w) => words[(i + w * 7) % words.length]).join(' ') + ' mark' + i + ' end.'}]}));
}"""


def test_speed(open_page):
    p = open_page()
    blocks = p.js(LONG)
    changes = []
    for i in range(1500):
        at = i * 2500 // 1500
        text = blocks[at]["runs"][0]["text"]
        changes.append(change(text, f"mark{at} ", f"sign{at} ", p=at))
    doc = p.suggest(changes, blocks=blocks)
    p.wait("app.editing.open === 1500", 60)
    words = p.js("app.editor.stats().words")
    p.js("() => { app.editor.select({from: app.editor.find('mark1000 ')[0].from - 20}); app.editor.focus() }")
    p.js("document.getSelection().anchorNode.parentElement.scrollIntoView({block: 'center'})")
    p.wait_for_timeout(2000)
    p.js("""() => { window.times = []; let start = 0;
        addEventListener('keydown', () => (start = performance.now()), true);
        addEventListener('input', () => setTimeout(() => { document.body.offsetHeight; times.push(performance.now() - start) }), true); }""")

    def typed():
        p.js("window.times = []")
        for c in "a quick brown fox jumps over the lazy dog":
            p.keyboard.press("Space" if c == " " else c)
            p.wait_for_timeout(100)
        values = sorted(p.js("times"))
        return round(values[len(values) // 2], 1), round(values[int(len(values) * .95)], 1)

    numbers = {"words": words, "changes": 1500, "typing, changes open": typed()}
    share = """() => { const times = Array.from({length: 30}, () => { const s = performance.now();
        app.editor.edit(tr => tr.insertText('x')); return performance.now() - s }).sort((a, b) => a - b); return Math.round(times[15] * 10) / 10 }"""
    numbers["editor's share of a key"] = p.js(share)
    numbers["accept all"] = round(p.js("""async () => { const s = performance.now(); app.editing.acceptAll();
        await new Promise(requestAnimationFrame); document.body.offsetHeight; return performance.now() - s }"""))
    check("all accepted", p.js("app.editor.find('mark1 ').length === 0 && app.editor.find('sign1000 ').length === 1"))
    numbers["typing, none open"] = typed()
    p.js("app.editor.focus()")
    print("NUMBERS (ms; typing is median, 95th percentile):", numbers, flush=True)
    check("accept all is under a second", numbers["accept all"] < 1000, numbers)
    # The goal is 16 ms a key: the editor's own part, and what open changes add.
    check("the editor's part of a key is under 16 ms", numbers["editor's share of a key"] < 16, numbers)
    check("open changes add under 16 ms a key", numbers["typing, changes open"][0] < numbers["typing, none open"][0] + 16, numbers)
    p.close()


def main():
    if not run.BINARY.exists():
        raise SystemExit(f"FAIL build first: {run.BINARY} is missing")
    names = [a for a in sys.argv[1:] if "/" not in a]
    assert all("test_" + n in globals() for n in names), f"no such test among {names}"
    tests = [f for n, f in globals().items() if n.startswith("test_") and (n[5:] in names if names else n != "test_speed")]
    for part in [a for a in sys.argv[1:] if "/" in a]:
        i, n = map(int, part.split("/"))
        tests = tests[i - 1::n]
    tmp = Path(tempfile.mkdtemp(prefix="vocalink-editing-"))
    server, port = start_server(tmp)
    run.server_dir, run.server_port = tmp, port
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

                open_page.browser = browser
                try:
                    reset_prefs(port, key)
                    test(open_page)
                except Exception as e:
                    check(test.__name__ + " finished", False, f"{type(e).__name__}: {e}")
                    traceback.print_exc()
                    for page in opened:
                        try:
                            page.shot("failed")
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
