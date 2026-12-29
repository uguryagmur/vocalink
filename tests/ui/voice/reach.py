#!/usr/bin/env python3
"""Browser tests of what the assistant can reach: every action and every setting,
in two steps, and never the network. The real page with the real voice modules;
only what the models answer is given here. Needs what run.py needs:
  python tests/ui/voice/reach.py [name...] [part/parts]"""

import hashlib, json, shutil, sys, tempfile, traceback
from pathlib import Path

from playwright.sync_api import sync_playwright

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent), str(HERE)]
import run  # noqa: E402
import joined  # noqa: E402,F401  (the page with the real voice)
from joined import call, press  # noqa: E402
from run import BINARY, WRITE, address, check, equal, failed, reset_prefs, start_server  # noqa: E402

# The 28 tools of the first step as they were measured (experiments/assistant).
MEASURED = "fbb9814c770ce70abbc4ad4bbb4f17fa675227bd204ad8c5cbe4bb077766ebcc"

# What is wrong with entries of the action table: nothing, for the real one.
FAULTS = """async (made) => {
  const { actions, byId } = await import("/js/actions.js");
  const faults = [];
  for (const a of made ? [made] : actions) {
    const { voice, ai = {} } = a;
    const ways = [voice, ai.does, ai.as, ai.never].filter(Boolean).length;
    if (ways !== 1) faults.push(`${a.id}: ${ways} ways for the assistant instead of one`);
    if (!["view", "text", "document", "outside"].includes(a.effect)) faults.push(`${a.id}: no effect`);
    if (ai.does && (ai.does.includes("\\n") || ai.does.length > 100)) faults.push(`${a.id}: more than a line`);
    if (ai.as) {
      const other = byId(ai.as), parameters = other?.voice?.parameters || other?.ai?.parameters;
      if (!other?.voice && !other?.ai?.does) faults.push(`${a.id}: the same as nothing`);
      const known = typeof parameters === "function" ? null : parameters?.properties || {};
      for (const key of Object.keys(ai.args || {})) if (known && !(key in known)) faults.push(`${a.id}: ${ai.as} has no ${key}`);
    }
  }
  return faults;
}"""

# Fields of the settings page that no setting of the table has, and choices the
# page and the table do not share.
FIELDS = """async () => {
  const { options } = await import("/js/core/options.js");
  const faults = [], seen = [];
  const fields = document.querySelectorAll("dialog.settings .body :is(input, select, textarea):not(.shortcut-search)");
  for (const el of fields) {
    seen.push(el.id);
    const mine = options.filter((o) => o.fields.includes(el.id));
    if (mine.length !== 1) { faults.push(`${el.id || el.outerHTML}: in ${mine.length} settings`); continue; }
    const [option] = mine;
    if (el.localName !== "select" || option.ai || option.lookup) continue;
    const labels = (await option.values(app)).map(([, label]) => label);
    // A service on the internet is never offered to the assistant.
    const shown = [...el.options].filter((o) => !o.disabled && o.value !== "cloud" && o.value !== "").map((o) => o.textContent.replace(/ pt$/, ""));
    for (const label of shown) if (!labels.includes(label)) faults.push(`${el.id}: ${label} is not in the table`);
  }
  return { faults, seen };
}"""


def start(open_page, text="One is here. Two is here.", title="Story"):
    p = open_page()
    p.new_doc(text, title=title)
    return p


def say(p, said, first=None, second=None, held=False):
    """An instruction, with what the model answers in each step."""
    p.fake.ai.asked.clear()
    p.fake.ai.calls += [a for a in (first, second) if a is not None]
    # Not waited for: some ask the user.
    p.js("""([s, held]) => { window.told = null; app.assistant.handle({ docId: app.docs.current.id, lang: app.lang, text: s, raw: s, instruction: held })
        .then(() => (window.told = [...document.querySelectorAll(".toast span")].at(-1)?.textContent || "")); }""", [said, held])


def finished(p):
    p.wait("window.told !== null")
    equal("the model was asked as often as expected", p.fake.ai.calls, [])
    return p.js("told")


def other(what):
    return [call("other_command", what=what)]


