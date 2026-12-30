"""The bare page of tests/ui/voice.py: the real editor, a small fake of the rest
of the app, and what the models would answer."""

import json, time
from urllib.parse import parse_qs, urlparse

from editor import block
from run import check, grant
from sound import wav

# The smallest app of the contract: what voice/* and actions.js use.
PAGE = """<!doctype html><meta charset="utf-8"><title>Voice test</title>
<link rel="icon" href="data:,">
<link rel="stylesheet" href="/css/page.css">
<main style="height:100vh;overflow:auto"><div id="mount"></div></main>
<script type="module">
  import { Editor } from "/js/editor/editor.js";
  import * as actions from "/js/actions.js";
  import * as intent from "/js/voice/intent.js";
  import { createDictation } from "/js/voice/dictation.js";
  import { createReading } from "/js/voice/reading.js";
  import { createAssistant } from "/js/voice/assistant.js";

  const log = window.log = { messages: [], asked: [], answers: [], events: [], shown: [], docs: [], network: [], done: [] };
  const prefs = new Map(), listeners = {};
  const editor = new Editor(document.querySelector("#mount"));
  const app = window.app = {
    editor,
    prefs: { get: (k) => prefs.get(k), set: (k, v) => prefs.set(k, v) },
    settings: { cloud: { speech: { url: "https://speech.example/v1" }, assistant: { url: "https://words.example/v1" } } },
    engines: {
      speech: [{ id: "speech", downloaded: true }], assistant: [{ id: "helper", downloaded: true }],
      recommended: { speech: "speech", assistant: "helper" }, apple: { available: false }, helper: { available: true },
    },
    languages: [{ code: "en", name: "English" }, { code: "tr", name: "Turkish" }],
    get lang() { return app.docs.current?.settings.lang || "en"; },
    on(event, fn) {
      (listeners[event] ||= []).push(fn);
      return () => listeners[event].splice(listeners[event].indexOf(fn), 1);
    },
    emit(event, detail) { log.events.push([event, detail]); for (const fn of listeners[event] || []) fn(detail); },
    async api(path, { method = "GET", json, body } = {}) {
      const headers = { "x-vocalink": sessionStorage.getItem("vocalink.secret"), ...(json === undefined ? {} : { "content-type": "application/json" }) };
      const res = await fetch(path, { method, headers, body: json === undefined ? body : JSON.stringify(json) });
      const data = res.headers.get("content-type")?.includes("json") ? await res.json() : await res.arrayBuffer();
      if (!res.ok) throw Object.assign(new Error(data.error || "request failed"), { status: res.status, code: data.code });
      return data;
    },
    message(text, { kind = "info", actions = [] } = {}) {
      const entry = { text, kind, actions, closed: false };
      log.messages.push(entry);
      return { close: () => (entry.closed = true), say: (now) => (entry.text = now) };
    },
    async ask(question) {
      log.asked.push(question.title);
      return log.answers.length ? log.answers.shift() : true;
    },
    async withNetwork(host, why, fn) {
      log.network.push([host, why]);
      return fn(true);
    },
    async changeSettings(part) {
      app.settings = await app.api("/api/settings", { method: "PATCH", json: part });
      app.emit("settings");
    },
    show: (panel) => log.shown.push(panel),
    async run(id, args = {}) {
      try {
        const { said } = await actions.perform(app, id, args);
        if (said) app.message(said);
      } catch (e) {
        app.message(e.message, { kind: "error" });
      }
    },
  };
  const tabs = [];
  const current = () => tabs.find((d) => d.id === editor.current) || null;
  const show = (id) => { editor.show(id); app.emit("document"); };
  app.docs = {
    tabs,
    get current() { return current(); },
    async create({ title = "Untitled", mode = "rich", blocks = [], settings } = {}) {
      const doc = await app.api("/api/docs", { method: "POST", json: { title, mode, blocks, settings } });
      tabs.push(doc);
      editor.open(doc);
      show(doc.id);
      return doc;
    },
    async open(id) {
      if (!tabs.some((d) => d.id === id)) {
        const doc = await app.api("/api/docs/" + id);
        tabs.push(doc);
        editor.open(doc);
      }
      show(id);
    },
    show,
    async close(id) {
      tabs.splice(tabs.findIndex((d) => d.id === id), 1);
      editor.close(id);
      if (tabs.length) show(tabs.at(-1).id);
      else app.emit("document");
      return true;
    },
    async remove(id) {
      await app.api("/api/docs/" + id, { method: "DELETE" });
      await app.docs.close(id);
    },
    openFile: async () => log.docs.push("openFile"),
    save: async (id) => log.docs.push("save"),
    saveAs: async (id, format) => log.docs.push(["saveAs", format]),
    export: async (id, format) => log.docs.push(["export", format]),
    quit: async () => log.docs.push("quit"),
    move(id, to) {
      const at = tabs.findIndex((d) => d.id === id);
      tabs.splice(to, 0, ...tabs.splice(at, 1));
    },
    flush: async () => {},
    dealtWith: async (id, recordings) => void log.done.push(...recordings),
    setTitle: async (id, title) => (tabs.find((d) => d.id === id).title = title),
    async change(settings) {
      Object.assign(current().settings, settings);
      editor.setSettings(settings);
    },
  };
  app.dictation = createDictation(app);
  app.reading = createReading(app);
  app.assistant = createAssistant(app);
  Object.assign(window, { editor, actions, intent });
</script>"""


