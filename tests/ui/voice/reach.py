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
import editing  # noqa: E402
import joined  # noqa: E402,F401  (the page with the real voice)
from joined import call, press  # noqa: E402
from run import BINARY, WRITE, address, can_run, check, equal, failed, launch, reset_prefs, start_server  # noqa: E402

# The 28 tools of the first step as they were measured (experiments/assistant).
MEASURED = "fbb9814c770ce70abbc4ad4bbb4f17fa675227bd204ad8c5cbe4bb077766ebcc"

# The settings whose values are the app's own, the same for everybody: only these
# may be told to a service. A new one is added here, or marked `private` in
# core/options.js.
THE_APPS_OWN = """punctuation join instructions review recordings rate theme interface_size zoom selection_bar focus typewriter
    read_changes monospace sidebar goal paper orientation word_keys""".split()
# The settings whose values a service is told.
TOLD = """import('/js/actions.js').then(a => a.others(app, true)).then(l => l
    .filter(t => t.name.startsWith('set_') && JSON.stringify(t.parameters.properties.value) !== '{"type":"string"}')
    .map(t => t.name.slice(4)))"""

# A page script that ends in an arrow function is called by Playwright: those that
# only put one somewhere end in 0.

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
  const fields = document.querySelectorAll("dialog.settings .body :is(input, select, textarea, button[id]):not(.shortcut-search)");
  // "context-*" is one for each model.
  const has = (o, id) => o.fields.some((f) => (f.endsWith("*") ? id.startsWith(f.slice(0, -1)) : f === id));
  for (const el of fields) {
    seen.push(el.id);
    const mine = options.filter((o) => has(o, el.id));
    if (mine.length !== 1) { faults.push(`${el.id || el.outerHTML}: in ${mine.length} settings`); continue; }
    const [option] = mine;
    if (el.localName !== "select" || option.ai || option.lookup) continue;
    const values = await option.values(app), labels = values.map(([, label]) => label);
    // Each with what it costs beside it.
    if (option.id === "context") {
      if ([...el.options].map((o) => o.value).join() !== values.map(([v]) => v).join()) faults.push(`${el.id}: other sizes`);
      continue;
    }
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
    p = open_page()
    p.fake.assistant = [run.assistant_model("qwen3.5-9b", "Small helper", 56, context=4096)]
    p.fake.recommended = "qwen3.5-9b"
    p.reload()
    p.ready()
    p.new_doc("One is here.", title="Story")
    p.js("app.show('settings')")
    p.wait_for_selector("dialog.settings nav button")
    sections, seen = p.js("[...document.querySelectorAll('dialog.settings nav button[data-section]')].map(b => b.dataset.section)"), []
    equal("all sections are walked through", sections, ["models", "voice", "editing", "network", "look", "document", "shortcuts"])
    for section in sections:
        p.click(f"dialog.settings nav button[data-section={section}]")
        if section == "editing":
            p.wait("document.querySelectorAll('dialog.settings .rulesets li').length >= 6")
        check(f"settings, {section}: something is there", p.js("document.querySelector('dialog.settings .body').children.length > 1"))
        found = p.js(FIELDS)
        seen += found["seen"]
        equal(f"settings, {section}: every field is in the table", found["faults"], [])
    check("the walk saw them", {"theme", "rate", "network-switch", "assistant-key", "docfont", "wordkeys", "context-qwen3.5-9b", "measure-qwen3.5-9b"} <= set(seen), seen)
    p.js("document.querySelector('dialog.settings .body').append(Object.assign(document.createElement('input'), { id: 'made-up' }))")
    equal("a new field is found", p.js(FIELDS)["faults"], ["made-up: in 0 settings"])
    p.click("dialog.settings .close")
    # The size is the computer's to say, which is not here: the setting is stored for the model in use.
    p.js("""import('/js/core/options.js').then(async ({ optionOf, valueFor }) => {
        const o = optionOf("context"); await o.set(app, await valueFor(app, o, "more")); })""")
    equal("how much the model in use reads at once", p.js("app.settings.context"), {"qwen3.5-9b": 8192})
    equal("what is set can be read again, for every value of every setting", p.js("""async () => {
        const { options, valueFor } = await import("/js/core/options.js");
        const wrong = [];
        for (const o of options.filter((o) => !o.ai && !o.lookup && o.id !== "context" && (!o.when || o.when(app)))) {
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

    say(p, "What did this look like yesterday?", other("show how this text was before"), [call("versions")])
    finished(p)
    asked = p.fake.ai.asked[-1]
    equal("the second question", [asked["other"], asked["what"], "delete" in [t["name"] for t in asked["tools"]]],
          [True, "show how this text was before", False])
    check("with what is open and chosen", '"Story"' in asked["state"] and "theme=light" in asked["state"] and "Two is here" not in asked["state"], asked["state"])
    p.wait_for_selector("dialog.versions")
    p.click("dialog.versions button:text('Close')")

    say(p, "Make the page bigger.", other("make the page bigger"), [call("set_zoom", value="larger")])
    finished(p)
    equal("the page is bigger", p.js("app.prefs.get('zoom')"), "1.15")
    press(p, "Undo")
    equal("and as before", p.js("document.querySelector('#mount').style.zoom"), "1")

    p.js("app.docs.saveAs = async (id, format) => ((window.savedAs = format), true); 0")
    say(p, "Save this as a Word file.", other("save as a Word file"), [call("save_as", format="docx")])
    p.wait_for_selector("dialog.question")
    equal("nothing leaves before the answer", p.js("window.savedAs"), None)
    p.click("dialog.question button.primary")
    check("saved as Word", "Saved" in finished(p) and p.js("savedAs") == "docx", p.js("told"))

    for _ in range(2):
        say(p, "Turn on focus mode.", other("turn on focus mode"))
        finished(p)
        equal("focus mode is set, not switched", p.js("document.body.classList.contains('focus')"), True)
    say(p, "Turn off focus mode.", held=True)
    finished(p)
    equal("with the key held a title needs no model", [p.js("document.body.classList.contains('focus')"), p.fake.ai.asked], [False, []])

    p.js("window.quits = 0; app.docs.quit = async () => void quits++; 0")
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


def heard(p, calls, answer=None):
    """A wish that the second step takes for these calls."""
    say(p, "Change it, would you.", other("a wish"), calls)
    if answer:
        p.click(f"dialog.question button:text('{answer}')")
    return finished(p)


def undone(p):
    press(p, "Undo")
    p.wait("[...document.querySelectorAll('.toast span')].at(-1).textContent.includes('Undone')")


def test_suggestions(open_page):
    p = open_page()
    server = editing.Server()
    p.context.route("**/api/docs/*/editing**", server.handle)
    text = "The dor was red. Nobody answerd it."
    p.new_doc(text, title="Story")
    server.next = [editing.change(text, "dor", "door"), editing.change(text, "answerd", "answered")]
    words = lambda: p.texts()[0]

    say(p, "Proofread the last paragraph.")
    p.wait_for_selector("dialog.editing[open]")
    equal("said plainly it needs no model", [p.fake.ai.asked, p.js("""[document.querySelector('#editing-ruleset').selectedOptions[0].textContent,
        document.querySelector('dialog.editing input[name=scope]:checked').value]""")], [[], ["Proofreading", "selection"]])
    equal("and writes nothing", words(), text)
    p.keyboard.press("Escape")

    told = heard(p, [call("edit_with_ai", ruleset="Fiction", target={"unit": "paragraph", "which": "current"})])
    check("asking for suggestions is not taken for a change that failed", "Not done" not in told, told)
    # It only opens a dialog: there is nothing an Undo could take back.
    equal("so its card offers no Undo", p.locator(".toast").last.get_by_role("button", name="Undo").count(), 0)
    p.wait_for_selector("dialog.editing[open]")
    equal("with the rules and the piece that were named", p.js("""[document.querySelector('#editing-ruleset').selectedOptions[0].textContent,
        document.querySelector('dialog.editing input[name=scope]:checked').value]"""), ["Fiction", "selection"])
    equal("nothing starts by itself", server.started, [])
    p.click("dialog.editing button.primary")
    p.wait("app.editing.open === 2")

    heard(p, [call("next_change")])
    check("the second step is told of them", "suggested changes to decide on: 2" in p.fake.ai.asked[-1]["state"], p.fake.ai.asked[-1]["state"])
    check("rejecting says so", "Rejected the suggestion" in heard(p, [call("reject_change")]), p.js("told"))
    equal("one is left", [p.js("app.editing.open"), words()], [1, text])
    undone(p)
    equal("Undo brings it back", [p.js("app.editing.open"), words()], [2, text])
    say(p, "Accept all suggestions.", other("accept all suggestions"))
    check("accepting all needs no second question", "Accepted 2 suggestions" in finished(p) and len(p.fake.ai.asked) == 1, p.js("told"))
    equal("and changes the text", words(), "The door was red. Nobody answered it.")
    undone(p)
    equal("one Undo for all", [p.js("app.editing.open"), words()], [2, text])
    check("rejecting all", "Rejected 2 suggestions" in heard(p, [call("reject_all_changes")]), p.js("told"))
    undone(p)
    equal("too", p.js("app.editing.open"), 2)
    check("a No keeps them", "stay" in heard(p, [call("stop_editing")], "Keep them") and p.js("app.editing.open") == 2, p.js("told"))
    check("stopping asks, then removes them", "Stopped" in heard(p, [call("stop_editing")], "Stop and remove") and not p.js("app.editing.active"), p.js("told"))
    check("then there is nothing to accept", "not possible right now" in heard(p, [call("accept_change")]), p.js("told"))
    p.context.close()


def test_rulesets(open_page):
    p = start(open_page)
    look = lambda: p.js("app.api('/api/editing').then(a => a.rulesets.map(({ name, text, level, changed }) => [name, text, level, changed]))")
    before = look()
    fiction = next(r for r in before if r[0] == "Fiction")
    for call_, seen in ((call("make_rules", name="Letters to Ada", rules="Keep it warm.", level="mistakes"), ["Letters to Ada", "Keep it warm.", "mistakes", False]),
                        (call("copy_rules", name="fiction"), ["Fiction (copy)", *fiction[1:]]),
                        (call("copy_rules", name="Fiction", new_name="My novel"), ["My novel", *fiction[1:]]),
                        (call("change_rules", name="Fiction", new_name="Novels"), ["Novels", *fiction[1:3], True]),
                        (call("change_rules", name="Fiction", rules="Leave dialogue alone."), ["Fiction", "Leave dialogue alone.", fiction[2], True])):
        told = heard(p, [call_])
        check(f"{call_['tool']}: done", seen in look(), [told, look()])
        undone(p)
        equal(f"{call_['tool']}: Undo", look(), before)
    heard(p, [call("make_rules", name="Letters to Ada", rules="Keep it warm.")])
    mine = look()
    check("a name is there once", "already" in heard(p, [call("make_rules", name="letters to ada", rules="x")]), p.js("told"))
    heard(p, [call("make_rules", name="Letters to Bo", rules="Keep it short.")])
    check("a part of two names deletes neither", "Say which rules" in heard(p, [call("delete_rules", name="letters")]) and len(look()) == len(mine) + 1, p.js("told"))
    heard(p, [call("delete_rules", name="Letters to Bo")], "Yes")
    say(p, "Change it, would you.", other("a wish"), [call("delete_rules", name="to ada")])
    p.wait_for_selector("dialog.question")
    equal("it asks, with the whole name", [p.inner_text("dialog.question h2"), look()], ["Delete the rules “Letters to Ada”?", mine])
    p.click("dialog.question button:text('Cancel')")
    finished(p)
    equal("a No keeps them", look(), mine)
    heard(p, [call("delete_rules", name="Letters to Ada")], "Yes")
    equal("deleted", look(), before)
    undone(p)
    equal("and back", look(), mine)
    heard(p, [call("change_rules", name="Fiction", level="free")])
    changed = look()
    heard(p, [call("delete_rules", name="Fiction")], "Yes")
    equal("a shipped one is put back", look(), mine)
    undone(p)
    equal("and as it was changed", look(), changed)
    heard(p, [call("delete_rules", name="Fiction")], "Yes")
    check("one that came with the app stays", "came with VocalInk" in heard(p, [call("delete_rules", name="Fiction")]), p.js("told"))
    check("one nobody has", "Say which rules" in heard(p, [call("copy_rules", name="Poems")]), p.js("told"))
    heard(p, [call("delete_rules", name="Letters to Ada")], "Yes")
    p.context.close()


def test_no_names_to_a_service(open_page):
    p = start(open_page, title="Shown")
    heard(p, [call("make_rules", name="Letters to Ada about the divorce", rules="Keep it warm.")])
    p.js("app.docs.create({ title: 'Secret plan', mode: 'rich' }).then(() => app.docs.show(app.docs.tabs[0].id))")
    heard(p, [call("versions")])
    p.click("dialog.versions button:text('Close')")
    check("the model on this computer is told", "divorce" in json.dumps(p.fake.ai.asked[-1]) and "Secret plan" in p.fake.ai.asked[-1]["state"], p.fake.ai.asked[-1]["state"])
    p.context.request.patch(p.base + "/api/settings", headers=WRITE, data={"cloud": {"assistant": {"kind": "openai", "url": "https://words.example/v1", "model": "m"}}})
    p.js("app.api('/api/settings').then((s) => { app.settings = s; app.prefs.set('assistant', 'cloud') })")
    heard(p, [call("versions")])
    p.click("dialog.versions button:text('Close')")
    sent = json.dumps(p.fake.ai.asked, ensure_ascii=False)
    equal("both steps went to the service", [a["model"] for a in p.fake.ai.asked], ["cloud", "cloud"])
    equal("without the names of rules and of other documents", [n for n in ("divorce", "Fiction", "Secret plan") if n in sent], [])
    p.js("app.prefs.set('assistant', null)")
    heard(p, [call("delete_rules", name="Letters to Ada about the divorce")], "Yes")
    p.context.close()


def test_no_values_of_this_computer_to_a_service(open_page):
    p = open_page()
    p.fake.assistant = [run.assistant_model("helper-of-ours", "Our own helper", 56, context=4096)]
    p.fake.recommended = "helper-of-ours"
    p.reload()
    p.ready()
    p.new_doc("One is here.", title="Story")
    p.js("app.docs.change({ font: 'Acme Merger Draft', size: 13.5 })")
    mine = ("Acme Merger Draft", "13.5", "helper-of-ours", "Our own helper")
    told = lambda cloud: json.dumps(p.js(f"import('/js/actions.js').then(a => a.others(app, {cloud}))"), ensure_ascii=False)
    check("the model on this computer is told them", all(m in told("false") for m in ("Acme Merger Draft", "13.5", "helper-of-ours")), told("false"))
    equal("a service is not", [m for m in mine if m in told("true")], [])
    equal("and no value of a setting that is not the app's own", [o for o in p.js(TOLD) if o not in THE_APPS_OWN], [])
    p.js("""import('/js/core/options.js').then(({ options }) => options.push({ id: "made_up", title: "Made up", effect: "view",
        values: () => [["x", "A name of the user"]], get: () => "x", set: () => {} }))""")
    equal("a new one that is not marked is found", [o for o in p.js(TOLD) if o not in THE_APPS_OWN], ["made_up"])
    # What the service answers with the type only is still checked by the page.
    p.js("""import('/js/core/options.js').then(async ({ optionOf, valueFor }) => (window.checked = [
        await valueFor(app, optionOf("font"), "georgia"), await valueFor(app, optionOf("font"), "Comic").catch(() => "refused")]))""")
    equal("an answer is checked as before", p.js("checked"), ["Georgia", "refused"])
    p.context.close()


def test_no_undone_for_nothing(open_page):
    p = start(open_page, title="First")
    first = p.doc()["id"]
    # An empty one, which closes without a question.
    p.js("app.docs.create({ title: 'Other', mode: 'rich' })")
    other_doc = p.doc()["id"]
    heard(p, [call("move_tab", to="left")])
    p.js("(id) => app.docs.close(id, null)", other_doc)
    equal("the moved document is closed", p.js("app.docs.tabs.map(d => d.id)"), [first])
    press(p, "Undo")
    p.wait("[...document.querySelectorAll('.toast span')].at(-1).textContent.includes('closed meanwhile')")
    equal("the other tabs are as they were", p.js("app.docs.tabs.map(d => d.id)"), [first])
    for tool, more in (("read_aloud", {"target": {"unit": "document", "which": "all"}}), ("pause_reading", {})):
        p.js("""() => { const r = window.reader = { on: false }; app.reading = { get on() { return r.on; },
            start: async () => void (r.on = true), pause() {}, stop: () => void (r.on = false) }; r.on = %s }""" % ("true" if tool == "pause_reading" else "false"))
        heard(p, [call(tool, **more)])
        p.js("() => { reader.on = false }")
        press(p, "Undo")
        p.wait("[...document.querySelectorAll('.toast span')].at(-1).textContent.includes('Reading has ended')")
        check(f"{tool}: Undo after the end does not say Undone", "Undone" not in p.js("[...document.querySelectorAll('.toast span')].at(-1).textContent"))
    p.context.close()


def test_measuring(open_page):
    p = start(open_page)
    p.context.route("**/api/models/*/measure*", lambda r: r.fulfill(json={"read": 80.4, "write": 9.52}))
    heard(p, [call("measure_model")])
    p.wait("document.querySelector('#toasts').textContent.includes('reads 80 and writes 9.5 words a second')")
    check("the assistant in use was measured", True)
    p.context.close()


def test_no_way_to_the_network(open_page):
    p = start(open_page)
    kept = lambda: p.context.request.get(p.base + "/api/settings").json()
    before = kept()
    sent = []
    p.pg.on("request", lambda r: r.method == "PATCH" and r.url.endswith("/api/settings") and sent.append(r.post_data_json))
    # What would leave the page is only noted.
    p.js("""app.docs.quit = async () => {}; app.docs.saveAs = async () => true; app.docs.export = async () => true; window.print = () => {};
        app.docs.remove = async () => {}; app.docs.openFile = async () => true; app.ask = async () => true; window.opened = []; window.open = (u) => opened.push(u); 0""")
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
    for said in ("Delete text.", "Delete text, please.", "Rewrite text."):
        say(p, said, held=True, first=other(said), second=[call("delete")])
        finished(p)
        equal(f"without saying what, nothing is deleted: {said}", p.texts(), ["One is here. Two is here."])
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
            browser = launch(pw)
            for test in can_run(tests):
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