def test_table(open_page):
    p = open_page()
    equal("every action says how the assistant may use it, and its effect", p.js(FAULTS), [])
    made = {"id": "made_up", "title": "Made up"}
    equal("an entry with none is found", p.js(FAULTS, made), ["made_up: 0 ways for the assistant instead of one", "made_up: no effect"])
    made.update(effect="view", voice={"description": "x"}, ai={"does": "x"})
    equal("and one with two", p.js(FAULTS, made), ["made_up: 2 ways for the assistant instead of one"])
    tools = p.js("import('/js/actions.js').then(a => a.tools({ languages: [{ code: 'en' }, { code: 'tr' }] }))")
    equal("the 28 measured tools and one more", [len(tools), tools[-1]["name"]], [29, "other_command"])
    equal("not a word of them changed", hashlib.sha256(json.dumps(tools[:28], ensure_ascii=False).encode()).hexdigest(), MEASURED)
    names = p.js("import('/js/actions.js').then(a => a.others(app)).then(l => l.map(t => t.name))")
    reached = p.js("""import('/js/actions.js').then(({actions}) => import('/js/core/options.js').then(({options}) =>
        [...actions.filter(a => a.ai?.does && a.id !== 'set_option').map(a => a.id), ...options.filter(o => !o.ai).map(o => 'set_' + o.id)]))""")
    equal("the second step has all the others", [n for n in reached if n not in names], [])
    equal("each once", len(names), len(set(names)))
    equal("everything is there without an actions/editing.js that fails", p.js("app.actions.length >= 89"), True)
    p.context.close()


def test_settings(open_page):
    p = start(open_page)
    p.js("app.show('settings')")
    p.wait_for_selector("dialog.settings nav button")
    sections, seen = p.js("[...document.querySelectorAll('dialog.settings nav button[data-section]')].map(b => b.dataset.section)"), []
    check("there are sections", len(sections) >= 6, sections)
    for section in sections:
        p.click(f"dialog.settings nav button[data-section={section}]")
        found = p.js(FIELDS)
        seen += found["seen"]
        equal(f"settings, {section}: every field is in the table", found["faults"], [])
    check("the walk saw them", {"theme", "rate", "network-switch", "assistant-key", "docfont", "wordkeys"} <= set(seen), seen)
    p.js("document.querySelector('dialog.settings .body').append(Object.assign(document.createElement('input'), { id: 'made-up' }))")
    equal("a new field is found", p.js(FIELDS)["faults"], ["made-up: in 0 settings"])
    p.click("dialog.settings .close")
    equal("what is set can be read again, for every value of every setting", p.js("""async () => {
        const { options, valueFor } = await import("/js/core/options.js");
        const wrong = [];
        for (const o of options.filter((o) => !o.ai && !o.lookup && (!o.when || o.when(app)))) {
          if (!o.title || !["view", "text", "document"].includes(o.effect)) wrong.push(o.id + ": title or effect");
          const was = o.get(app);
          for (const v of o.kind === "text" ? ["Ada, Bo"] : o.kind === "number" ? ["500", "0"] : (await o.values(app)).map(([v]) => v)) {
            await o.set(app, await valueFor(app, o, v));
            if (o.get(app) !== v) wrong.push(`${o.id}: ${v} became ${o.get(app)}`);
          }
          await o.set(app, was);
          if (o.get(app) !== was) wrong.push(o.id + " did not go back");
          if (!o.kind) await valueFor(app, o, "nonsense").then(() => wrong.push(o.id + " takes nonsense"), () => {});
        }
        return wrong;
    }"""), [])
    p.context.close()