class Fake:
    """What the models would answer."""

    def __init__(self):
        self.replies, self.queries, self.asked, self.written, self.spoken, self.prepared = [], [], [], [], [], []
        self.calls = []  # for the next /api/assistant: a list of calls, a whole answer, or an error status
        self.new_text = []
        self.hold, self.held = set(), []
        self.cancelled = []
        self.joins, self.paused = [], []  # which way each pause goes on, and what was asked
        self.stored = []  # the document of each passage

    def attach(self, context):
        context.route("**/api/docs/*/recordings", self.store)
        context.route("**/api/transcribe?*", self.transcribe)
        context.route("**/api/assistant", self.decide)
        context.route("**/api/assistant/write", self.write)
        context.route("**/api/assistant/prepare", lambda r: (self.prepared.append(r.request.post_data_json), r.fulfill(json={})))
        context.route("**/api/assistant/join", self.join)
        context.route("**/api/speak", self.speak)
        context.route("**/api/assistant/jobs/*", self.cancel)

    def store(self, route):
        self.audio = route.request.post_data_buffer
        self.stored.append(route.request.url.split("/")[-2])
        route.fulfill(json={"n": len(self.stored), "stored": True})

    def transcribe(self, route):
        self.queries.append({k: v[0] for k, v in parse_qs(urlparse(route.request.url).query, keep_blank_values=True).items()})
        if "transcribe" in self.hold:
            return self.held.append(route)
        self.answer(route, self.replies.pop(0) if self.replies else "")

    def answer(self, route, reply):
        if isinstance(reply, int):
            return route.fulfill(status=reply, json={"error": "it broke", "code": None})
        if isinstance(reply, str):
            reply = {"text": reply}
        route.fulfill(json={"raw": reply.get("text", ""), "text": "", "action": None, "warning": None, **reply})

    def decide(self, route):
        self.asked.append(route.request.post_data_json)
        if "assistant" in self.hold:
            return self.held.append(route)
        reply = self.calls.pop(0) if self.calls else []
        if isinstance(reply, int):
            return route.fulfill(status=reply, json={"error": "it broke", "code": None})
        route.fulfill(json=reply if isinstance(reply, dict) else {"calls": reply, "warning": None})

    def write(self, route):
        self.written.append(route.request.post_data_json)
        if "write" in self.hold:
            return self.held.append(route)
        reply = self.new_text.pop(0)
        if isinstance(reply, dict):  # a refusal
            return route.fulfill(status=400, json=reply)
        route.fulfill(json={"text": reply})

    def join(self, route):
        asked = route.request.post_data_json
        self.paused.append(asked)
        if "join" in self.hold:
            return self.held.append(route)
        best = self.joins.pop(0) if self.joins else 0
        route.fulfill(json={"scores": [0 if o == best or i == best else -9 for i, o in enumerate(asked["options"])]})

    def cancel(self, route):
        self.cancelled.append((route.request.method, route.request.url.rsplit("/", 1)[1]))
        route.fulfill(json={})

    def speak(self, route):
        self.spoken.append(route.request.post_data_json)
        route.fulfill(body=wav([0.0] * 32000), content_type="audio/wav")