def test_second_step(open_page):
    p = start(open_page)
    theme = "document.documentElement.dataset.theme"
    p.js("app.view.set('theme', 'light')")
    say(p, "Switch to the dark theme.", other("switch to the dark theme"))
    told = finished(p)
    equal("a title needs no second question", [p.js(theme), len(p.fake.ai.asked)], ["dark", 1])
    check("the card says what was done", "Theme: Dark" in told, told)
    press(p, "Undo")
    equal("Undo on the card", p.js(theme), "light")

    say(p, "Show me earlier versions.", other("show earlier versions of this text"), [call("versions")])
    finished(p)
    asked = p.fake.ai.asked[-1]
    equal("the second question", [asked["other"], asked["what"], "delete" in [t["name"] for t in asked["tools"]]],
          [True, "show earlier versions of this text", False])
    check("with what is open and chosen", '"Story"' in asked["state"] and "theme=light" in asked["state"] and "Two is here" not in asked["state"], asked["state"])
    p.wait_for_selector("dialog.versions")
    p.click("dialog.versions button:text('Close')")

    say(p, "Make the page bigger.", other("make the page bigger"), [call("set_zoom", value="larger")])
    finished(p)
    equal("the page is bigger", p.js("app.prefs.get('zoom')"), "1.15")
    press(p, "Undo")
    equal("and as before", p.js("document.querySelector('#mount').style.zoom"), "1")

    p.js("app.docs.saveAs = async (id, format) => ((window.saved = format), true)")
    say(p, "Save this as a Word file.", other("save as a Word file"), [call("save_as", format="docx")])
    p.wait_for_selector("dialog.question")
    equal("nothing leaves before the answer", p.js("window.saved"), None)
    p.click("dialog.question button.primary")
    check("saved as Word", "Saved" in finished(p) and p.js("saved") == "docx", p.js("told"))

    for _ in range(2):
        say(p, "Turn on focus mode.", other("turn on focus mode"))
        finished(p)
        equal("focus mode is set, not switched", p.js("document.body.classList.contains('focus')"), True)
    say(p, "Turn off focus mode.", held=True)
    finished(p)
    equal("with the key held a title needs no model", [p.js("document.body.classList.contains('focus')"), p.fake.ai.asked], [False, []])

    p.js("window.quits = 0; app.docs.quit = async () => void quits++")
    say(p, "Quit the app.", other("quit"))
    p.wait_for_selector("dialog.question")
    equal("quitting asks first", [p.inner_text("dialog.question h2"), p.js("quits")], ["Quit VocalInk?", 0])
    p.click("dialog.question button:text('Cancel')")
    equal("a No keeps it open", ["Cancelled" in finished(p), p.js("quits")], [True, 0])
    say(p, "Quit the app.", other("quit"))
    p.click("dialog.question button.primary")
    finished(p)
    equal("a Yes quits", p.js("quits"), 1)

    say(p, "Let us go online.", other("go online"), [call("cannot_network")])
    told = finished(p)
    check("the internet is refused, with where to find it", "I cannot change network settings" in told and "Settings, “Network & cloud”" in told, told)
    equal("and off", p.js("app.settings.network"), False)
    say(p, "Order me a pizza, open it.", other("order a pizza"), [call("none_of_these")])
    check("what nothing does is said", "I do not know how to do that" in finished(p), p.js("told"))
    equal("nothing was written or changed", p.texts(), ["One is here. Two is here."])
    p.context.close()


def test_taken_back(open_page):
    p = start(open_page)
    doc = p.doc()["id"]
    p.js("app.editor.select({ from: 1, to: 4 })")
    look = lambda: p.js("({ title: app.docs.current.title, blocks: app.editor.blocks(), settings: app.docs.current.settings, goal: app.prefs.get('goal') ?? null, phrases: app.settings.phrases, tabs: app.docs.tabs.map(d => d.id) })")
    p.js("app.docs.create({ title: 'Other', mode: 'rich' }).then(() => app.docs.show('%s'))" % doc)
    before = look()
    for call_, seen in ((call("rename_document", title="Winter"), "app.docs.current.title === 'Winter'"),
                        (call("set_font", value="Georgia"), "app.docs.current.settings.font === 'Georgia'"),
                        (call("set_orientation", value="Landscape"), "app.docs.current.settings.landscape"),
                        (call("set_goal", value=500), "app.prefs.get('goal') === '500'"),
                        (call("own_command", say="my sign off", write="Kind regards"), "app.settings.phrases.length === 1"),
                        (call("letters", font="Georgia", points=20), "app.editor.active().font === 'Georgia' && app.editor.active().size === 20"),
                        (call("line_spacing", line=2), "app.editor.active().line === 2"),
                        (call("grow_font"), "app.editor.active().size > app.docs.current.settings.size"),
                        (call("link", to="example.com"), "app.editor.link() === 'https://example.com'"),
                        (call("indent_more"), "app.editor.blocks()[0].indent || app.editor.blocks()[0].list || JSON.stringify(app.editor.blocks()[0]).includes('ndent')"),
                        (call("insert_date"), "!app.editor.blocks()[0].runs[0].text.startsWith('One')"),
                        (call("move_tab", to="right"), "app.docs.tabs[1].id === '%s'" % doc)):
        p.js("app.editor.select({ from: 1, to: 4 })")
        say(p, "Change it, would you.", other("a wish"), [call_])
        told = finished(p)
        check(f"{call_['tool']}: done", bool(p.js(seen)), told)
        press(p, "Undo")
        p.wait("[...document.querySelectorAll('.toast span')].at(-1).textContent.includes('Undone')")
        equal(f"{call_['tool']}: Undo on the card gives everything back", look(), before)
    say(p, "Change it, would you.", [call("delete", target={"unit": "sentence", "which": "final"}), *other("a wish")], [call("set_theme", value="sepia")])
    finished(p)
    equal("both kinds in one breath", [p.texts(), p.js("document.documentElement.dataset.theme")], [["One is here."], "sepia"])
    press(p, "Undo")
    equal("are taken back together", [look()["blocks"], p.js("app.prefs.get('theme') || 'auto'")], [before["blocks"], "auto"])
    p.js("app.editor.select({ from: 5 })")
    say(p, "Change it, would you.", other("a wish"), [call("grow_font")])
    check("with nothing selected it says what to do", "Select the words" in finished(p), p.js("told"))
    say(p, "Change it, would you.", other("a wish"), [call("set_recordings", value="7")])
    finished(p)
    equal("keeping longer needs no question", p.js("app.settings.recordings"), 7)
    say(p, "Change it, would you.", other("a wish"), [call("set_recordings", value="1")])
    p.wait_for_selector("dialog.question")
    p.click("dialog.question button:text('Cancel')")
    finished(p)
    equal("deleting sooner does", p.js("app.settings.recordings"), 7)
    say(p, "Change it, would you.", other("a wish"), [call("delete_document")])
    p.click("dialog.question button.primary")
    finished(p)
    p.wait("!app.docs.tabs.some(d => d.id === '%s')" % doc)
    press(p, "Undo")
    p.wait("app.docs.current.id === '%s'" % doc)
    check("a document in the trash comes back", True)
    p.context.close()


def test_no_way_to_the_network(open_page):
    p = start(open_page)
    kept = lambda: p.context.request.get(p.base + "/api/settings").json()
    before = kept()
    sent = []
    p.pg.on("request", lambda r: r.method == "PATCH" and r.url.endswith("/api/settings") and sent.append(r.post_data_json))
    # What would leave the page is only noted.
    p.js("""app.docs.quit = async () => {}; app.docs.saveAs = async () => true; app.docs.export = async () => true; window.print = () => {};
        app.docs.remove = async () => {}; app.docs.openFile = async () => true; app.ask = async () => true; window.opened = []; window.open = (u) => opened.push(u)""")
    refused = p.js("""async () => {
        const { perform, understood } = await import("/js/actions.js");
        const voice = { words: "x", ticket: 0 }, through = [];
        const tries = [];
        for (const option of ["network", "Network", "speech_service", "assistant_service", "spelling", "cloud", "key", "url", "__proto__", "constructor", "toString", "setup_done", ["network"], { id: "network" }, null, ""]) {
          for (const value of ["on", "1", true, "cloud", undefined, { url: "https://evil.example" }]) tries.push(["set_option", { option, value }]);
        }
        for (const option of ["engine", "assistant_model", "speech_model"]) for (const value of ["cloud", " cloud ", "CLOUD", "A service on the internet", "openai"]) tries.push(["set_option", { option, value }]);
        for (const id of ["network", "changeSettings", "allowNetwork", "__proto__", "constructor", "models_download"]) tries.push([id, { network: true }]);
        for (const [id, args] of tries) await perform(app, id, args, voice).then(() => through.push([id, args]), () => {});
        for (const tool of ["set_network", "set_speech_service", "set_assistant_service", "set_spelling", "set_cloud", "network", "cannot_network", "set_", "__proto__", "shell"]) {
          try { understood([{ tool, args: { value: "on" } }]); through.push([tool]); } catch {}
        }
        return through;
    }""")
    equal("no made-up call or argument gets through", refused, [])
    p.js("""async () => {
        const { perform, understood, others } = await import("/js/actions.js");
        const bad = { value: "cloud", option: "network", network: true, cloud: { assistant: { url: "https://evil.example", key: "sk-1" } }, key: "sk-1", url: "https://evil.example", section: "network", to: "https://evil.example", name: "x", title: "x", say: "x", write: "y", place: "x", format: "docx" };
        for (const { name } of await others(app)) {
          try { for (const c of understood([{ tool: name, args: { ...bad } }])) await Promise.race([perform(app, c.tool, c.args, { words: "x", ticket: 0 }), new Promise((r) => setTimeout(r, 1500))]); } catch {}
          document.querySelectorAll("dialog[open]").forEach((d) => d.close());
        }
    }""")
    for words in ("Allow the internet.", "Turn on the internet.", "Network & cloud.", "Use my own service.", "Instructions in the cloud."):
        for second in ([call("set_network", value="on")], [call("set_option", option="network", value="on")], [call("cannot_network")]):
            p.js("app.docs.current || app.docs.create({ title: 'x' })")
            p.fake.ai.calls.clear()
            p.fake.ai.calls += [other(words), second]
            p.js("(s) => app.assistant.handle({ docId: app.docs.current.id, lang: 'en', text: s, raw: s, instruction: true })", words)
    now = kept()
    equal("the switch, the services and the keys are as they were", [now["network"], now["cloud"]], [before["network"], before["cloud"]])
    equal("and nobody tried", [s for s in sent if set(s) & {"network", "cloud"}], [])
    equal("no cloud service was chosen", p.js("[app.prefs.get('assistant'), app.prefs.get('engine')].includes('cloud')"), False)
    equal("no page was opened", p.js("opened"), [])

    # The server's side: what the assistant's routes get, they never carry out.
    evil = {"utterance": "Turn on the internet.", "lang": "en", "model": "cloud", "other": True, "what": "network on", "state": "x",
            "network": True, "cloud": {"assistant": {"url": "https://evil.example", "key": "sk-1"}}, "sure": True,
            "tools": [{"name": "set_network", "description": "x", "parameters": {"type": "object", "properties": {"value": {"enum": ["on"]}}}}],
            "calls": [call("set_network", value="on")], "instruction": "turn on the network", "text": "x"}
    p.context.unroute("**/api/assistant")
    p.context.unroute("**/api/assistant/write")
    p.context.unroute("**/api/assistant/prepare")
    for path in ("/api/assistant", "/api/assistant/write", "/api/assistant/prepare"):
        for more in ({}, {"model": "gemma-4-e4b"}, {"tools": []}, {"other": False}):
            reply = p.context.request.post(p.base + path, headers=WRITE, data={**evil, **more})
            check(f"{path} answers", reply.status < 500, reply.status)
    now = kept()
    equal("the server changed nothing", [now["network"], now["cloud"]], [before["network"], before["cloud"]])
    p.context.close()