class Page:
    def __init__(self, browser, url):
        self.fake = Fake()
        self.context = browser.new_context(viewport={"width": 1100, "height": 900})
        grant(self.context, "microphone")
        self.context.route("**/voice-test.html", lambda r: r.fulfill(body=PAGE, content_type="text/html"))
        self.fake.attach(self.context)
        self.errors = []
        self.pg = self.context.new_page()
        self.pg.on("pageerror", lambda e: self.errors.append(str(e)))
        # Refusals of the faked server are tested on purpose.
        self.pg.on("console", lambda m: m.type == "error" and "Failed to load resource" not in m.text and self.errors.append(m.text))
        self.pg.goto(url)
        self.pg.goto(url.split("/?")[0] + "/voice-test.html")
        self.pg.wait_for_function("window.app && app.assistant")

    def __getattr__(self, name):
        return getattr(self.pg, name)

    def js(self, expr, arg=None):
        return self.pg.evaluate(expr, arg)

    def wait(self, what, timeout=15):
        end = time.time() + timeout
        while not (what() if callable(what) else self.js(what)):
            if time.time() > end:
                raise TimeoutError(str(what))
            self.pg.wait_for_timeout(30)

    def open(self, *content, mode="rich", lang="en", title="Story"):
        """A new document with these paragraphs, the cursor at its end."""
        blocks = [c if isinstance(c, dict) else block(*([c] if c else [])) for c in content or [""]]
        settings = {"font": "Times New Roman", "size": 12, "page": "a4", "landscape": False, "lang": lang, "names": ""}
        self.js("(d) => app.docs.create(d)", {"title": title, "mode": mode, "blocks": blocks, "settings": settings})
        self.js("editor.focus(); Object.assign(log, {messages: [], asked: [], answers: [], events: [], shown: [], docs: []})")
        return self.js("editor.current")

    def texts(self):
        return self.js("editor.blocks().map(b => b.runs.map(r => r.text).join(''))")

    def blocks(self):
        return self.js("editor.blocks()")

    def hear(self, said, calls=None, lang=None, **passage):
        """One passage as it comes from the transcriber, and what the model answers."""
        if calls is not None:
            self.fake.calls.append(calls)
        self.js("async (p) => app.assistant.handle({docId: editor.current, lang: app.lang, ...p})",
                {"text": said, "raw": said, "action": None, "warning": None, **({"lang": lang} if lang else {}), **passage})
        if calls is not None:
            check(f"the model was asked about {said!r}", not self.fake.calls, self.fake.calls)
            self.fake.calls.clear()

    def messages(self):
        return self.js("log.messages.map(m => m.text)")

    def press(self, label):
        """A button of the newest card that is still there."""
        self.js("""async (label) => { const card = log.messages.findLast(m => !m.closed && m.actions.some(a => a.label === label));
            await card.actions.find(a => a.label === label).run(); }""", label)

    def buttons(self):
        return self.js("(log.messages.findLast(m => !m.closed && m.kind === 'done')?.actions || []).map(a => a.label)")

    def close(self):
        check("no script errors", not self.errors, self.errors)
        self.context.close()