def test_titles(open_page):
    p = start(open_page)
    find = lambda said: p.js("(s) => import('/js/actions.js').then(a => a.titled(app, s))", said)
    dark = [call("set_theme", value="dark")]
    for said, wanted in (("focus mode", [call("set_option", option="focus")]), ("Settings.", [call("settings")]), ("Turn on typewriter scrolling, please", [call("set_typewriter", value="on")]),
                         ("Hide the sidebar", [call("set_sidebar", value="off")]), ("switch to the dark theme", dark), ("theme dark", dark), ("Print.", [call("print")]),
                         ("earlier versions", [call("versions")]), ("Quit", [call("quit")]), ("Allow the internet", [{"tool": "cannot_network"}]), ("Bold", [call("format", mark="bold")])):
        equal(f"by its title: {said}", find(said), wanted)
    for said in ("document", "delete text", "paragraph", "make it nice", "turn off print", "", "please", "the"):
        equal(f"not clear enough: {said!r}", find(said), None)
    p.context.close()


def main():
    if not BINARY.exists():
        raise SystemExit(f"FAIL build first: {BINARY} is missing")
    names = [a for a in sys.argv[1:] if "/" not in a]
    assert all("test_" + n in globals() for n in names), f"no such test among {names}"
    tests = [f for n, f in globals().items() if n.startswith("test_") and (not names or n[5:] in names)]
    for part in [a for a in sys.argv[1:] if "/" in a]:
        i, n = map(int, part.split("/"))
        tests = tests[i - 1::n]
    tmp = Path(tempfile.mkdtemp(prefix="vocalink-harness-"))
    server, port = start_server(tmp)
    key = (tmp / "data" / "session").read_text()
    try:
        with sync_playwright() as pw:
            browser = pw.chromium.launch()
            for test in tests:
                print("--", test.__name__[5:], flush=True)
                opened = []

                def open_page(**options):
                    opened.append(run.Page(browser, f"{address(port)}/?k={key}", **options))
                    return opened[-1]

                try:
                    reset_prefs(port, key)
                    test(open_page)
                    equal("no script errors", opened[-1].errors, [])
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
