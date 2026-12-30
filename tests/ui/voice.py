#!/usr/bin/env python3
"""Browser tests of speaking to the page (ui/js/actions.js and ui/js/voice), on a
bare page with the real editor and a small fake of the rest of the app. Needs
Python Playwright (with Chromium) and a built target/release/vocalink:
  python tests/ui/voice.py [name...] [part/parts]
  python tests/ui/voice.py --write-tools   makes experiments/assistant/tools.json
                                           from ui/js/actions.js

It starts its own server with temporary folders. The microphone is a sound file,
and what the models answer (transcribe, assistant, speak) is given by the test."""

import json, shutil, sys, tempfile, traceback
from pathlib import Path

from playwright.sync_api import sync_playwright

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
sys.path[:0] = [str(HERE), str(HERE / "voice")]
from run import BINARY, address, can_run, check, chromium_only, equal, failed, launch, reset_prefs, start_server  # noqa: E402
from editor import block  # noqa: E402
from harness import Page  # noqa: E402
from sound import speech_like, wav  # noqa: E402

NO_MICROPHONE = "it cannot be given a sound file as its microphone"
TOOLS = ROOT / "experiments" / "assistant" / "tools.json"
OTHERS_FILE = TOOLS.with_name("others.json")


def load_cases():
    """The measured cases, read with the code that scores them."""
    import importlib.util
    spec = importlib.util.spec_from_file_location("measure", ROOT / "experiments" / "assistant" / "run.py")
    measure = importlib.util.module_from_spec(spec)
    sys.dont_write_bytecode = True
    spec.loader.exec_module(measure)
    return measure, list(measure.cases([TOOLS.parent / "cases_tune.tsv", TOOLS.parent / "cases_heldout.tsv"]))


def call(tool, **args):
    return {"tool": tool, "args": args}


def target(unit, which="current", **more):
    return {"unit": unit, "which": which, **more}


STORY = ["One is here. Two is here. Three is here.", "Alpha came. Beta went."]

# ------------------------------------------------------------------ the list

KEYED = ("delete replace rewrite compose diagram format style align list change_case move select go_to insert_text undo redo read_aloud "
         "stop_reading stop_dictating new_document open_document save close_document switch_document find "
         "set_language count_words answer").split()
OTHERS = ("save_as export print rename_document next_tab previous_tab toggle_dictation undo_dictated bold italic "
          "underline strikethrough subscript superscript grow_font shrink_font grow_font_point shrink_font_point clear_format "
          "copy_format paste_format paste_plain indent_more indent_less line_spacing page_break link repeat replace_text find_next "
          "go_to_place move_up move_down nbsp nbhyphen insert_date pause_reading read_next read_previous read_faster read_slower palette library sidebar versions "
          "settings models shortcuts setup theme focus_mode quit write_down go_to_card "
          "delete_document trash recordings move_tab letters set_option own_command measure_model "
          "edit_with_ai next_change previous_change accept_change reject_change accept_all_changes reject_all_changes stop_editing "
          "rulesets make_rules copy_rules change_rules delete_rules").split()


def test_the_list(open_page):
    p = open_page()
    ids = p.js("actions.actions.map(a => a.id)")
    equal("exactly the ids of the contract, once each", sorted(ids), sorted(KEYED + OTHERS))
    equal("those for the voice", p.js("actions.tools(app).map(t => t.name)"), [*KEYED, "other_command"])
    equal("others.json too", p.js("actions.others(app)"), json.loads(OTHERS_FILE.read_text(encoding="utf-8")))
    equal("tools.json is made from actions.js (--write-tools)", p.js("actions.tools(app)"), json.loads(TOOLS.read_text(encoding="utf-8")))
    p.js("app.languages = [{code: 'en'}, {code: 'de'}]")
    equal("the languages come from the app", p.js("actions.tools(app).find(t => t.name === 'set_language').parameters.properties.language.enum"), ["en", "de"])
    keys = p.js("actions.actions.flatMap(a => [...(a.keys || []), ...(a.variants || []).flatMap(v => v.keys)])")
    equal("no key is used twice", sorted(keys), sorted(set(keys)))
    check("every entry has a title and runs", p.js("actions.actions.every(a => a.title && typeof a.run === 'function')"))
    p.close()


# ------------------------------------------------------------------ the filter

def test_filter(open_page):
    p = open_page()
    measure, cases = load_cases()
    found = p.js("(cases) => cases.map(([lang, heard]) => ({could: intent.could(lang, heard), fixed: intent.fixed(lang, heard, {unit: 'dictated', which: 'last'})}))",
                 [c[:2] for c in cases])
    missed, spared, stories, plain, wrong = [], 0, 0, 0, []
    for (lang, heard, expected, _), got in zip(cases, found):
        if expected == "-":
            stories += 1
            spared += not got["could"]
            if got["fixed"]:
                wrong.append(heard)
        elif not got["could"] and not got["fixed"]:
            missed.append(heard)
        if expected != "-" and got["fixed"]:
            plain += 1
            if not measure.score(expected, got["fixed"])[2] and got["fixed"][0]["tool"] not in ("undo_dictated", "read_aloud", "format"):
                wrong.append(heard)
    print(f"NUMBERS: instructions lost {len(missed)}/{len(cases) - stories}, stories never sent to the model "
          f"{spared}/{stories}, instructions needing no model {plain}", flush=True)
    equal("no instruction of the measured cases is lost", missed, [])
    equal("no story is carried out without the model, and fixed calls are right", wrong, [])
    for lang, said, tool, args in (
            ("en", "Undo.", "undo", {}), ("en", "Undo that, please.", "undo", {}), ("en", "okay redo", "redo", {}),
            ("en", "Stop dictating.", "stop_dictating", {}), ("en", "Save the file.", "save", {}),
            ("en", "Scratch that.", "undo_dictated", {}), ("en", "Read that back.", "read_aloud", {}),
            ("en", "Bold that.", "format", {"mark": "bold", "target": {"unit": "selection"}}),
            ("en", "Remove the last three sentences.", "delete", {"target": target("sentence", "last", count=3)}),
            ("en", "Delete last 12 words", "delete", {"target": target("word", "last", count=12)}),
            ("en", "Erase the last paragraph.", "delete", {"target": target("paragraph", "last", count=1)}),
            ("tr", "Geri al.", "undo", {}), ("tr", "Belgeyi kaydet.", "save", {}), ("tr", "Okumayı durdur.", "stop_reading", {}),
            ("tr", "Son üç cümleyi sil.", "delete", {"target": target("sentence", "last", count=3)}),
            ("tr", "Son kelimeyi sil", "delete", {"target": target("word", "last", count=1)}),
            ("tr", "Son paragrafı sil.", "delete", {"target": target("paragraph", "last", count=1)}),
            ("tr", "Bunu kalın yap.", "format", {"mark": "bold", "target": {"unit": "selection"}}),
            ("en", "Strike that through.", "format", {"mark": "strikethrough", "target": {"unit": "selection"}}),
            ("en", "Make that a bulleted list.", "list", {"kind": "bullets", "target": {"unit": "selection"}}),
            ("en", "Turn this into a numbered list", "list", {"kind": "numbers", "target": {"unit": "selection"}}),
            ("en", "Put that in capitals.", "change_case", {"to": "capitals", "target": {"unit": "selection"}}),
            ("tr", "Bunu numaralı liste yap.", "list", {"kind": "numbers", "target": {"unit": "selection"}}),
            ("tr", "Bunu büyük harf yap.", "change_case", {"to": "capitals", "target": {"unit": "selection"}}),
            ("tr", "Bunun üstünü çiz.", "format", {"mark": "strikethrough", "target": {"unit": "selection"}}),
            ("de", "Mach daraus eine Aufzählung.", "list", {"kind": "bullets", "target": {"unit": "selection"}}),
            ("de", "Streich das durch.", "format", {"mark": "strikethrough", "target": {"unit": "selection"}}),
            ("es", "Pon eso en mayúsculas.", "change_case", {"to": "capitals", "target": {"unit": "selection"}}),
            ("en", "Proofread the last paragraph.", "edit_with_ai", {"ruleset": "proofreading", "target": {"unit": "paragraph", "which": "last"}}),
            ("en", "Please proofread this chapter for me.", "edit_with_ai", {"ruleset": "proofreading", "target": {"unit": "section", "which": "current"}}),
            ("en", "Proofread the whole text.", "edit_with_ai", {"ruleset": "proofreading", "target": {"unit": "document", "which": "all"}}),
            ("en", "Proofread that.", "edit_with_ai", {"ruleset": "proofreading", "target": {"unit": "selection"}}),
            ("tr", "Son paragraftaki yazım hatalarını düzelt.", "edit_with_ai", {"ruleset": "proofreading", "target": {"unit": "paragraph", "which": "last"}}),
            ("tr", "Bu bölümdeki yazım hatalarını bul.", "edit_with_ai", {"ruleset": "proofreading", "target": {"unit": "section", "which": "current"}}),
            ("tr", "Yazım hatalarını göster.", "edit_with_ai", {"ruleset": "proofreading", "target": {"unit": "document", "which": "all"}}),
            ("fr", "Barre ça.", "format", {"mark": "strikethrough", "target": {"unit": "selection"}})):
        equal(f"without a model: {said}", p.js("([l, s]) => intent.fixed(l, s, {unit: 'selection'})", [lang, said]), [call(tool, **args)])
    for lang, said in (("en", "Stop."), ("en", "Undo my buttons, she said."), ("en", "Delete the last word, he told her."),
                       ("en", "“Undo.”"), ("en", "Save?"), ("en", "Please delete that."), ("de", "Speichern."),
                       ("tr", "Sil bunu, dedi adam."), ("en", "I will not undo that"),
                       ("en", "Make that a list of names, she said."), ("en", "Strike that bargain."), ("en", "Proofread the letter, she said."), ("en", "Proofread my heart."), ("tr", "Yazım hatalarını düzelt, dedi öğretmen."), ("de", "Streich das durch, sagte der Mann."),
                       ("fr", "Barre la porte."), ("es", "Tacha eso de la lista, dijo.")):
        equal(f"not without a model: {said}", p.js("([l, s]) => intent.fixed(l, s, null)", [lang, said]), None)
    long = " ".join(["delete"] + ["word"] * 25)
    equal("long passages are never asked about", p.js("(s) => [intent.could('en', s), intent.could('xx', s)]", long), [False, False])
    equal("without a phrase file every short passage is asked", p.js("intent.could('pl', 'Zupełnie zwykłe zdanie.')"), True)
    for said, rest in (("VocalInk, delete that.", "delete that."), ("Vocal Ink delete that", "delete that"), ("vocal inc. Undo", "Undo"),
                       ("Vocal link: save", "save"), ("Vocal inclusion matters.", None), ("He said vocal ink.", None)):
        equal(f"wake word: {said}", p.js("(s) => intent.wake(s)", said), rest)
    p.close()


# ------------------------------------------------------------------ every voice action

def test_text_actions(open_page):
    p = open_page()

    def does(name, args, want, said, content=STORY, mode="rich", check_blocks=None):
        p.open(*content, mode=mode)
        before = p.blocks()
        p.hear(f"Please change {name}", [call(name, **args)])
        got = p.texts() if check_blocks is None else check_blocks(p.blocks())
        equal(f"{name}: done", got, want)
        card = p.messages()[-1]
        check(f"{name}: the card says what was heard and done", card.startswith(f"“Please change {name}” — ") and said in card, card)
        equal(f"{name}: buttons", p.buttons(), ["Undo", "Write it instead"])
        p.press("Undo")
        equal(f"{name}: Undo gives everything back", p.blocks(), before)

    does("delete", {"target": target("sentence", "last", count=2)}, ["One is here. Two is here. Three is here."], "Removed 2 sentences")
    does("replace", {"find": "is", "with": "was"}, ["One was here. Two was here. Three was here.", "Alpha came. Beta went."], "3 places")
    p.fake.new_text.append("Shorter.")
    p.js("app.prefs.set('review', '0')")
    does("rewrite", {"target": target("paragraph", "first"), "instruction": "shorten it"}, ["Shorter.", "Alpha came. Beta went."], "Rewrote")
    equal("rewrite: the assistant got the passage and the wish", [p.fake.written[-1]["text"], p.fake.written[-1]["instruction"], p.fake.written[-1]["model"]],
          [STORY[0], "shorten it", "helper"])
    p.fake.new_text.append("A poem.\n\nIts end.")
    does("compose", {"instruction": "a poem"}, [STORY[0], "Alpha came. Beta went. A poem.", "Its end."], "Wrote new text")
    marks = lambda blocks: [r for r in blocks[0]["runs"] if len(r) > 1]
    does("format", {"target": target("sentence", "first"), "mark": "bold"}, [{"text": "One is here.", "b": True}], "bold", check_blocks=marks)
    does("format", {"target": target("paragraph", "first"), "mark": "plain"}, [], "plain",
         content=[block({"text": "all of it", "b": True, "i": True, "u": True})], check_blocks=marks)
    does("style", {"target": target("paragraph", "first"), "style": "heading2"}, ["h2", "p"], "style", check_blocks=lambda b: [x["style"] for x in b])
    does("align", {"target": target("paragraph", "final"), "to": "center"}, [None, "center"], "centre", check_blocks=lambda b: [x.get("align") for x in b])
    does("move", {"target": target("paragraph", "final"), "to": "start"}, STORY[::-1], "Moved")
    does("insert_text", {"text": "hello"}, [STORY[0], STORY[1] + " hello"], "Wrote “hello”")

    for name, args, want in (("select", {"target": target("sentence", "first")}, "One is here."),
                             ("go_to", {"target": target("sentence", "first"), "edge": "before"}, ""),
                             ("find", {"text": "Two"}, "Two")):
        p.open(*STORY)
        end = p.js("editor.textAround(5).before")
        p.hear(f"Please change {name}", [call(name, **args)])
        equal(f"{name}: done", p.js("editor.textAround(100).selection"), want)
        if name == "go_to":
            equal("go_to: the cursor moved", p.js("editor.textAround(100).before"), "")
        if name == "find":
            equal("find: shown", p.inner_text(".vi-hl-find"), "Two")
        p.press("Undo")
        equal(f"{name}: Undo puts the cursor back", [p.js("editor.textAround(5).before"), p.js("editor.textAround(5).selection")], [end, ""])

    p.open(*STORY)
    p.hear("How many words?", [call("count_words")])
    check("count_words: the document", "13 words" in p.messages()[-1], p.messages())
    p.hear("How many words there?", [call("count_words", target=target("sentence", "first"))])
    check("count_words: a part", "3 words" in p.messages()[-1], p.messages())
    p.press("Write it instead")
    equal("Write it instead after something that changed nothing", p.texts()[1], STORY[1] + " How many words there?")
    p.close()


def test_history_and_answer(open_page):
    p = open_page()
    p.open()
    p.hear("First.")
    p.hear("Second.")
    p.hear("Take that back twice, would you", [call("undo", count=2)])
    equal("undo by voice", p.texts(), [""])
    p.press("Undo")
    equal("and Undo of it brings the text back", p.texts(), ["First. Second."])
    p.js("editor.undo()")
    p.hear("Do that again please, redo", [call("redo")])
    equal("redo by voice", p.texts(), ["First. Second."])
    p.press("Undo")
    equal("and taken back", p.texts(), ["First."])
    p.hear("Who is this about?", [call("answer", text="It is about <b>nobody</b>.")])
    equal("the answer is in a card, as text", p.messages()[-1], "It is about <b>nobody</b>.")
    equal("and writes nothing", p.texts(), ["First."])
    p.press("Read it aloud")
    p.wait(lambda: p.fake.spoken)
    equal("and can be read", p.fake.spoken[-1]["text"], "It is about <b>nobody</b>.")
    p.close()


def test_document_actions(open_page):
    p = open_page()
    other = p.open("Old words.", title="Travel notes")
    p.js("(id) => app.docs.close(id)", other)
    first = p.open(*STORY, title="Story")
    here = lambda: p.js("app.docs.current.id")

    p.hear("Start a new document", [call("new_document", title="Poems")])
    equal("new_document: asks first, then makes it", [len(p.js("log.asked")), p.js("app.docs.current.title"), p.texts()], [1, "Poems", [""]])
    p.press("Undo")
    equal("new_document: Undo goes back", here(), first)
    p.js("log.answers = [false]")
    p.hear("Start a new document", [call("new_document")])
    equal("a No leaves everything", [here(), "Cancelled" in p.messages()[-1]], [first, True])

    p.hear("Open travel notes", [call("open_document", name="travel notes")])
    equal("open_document by name", p.texts(), ["Old words."])
    p.press("Undo")
    equal("open_document: Undo goes back", here(), first)
    p.hear("Switch to the next one", [call("switch_document", name="next")])
    check("switch_document", here() != first)
    p.press("Undo")
    equal("switch_document: Undo goes back", here(), first)
    count = p.js("app.docs.tabs.length")
    p.hear("Close this document", [call("close_document")])
    equal("close_document", [p.js("app.docs.tabs.length"), "Close “Story”?" in p.js("log.asked")], [count - 1, True])
    p.press("Undo")
    equal("close_document: Undo opens it again", here(), first)

    p.hear("Save the file.")
    equal("save, without the model", [p.js("log.docs"), p.buttons()], [["save"], ["Write it instead"]])
    p.hear("Switch to Turkish", [call("set_language", language="tr")])
    equal("set_language", p.js("app.lang"), "tr")
    p.press("Undo")
    equal("set_language: Undo", p.js("app.lang"), "en")
    p.hear("Open a file please", [call("open_document")])
    equal("without a name the computer's dialog", p.js("log.docs.at(-1)"), "openFile")
    p.close()


@chromium_only(NO_MICROPHONE)
def test_listening_actions(open_page):
    p = open_page()
    p.open(*STORY)
    p.fake.replies = []
    p.js("app.dictation.start()")
    p.wait("app.dictation.on")
    p.hear("Stop listening to me", [call("stop_dictating")])
    equal("stop_dictating", p.js("app.dictation.on"), False)
    p.press("Undo")
    p.wait("app.dictation.on")
    check("stop_dictating: Undo listens again", True)
    p.js("app.dictation.stop()")

    p.hear("Read the first sentence to me", [call("read_aloud", target=target("sentence", "first"))])
    p.wait("app.reading.on")
    p.wait(lambda: p.fake.spoken)
    equal("read_aloud: the target", p.fake.spoken[0]["text"], "One is here.")
    p.press("Undo")
    equal("read_aloud: Undo stops", p.js("app.reading.on"), False)
    p.js("app.reading.start('here')")
    p.hear("Stop reading that", [call("stop_reading")])
    equal("stop_reading", p.js("app.reading.on"), False)
    p.close()


# ------------------------------------------------------------------ the flow

def test_flow(open_page):
    p = open_page()
    p.open()
    p.hear("The old house stood there.")
    equal("ordinary words are written without asking the model", [p.texts(), p.fake.asked], [["The old house stood there."], []])
    p.hear("She told him to delete it.")
    equal("asked, and taken as dictation", [len(p.fake.asked), p.texts()[0].endswith("She told him to delete it.")], [1, True])
    sent = p.fake.asked[-1]
    equal("what the model gets", [sent["utterance"], sent["model"], sent["lang"], len(sent["tools"]), sorted(sent["context"])],
          ["She told him to delete it.", "helper", "en", len(KEYED) + 1, ["after", "before", "mode", "selection", "title"]])
    p.hear("Delete the house, comma.", text="Delete the house,", raw="Delete the house comma")
    equal("decided with what was heard, written with the punctuation", [p.fake.asked[-1]["utterance"], p.texts()[0].endswith("Delete the house,")],
          ["Delete the house comma", True])

    p.open(*STORY)
    p.hear("Delete the last sentence, and make the first one bold",
           [call("delete", target=target("sentence", "final")), call("format", target=target("sentence", "first"), mark="bold")])
    check("two calls", p.blocks()[1]["runs"] == [{"text": "Alpha came."}] and p.blocks()[0]["runs"][0].get("b"), p.blocks())
    p.js("editor.undo()")
    equal("are one Undo step", p.blocks(), [block(t) for t in STORY])

    p.open(*STORY)
    p.hear("Delete the last sentence and then omega", [call("delete", target=target("sentence", "final")), call("replace", find="omega", **{"with": "x"})])
    check("a later failure says what was done", "Removed 1 sentence. Then it stopped: “omega” is not in the text." in p.messages()[-1], p.messages())
    p.press("Undo")
    equal("and that can be undone", p.texts(), STORY)
    p.hear("Delete the word omega", [call("delete", target=target("word", containing="omega"))])
    check("a failure writes nothing", "Not done: No word with “omega”" in p.messages()[-1] and p.texts() == STORY, p.messages())
    p.press("Write it instead")
    equal("unless asked for", p.texts()[1], STORY[1] + " Delete the word omega")

    p.open(*STORY)
    p.hear("Cut the final sentence", [call("delete", target=target("sentence", "final"))], text="Cut the final sentence.")
    p.press("Write it instead")
    equal("Write it instead undoes and writes", p.texts(), [STORY[0], STORY[1] + " Cut the final sentence."])
    p.hear("Cut the final sentence again", [call("delete", target=target("sentence", "final"))])
    p.js("editor.insertDictated('More.')")
    p.press("Undo")
    check("Undo does not reach past later words", "use Undo" in p.messages()[-1] and p.texts()[1].endswith("More."), p.messages())

    p.open(*STORY)
    p.hear("Remove the last sentence.")
    equal("a fixed instruction needs no model", [p.texts()[1], len(p.fake.asked)], ["Alpha came.", 7])
    p.hear("", action="undo", raw="scratch that")
    equal("scratch that takes an instruction back", p.texts(), STORY)
    p.hear("Dictated.")
    p.hear("", action="undo", raw="scratch that")
    equal("and otherwise the dictated words", p.texts(), STORY)

    p.open(*[f"Paragraph {i}." for i in range(14)])
    p.js("log.answers = [false]")
    p.hear("Delete everything", [call("delete", target=target("document", "all"))])
    equal("much text is asked about first", [p.js("log.asked"), len(p.texts())], [["Delete the whole document?"], 14])
    p.hear("Make all paragraphs bold", [call("format", target=target("paragraph", "all"), mark="bold")])
    equal("also many paragraphs", p.js("log.asked.at(-1)"), "Change the format of 14 paragraphs?")

    p.open()
    p.hear("“Listen,")
    n = len(p.fake.asked)
    p.hear("Delete the last sentence.")
    equal("inside an open quotation it is the story", [p.texts()[0].lower().endswith("“listen, delete the last sentence."), len(p.fake.asked)], [True, n])
    p.close()


def test_hands_free(open_page):
    p = open_page()
    p.open(*STORY)
    p.hear("VocalInk, take away the final sentence.", [call("delete", target=target("sentence", "final"))])
    equal("the wake word is not part of the instruction", [p.fake.asked[-1]["utterance"], p.texts()[1]], ["take away the final sentence.", "Alpha came."])
    p.hear("Vocal ink, a lovely morning.", [])
    equal("such a passage is never written", p.texts()[1], "Alpha came.")
    check("and says so", "did not understand" in p.messages()[-1], p.messages())
    p.hear("A lovely morning.", [], instruction=True)
    equal("nor with the instruction key", p.texts()[1], "Alpha came.")
    p.hear("Undo.", instruction=True)
    equal("which also works for the plain ones", p.texts(), STORY)
    p.close()


def test_without_and_off(open_page):
    p = open_page()
    p.open(*STORY)
    p.js("app.engines.assistant = []")
    equal("no model", p.js("app.assistant.model"), "")
    p.hear("Remove the last sentence.")
    equal("fixed instructions work", p.texts()[1], "Alpha came.")
    p.hear("Change everything.")
    p.hear("Change it again.")
    equal("others are written", p.texts()[1], "Alpha came. Change everything. Change it again.")
    equal("with the hint once", sum("download an assistant" in m for m in p.messages()), 1)
    p.press("Choose one")
    equal("which leads to the models", p.js("log.shown"), ["settings/models"])
    # A computer that could do more, with only a smaller model downloaded.
    p.js("app.engines.assistant = [{ id: 'big', fit: 'good' }, { id: 'huge', fit: 'too_big', downloaded: true }, { id: 'small', fit: 'good', downloaded: true }]")
    p.js("app.engines.recommended.assistant = 'big'")
    equal("the one that is here is used, though another is recommended", p.js("app.assistant.model"), "small")
    p.js("app.prefs.set('instructions', '0')")
    p.open(*STORY)
    p.hear("Remove the last sentence.")
    p.hear("VocalInk, undo")
    equal("switched off, everything is written", p.texts()[1], STORY[1] + " Remove the last sentence. VocalInk, undo")
    equal("and the model is not asked", p.fake.asked, [])
    p.close()


def test_failures(open_page):
    p = open_page()
    p.open(*STORY)
    p.hear("Delete it all now", 500)
    check("an assistant that fails writes the words and says why",
          p.texts()[1].endswith("Delete it all now") and any("did not work: it broke" in m for m in p.messages()), [p.texts(), p.messages()])
    p.hear("Delete that too", {"calls": [], "warning": "the assistant did not work: no memory"})
    check("so does its warning", p.texts()[1].lower().endswith("delete that too") and "The assistant did not work: no memory." in p.messages(), p.messages())
    p.hear("Plain words.", warning="the command helper did not work")
    check("a warning of the transcriber is shown", "The command helper did not work." in p.messages(), p.messages())

    p.open(*STORY)
    p.fake.hold.add("write")
    p.fake.calls.append([call("rewrite", target=target("paragraph", "first"), instruction="x")])
    p.js("window.job = app.assistant.handle({docId: editor.current, lang: 'en', text: 'Rewrite it', raw: 'Rewrite it'}); 0")
    p.wait(lambda: p.fake.held)
    check("says it is working", "Working…" in p.messages(), p.messages())
    p.js("editor.replaceText({find: 'Two', with: 'Zwei'})")
    p.fake.held.pop().fulfill(json={"text": "New."})
    p.js("job")
    check("a passage that changed meanwhile is not replaced", "Zwei" in p.texts()[0] and "changed while" in p.messages()[-1], [p.texts(), p.messages()])
    p.fake.hold.clear()

    p.open("Words.", mode="text")
    p.hear("Make it centred", [call("align", target=target("paragraph"), to="center")])
    check("what a document cannot do is said", "Only rich text" in p.messages()[-1], p.messages())

    p.open("**a b**", mode="markdown")
    p.hear("Make it all plain", [call("format", target=target("paragraph"), mark="plain")])
    equal("plain in Markdown", p.texts(), ["a b"])
    p.js("editor.undo()")
    equal("is one step too", p.texts(), ["**a b**"])

    p.js("app.prefs.set('assistant', 'cloud')")
    p.open(*STORY)
    p.hear("Delete the final sentence", [call("delete", target=target("sentence", "final"))])
    equal("a cloud assistant goes through the network's door", [p.js("log.network.at(-1)[0]"), p.fake.asked[-1]["model"], p.fake.asked[-1]["once"]],
          ["words.example", "cloud", True])
    why = p.js("log.network.at(-1)[1]")
    check("which says who hears it, and what", all(w in why for w in ("passage to be changed", "title", "sent to words.example")), why)
    p.close()


def test_formats_by_voice(open_page):
    p = open_page()

    def runs(mode, content, name, **args):
        p.open(content, mode=mode)
        p.hear("Please change it", [call(name, **args)])
        return p.blocks(), p.messages()[-1]

    first = target("paragraph", "first")
    for mark, run in (("strikethrough", {"s": True}), ("subscript", {"v": "sub"}), ("superscript", {"v": "sup"})):
        blocks, card = runs("rich", "Water", "format", target=first, mark=mark)
        equal(f"rich {mark}", blocks[0]["runs"], [{"text": "Water", **run}])
    p.hear("Make it plain", [call("format", target=first, mark="plain")])
    equal("plain takes them away", p.blocks()[0]["runs"], [{"text": "Water"}])
    blocks, _ = runs("markdown", "Water", "format", target=first, mark="strikethrough")
    equal("Markdown strikethrough", p.texts(), ["~~Water~~"])
    for mode, mark, hint in (("markdown", "subscript", "Markdown files cannot hold subscript. Save as Word to use it."),
                             ("text", "bold", "Plain text files cannot hold bold. Save as Word or Markdown to use it.")):
        _, card = runs(mode, "Water", "format", target=first, mark=mark)
        check(f"{mode} says it cannot hold {mark}", hint in card and p.texts() == ["Water"], card)

    every = target("paragraph", "all")
    blocks, card = runs("rich", "Eggs", "list", target=every, kind="numbers")
    equal("a list", [blocks[0].get("list"), "numbered list" in card], [{"kind": "number", "level": 0}, True])
    p.hear("Please change it back", [call("list", target=every, kind="none")])
    equal("and back to normal text", p.blocks()[0].get("list"), None)
    for mode, kind, want in (("markdown", "bullets", "- Eggs"), ("markdown", "numbers", "1. Eggs"), ("text", "bullets", "- Eggs")):
        runs(mode, "Eggs", "list", target=every, kind=kind)
        equal(f"{mode} {kind}", p.texts(), [want])
    p.js("editor.undo()")
    equal("one Undo", p.texts(), ["Eggs"])
    _, card = runs("text", "Eggs", "list", target=every, kind="numbers")
    check("plain text has no numbered lists", "cannot hold numbered lists" in card, card)

    for mode in ("rich", "markdown", "text"):
        for to, want in (("capitals", "THE OLD HOUSE. IT FELL."), ("small", "the old house. it fell."),
                         ("title", "The Old House. It Fell."), ("sentence", "The old house. It fell.")):
            runs(mode, "the OLD house. it fell.", "change_case", target=every, to=to)
            equal(f"{mode}: {to}", p.texts(), [want])
    p.js("editor.undo()")
    equal("case is one step", p.texts(), ["the OLD house. it fell."])
    p.close()


# ------------------------------------------------------------------ text and instructions in one breath

def said(text):
    return {"text": text}


def heard(text, *calls):
    return {"heard": text, "calls": list(calls)}


def doubt(text, *calls):
    return {"text": text, "maybe": list(calls)}


def answer(*parts):
    return {"parts": list(parts), "calls": [], "warning": None}


LAST = call("delete", target=target("sentence", "last"))


def test_parts_alignment(open_page):
    p = open_page()

    def steps(parts, raw, text):
        return p.js("async ([a, b, c]) => (await import('/js/voice/parts.js')).steps(a, b, c, 'en')", [parts, raw, text])

    delete = heard("delete the last sentence", LAST)
    for name, parts, raw, text, want in (
            ("a mark goes with the word it hangs on", [said("he left period"), delete], "he left period delete the last sentence",
             "He left. Delete the last sentence.", ["He left.", [LAST]]),
            ("a new paragraph before an instruction stays", [said("one new paragraph"), delete], "one new paragraph delete the last sentence",
             "One\u2029Delete the last sentence.", ["One\u2029", [LAST]]),
            ("and after it", [delete, said("new paragraph then he left")], "delete the last sentence new paragraph then he left",
             "Delete the last sentence.\u2029Then he left.", [[LAST], "\u2029Then he left."]),
            ("an opening quote goes with what follows", [delete, said("begin quote no end quote")], "delete the last sentence begin quote no end quote",
             "Delete the last sentence. “No”", [[LAST], "“No”"]),
            ("a closing quote with what came before", [said("begin quote no end quote"), delete], "begin quote no end quote delete the last sentence",
             "“No” Delete the last sentence.", ["“No”", [LAST]]),
            ("a new line said last", [delete, said("new line")], "delete the last sentence new line", "Delete the last sentence\n", [[LAST], "\n"]),
            ("commas and a command word inside the instruction", [said("yes comma she did period"), heard("delete the last comma", LAST)],
             "yes comma she did period delete the last comma", "Yes, she did. Delete the last,", ["Yes, she did.", [LAST]])):
        got = steps(parts, raw, text)
        equal(name, [s.get("text", s.get("calls")) for s in got], want)
    got = p.js("async ([a, b]) => (await import('/js/voice/parts.js')).steps(a, b, b, 'ja')",
               [[heard("最後の文を消して。", LAST), said("「行こう」")], "最後の文を消して。「行こう」"])
    equal("a Japanese opening quote goes with what follows", [s.get("text", s.get("calls")) for s in got], [[LAST], "「行こう」"])
    equal("parts that are not what was sent are refused", steps([said("other words")], "he left", "He left."), None)
    equal("so are words that cannot be matched", steps([delete, said("x")], "delete the last sentence x", "Something else."), None)
    p.close()


def test_text_then_instruction(open_page):
    p = open_page()
    p.open("The house was old.")
    p.hear("He closed the door. Delete the last sentence.", answer(said("He closed the door."), heard("Delete the last sentence.", LAST)))
    equal("the sentence just said is the last one", p.texts(), ["The house was old."])
    equal("one card for the passage", [p.messages(), p.buttons()],
          [["“He closed the door. Delete the last sentence.” — Removed 1 sentence."], ["Undo", "Write it instead"]])
    p.js("editor.undo()")
    equal("the instruction is one Undo step of its own", p.texts(), ["The house was old. He closed the door."])
    p.js("editor.undo()")
    equal("the words another", p.texts(), ["The house was old."])

    p.open("The house was old.")
    p.hear("He left. Delete the last sentence.", answer(said("He left."), heard("Delete the last sentence.", LAST)))
    p.press("Undo")
    equal("Undo takes back the instruction, not the words", p.texts(), ["The house was old. He left."])
    p.press("Write it instead")
    equal("and everything can still be written as said, once", p.texts(), ["The house was old. He left. Delete the last sentence."])

    p.open("One.")
    p.hear("Two. Scratch the last one. Three.", answer(said("Two."), heard("Scratch the last one.", LAST), said("Three.")))
    equal("what follows is written after", p.texts(), ["One. Three."])
    p.press("Undo")
    equal("and stays when the instruction is undone", p.texts(), ["One. Two. Three."])
    p.press("Write it instead")
    equal("nothing is written twice", p.texts(), ["One. Two. Scratch the last one. Three."])

    p.open("Alpha.")
    both = answer(said("Beta."), heard("Remove that sentence.", LAST), said("Gamma."), heard("And that one.", LAST), said("Delta."))
    p.hear("Beta. Remove that sentence. Gamma. And that one. Delta.", both)
    equal("two instructions", p.texts(), ["Alpha. Delta."])
    p.press("Undo")
    equal("one at a time, the newest first", p.texts(), ["Alpha. Gamma. Delta."])
    p.press("Undo")
    equal("then the other", p.texts(), ["Alpha. Beta. Gamma. Delta."])
    equal("and no more", p.buttons(), ["Write it instead"])

    p.open("One.")
    p.hear("Two. Cut it.", answer(said("Two."), heard("Cut it.", LAST)))
    p.js("editor.insertDictated('Later.')")
    p.press("Undo")
    equal("Undo does not reach past later words", p.texts(), ["One. Later."])
    p.press("Write it instead")
    equal("and then only the instruction is added", p.texts(), ["One. Later. Cut it."])

    p.open("One.")
    p.hear("Two. Cut it.", answer(said("Two."), heard("Cut it.", LAST)))
    p.hear("", action="undo", raw="scratch that")
    equal("scratch that takes back the instruction", p.texts(), ["One. Two."])

    p.open("One.")
    p.hear("Delete omega. Three.", answer(heard("Delete omega.", call("delete", target=target("word", containing="omega"))), said("Three.")))
    equal("an instruction that fails loses no words", p.texts(), ["One. Three."])
    check("and says so", "Not done: No word with “omega”" in p.messages()[-1], p.messages())

    p.open("One.")
    p.hear("Delete, she said.", answer(said("Delete, she said.")))
    equal("only text", [p.texts(), p.messages()], [["One. Delete, she said."], []])
    p.hear("Delete it please.", {"parts": [said("something else")], "calls": [], "warning": None})
    equal("parts that do not fit are dictation", p.texts(), ["One. Delete, she said. Delete it please."])
    p.hear("Delete the last one.", answer(heard("Delete the last one.", LAST)))
    equal("parts that are one instruction", [p.texts(), p.buttons()], [["One. Delete, she said."], ["Undo", "Write it instead"]])

    p.open("One.")
    p.hear("", answer(said("He left period"), heard("delete the last word", call("delete", target=target("word", "last")))),
           raw="He left period delete the last word", text="He left. Delete the last word.")
    equal("spoken punctuation in a part comes out once", p.texts()[0].count(".."), 0)
    p.close()


def test_maybe(open_page):
    p = open_page()
    back = answer(doubt("Remove that previous sentence.", LAST))
    p.open("One. Two.")
    p.hear("Remove that previous sentence, said Ann.", answer(doubt("Remove that previous sentence, said Ann.", LAST)))
    equal("in doubt the words are written", p.texts(), ["One. Two. Remove that previous sentence, said Ann."])
    equal("and the instruction is offered in plain words", p.js("log.messages.at(-1).actions.map(a => a.label)"), ["Do it instead: Remove the last sentence"])
    p.press("Do it instead: Remove the last sentence")
    equal("the words are taken back and it is done", p.texts(), ["One."])
    p.press("Undo")
    equal("which can be undone", p.texts(), ["One. Two."])
    p.press("Write it instead")
    equal("or written after all", p.texts(), ["One. Two. Remove that previous sentence, said Ann."])

    p.open("One. Two.")
    p.hear("Remove that previous sentence.", back)
    p.hear("Yes, do it.")
    equal("yes, by voice", p.texts(), ["One."])

    p.open("One. Two.")
    p.hear("Remove that previous sentence.", back)
    p.hear("More.")
    check("the offer goes with the next passage", p.js("log.messages.find(m => m.actions.some(a => a.label.startsWith('Do it'))).closed"))
    p.hear("Yes, do it.")
    equal("and yes is then dictation", p.texts(), ["One. Two. Remove that previous sentence. More. Yes, do it."])

    p.open("One. Two.")
    p.hear("Remove that previous sentence.", back)
    p.js("editor.insertDictated('Typed.')")
    p.press("Do it instead: Remove the last sentence")
    equal("nothing is done on a changed page", p.texts(), ["One. Two. Remove that previous sentence. Typed."])

    p.open("One.")
    p.hear("Cut it. Two.", answer(doubt("Cut it.", LAST), said("Two.")))
    p.press("Do it instead: Remove the last sentence")
    equal("words said after the doubt stay", p.texts(), ["Two."])
    p.close()


def test_sure_and_meanwhile(open_page):
    p = open_page()
    p.open(*STORY)
    p.hear("VocalInk, delete the final bit.", answer(heard("delete the final bit.", LAST)))
    equal("the wake word asks to be sure", p.fake.asked[-1]["sure"], True)
    p.hear("Delete something now.")
    check("otherwise not", "sure" not in p.fake.asked[-1])
    p.hear("Delete the final bit.", [], instruction=True)
    equal("so does the instruction key", p.fake.asked[-1]["sure"], True)

    both = answer(said("Two."), heard("Delete it.", LAST))
    start = "(t) => { window.job = app.assistant.handle({docId: editor.current, lang: 'en', text: t, raw: t}); return 0 }"

    def thinking(change):
        p.open("One.")
        p.fake.hold.add("assistant")
        p.js(start, "Two. Delete it.")
        p.wait(lambda: p.fake.held)
        change()
        p.fake.hold.clear()
        p.fake.held.pop().fulfill(json=both)
        p.js("job")

    thinking(lambda: p.js("editor.replaceText({find: 'One', with: 'Uno'})"))
    equal("changed meanwhile: written, not carried out", p.texts(), ["Uno. Two."])
    p.press("Write it instead")
    equal("Write it instead adds only the instruction", p.texts(), ["Uno. Two. Delete it."])
    thinking(lambda: p.js("editor.replaceText({find: 'One', with: 'Uno'})"))
    p.press("Do it now")
    equal("or does it now", p.texts(), ["Uno."])

    thinking(lambda: p.open("Other."))
    equal("another document is left alone", p.texts(), ["Other."])
    first = p.js("app.docs.tabs.at(-2).id")
    equal("the words go where they were said", p.js("(id) => editor.blocks(id)[0].runs[0].text", first), "One. Two.")
    check("and the instruction is not carried out", "changed documents" in p.messages()[-1], p.messages())

    closed = []

    def close():
        closed.append(p.js("editor.current"))
        p.js("(id) => app.docs.close(id)", closed[0])

    thinking(close)
    equal("closed meanwhile: opened again for the words", p.js("(id) => editor.blocks(id)[0].runs[0].text", closed[0]), "One. Two.")
    p.close()


def test_when_to_ask(open_page):
    p = open_page()
    ask = lambda lang, text: p.js("([l, t]) => intent.worthAsking(l, t)", [lang, text])
    filler = "The evening was long and quiet. " * 8
    equal("plain long dictation is not asked about", ask("en", filler), False)
    equal("one sentence that could be an instruction is enough", ask("en", filler + "Delete the last sentence."), True)
    equal("so is the wake word", ask("en", filler + "VocalInk, tidy."), True)
    equal("a single endless sentence is not", ask("en", "delete " + "word " * 30), False)
    equal("without a phrase file every short sentence counts", [ask("pl", "Krótko."), ask("pl", filler), ask("pl", "słowo " * 30)], [True, True, False])
    p.close()


# ------------------------------------------------------------------ rewrites are shown first

def test_review(open_page):
    p = open_page()
    friendlier = [call("rewrite", target=target("paragraph", "first"), instruction="friendlier")]
    old = "Send me the file. Now."

    def ask(new="Please send me the file. Thanks."):
        p.open(old, "Rest.")
        p.fake.new_text.append(new)
        p.hear("Make this friendlier, please.", list(friendlier))

    shown = lambda: p.js("document.querySelector('.review') !== null")
    ask()
    equal("nothing is written before the choice", [p.texts(), shown()], [[old, "Rest."], True])
    equal("removed words are struck, new ones marked", [p.js("[...document.querySelectorAll('.review del')].map(e => e.textContent).join('|')"),
          "Please" in p.js("[...document.querySelectorAll('.review ins')].map(e => e.textContent).join('|')")], ["Send|Now", True])
    equal("the card", [p.messages()[-1], p.buttons()],
          ["“Make this friendlier, please.” — Have a look at the new wording: use it or keep the old.", ["Undo", "Write it instead"]])
    p.click(".review button:has-text('Use it')")
    equal("Use it", [p.texts(), shown()], [["Please send me the file. Thanks.", "Rest."], False])
    p.press("Undo")
    equal("is one Undo", p.texts(), [old, "Rest."])

    ask()
    p.hear("Keep the old.")
    equal("keep the old, by voice", [p.texts(), shown()], [[old, "Rest."], False])
    ask()
    p.hear("And another thing.")
    p.hear("Use it.")
    equal("use it, after more dictation", p.texts(), ["Please send me the file. Thanks.", "Rest. And another thing."])

    ask()
    p.fake.new_text.append("Could I have the file?")
    p.click(".review button:has-text('Try again')")
    p.wait("document.querySelector('.review-text').textContent.includes('Could')")
    equal("Try again writes nothing either", p.texts(), [old, "Rest."])
    p.click(".review button:has-text('Keep the old')")

    ask()
    here = p.js("editor.current")
    other = p.open("Else.")
    equal("not shown over another document", shown(), False)
    p.hear("Use it.")
    equal("where 'use it' is just words", p.texts(), ["Else. Use it."])
    p.js("(id) => app.docs.show(id)", here)
    equal("back again, still to be decided", [shown(), p.texts()[0]], [True, old])
    p.js("(id) => app.docs.close(id)", here)
    p.js("(id) => app.docs.open(id)", here)
    equal("closing decides nothing: the old text stays", [shown(), p.texts()[0]], [False, old])

    ask()
    p.js("editor.replaceText({find: 'Send', with: 'Hand'})")
    p.click(".review button:has-text('Use it')")
    equal("a changed passage is not replaced", p.texts()[0], "Hand me the file. Now.")
    check("and says why", "changed meanwhile" in p.messages()[-1], p.messages())

    ask()
    p.press("Write it instead")
    equal("Write it instead drops the offer", [shown(), p.texts()], [False, [old, "Rest. Make this friendlier, please."]])

    p.js("app.prefs.set('review', '0')")
    ask("Hi.")
    equal("switched off, it is done at once", [p.texts()[0], shown()], ["Hi.", False])

    long = lambda: p.js("async () => { const {diff} = await import('/js/core/diff.js'); const a = Array.from({length: 400}, (_, i) => `Line ${i} stays here.`).join(' '); "
                        "const b = a.replace('Line 7 stays', 'Line 7 goes'); const d = diff(a, b, 'en'); "
                        "return [d.filter(x => x.kind !== 'ins').map(x => x.text).join('') === a, d.filter(x => x.kind !== 'del').map(x => x.text).join('') === b, d.filter(x => x.kind === 'ins').map(x => x.text)] }")
    equal("long passages by sentences", long(), [True, True, ["Line 7 goes here. "]])
    p.close()


def test_places_survive(open_page):
    p = open_page()
    p.open()
    p.hear("First words here.")
    bold = lambda: [(r["text"], bool(r.get("b")), bool(r.get("i"))) for r in p.blocks()[0]["runs"]]
    p.hear("Please make it plain.", [call("format", target=target("dictated", "last"), mark="plain")])
    p.hear("VocalInk, give it more weight.", [call("format", target=target("dictated", "last"), mark="bold")])
    equal("after 'plain', 'that' is still the dictated words", bold(), [("First words here.", True, False)])
    p.hear("Please make it italic and plain again.", [call("format", target=target("dictated", "last"), mark="italic"),
                                                     call("format", target=target("dictated", "last"), mark="underline")])
    p.js("editor.undo()")
    equal("two instructions of one breath are one Undo step", bold(), [("First words here.", True, False)])
    p.hear("VocalInk, let it lean.", [call("format", target=target("dictated", "last"), mark="italic")])
    equal("and the words are still known", bold(), [("First words here.", True, True)])

    friendlier = [call("rewrite", target=target("paragraph", "final"), instruction="friendlier")]
    typed_above = "app.editor.edit((tr) => { tr.insertText('New ', 1) })"
    p.open("Top.", "Send me the file.")
    p.fake.new_text.append("Please send me the file.")
    p.fake.hold.add("write")
    p.fake.calls.append(list(friendlier))
    p.js("() => void (window.job = app.assistant.handle({docId: editor.current, lang: 'en', text: 'Friendlier', raw: 'Make this friendlier, please.'}))")
    p.wait(lambda: p.fake.held)
    p.js(typed_above)
    p.fake.hold.clear()
    p.fake.held.pop().fulfill(json={"text": p.fake.new_text.pop(0)})
    p.js("job")
    equal("typing elsewhere while it is written keeps the rewrite", p.js("document.querySelectorAll('.review').length"), 1)
    p.js(typed_above)
    p.click(".review button:has-text('Use it')")
    equal("and typing while it is looked at", p.texts(), ["New New Top.", "Please send me the file."])

    # A name it can be cancelled by, the next attempt, and what is too long.
    p.open("Send me the file.")
    p.fake.new_text.append("Please send it.")
    p.hear("Make this friendlier, please.", list(friendlier))
    check("asked under a name", p.fake.written[-1].get("job") and "attempt" not in p.fake.written[-1], p.fake.written[-1])
    for n in (2, 3):
        p.fake.new_text.append(f"Attempt {n}.")
        p.click(".review button:has-text('Try again')")
        p.wait(f"document.querySelector('.review-text').textContent.includes('{n}')")
        equal("Try again says which attempt", p.fake.written[-1]["attempt"], n)
    p.fake.hold.add("write")
    p.click(".review button:has-text('Try again')")
    p.wait(lambda: p.fake.held)
    p.fake.held.pop().fulfill(status=400, json={"error": "stopped", "code": "cancelled"})
    p.wait("!document.querySelector('.review button.primary').disabled")
    equal("cancelled elsewhere is no error", [m for m in p.messages() if "stopped" in m], [])
    p.click(".review button:has-text('Keep the old')")

    p.open("Send me the file.")
    p.fake.calls.append(list(friendlier))
    p.js("() => void (window.job = app.assistant.handle({docId: editor.current, lang: 'en', text: 'Friendlier', raw: 'Make this friendlier, please.'}))")
    p.fake.new_text.append("never")
    p.wait(lambda: p.fake.held)
    p.press("Cancel")
    p.js("job")
    equal("the server is told which", p.fake.cancelled, [("DELETE", p.fake.written[-1]["job"])])
    equal("Cancel changes nothing and is no error", [p.texts(), p.js("log.messages.filter(m => m.kind === 'error').length"), "Cancelled" in p.messages()[-1]],
          [["Send me the file."], 0, True])
    p.fake.hold.clear()
    p.fake.held.clear()
    p.fake.new_text[:] = [{"error": "context", "code": "too_long"}]
    p.hear("Make this friendlier, please.", list(friendlier))
    check("too long is said plainly", "too much text" in p.messages()[-1], p.messages()[-1])
    p.close()


def test_right_to_left_by_voice(open_page):
    p = open_page()
    p.js("app.prefs.set('review', '0')")
    p.open("مرحبا بكم.", lang="ar")
    for to, want in (("left", "left"), ("right", None)):
        p.hear(f"Please align it {to}.", [call("align", target=target("paragraph", "first"), to=to)])
        equal(f"align {to} in Arabic", p.blocks()[0].get("align"), want)
    p.js("app.prefs.set('review', '1')")
    p.fake.new_text.append("أهلا بكم.")
    p.hear("Please rewrite it.", [call("rewrite", target=target("paragraph", "first"), instruction="warmer")])
    equal("a rewrite in Arabic is shown from the right", p.js("(() => { const e = document.querySelector('.review-text'); return [getComputedStyle(e).direction, e.lang] })()"),
          ["rtl", "ar"])
    p.close()


def test_assistant_in_use(open_page):
    p = open_page()
    used = """async () => (await import('/js/core/engines.js')).assistantInUse(app)"""
    p.js("""() => { app.engines.assistant = [{id: 'first', downloaded: true}, {id: 'best', downloaded: true}];
        app.engines.recommended.assistant = 'best' }""")
    equal("two downloaded, none chosen: the recommended one", [p.js(used), p.js("app.assistant.model")], ["best", "best"])
    p.js("app.prefs.set('assistant', 'first')")
    equal("the chosen one", p.js(used), "first")
    p.close()


def test_rewrite_keeps_looks(open_page):
    p = open_page()
    link = {"text": "our page", "link": "https://example.com/"}
    p.open(block({"text": "The plan"}, style="h1"), block({"text": "Read "}, link, {"text": " and "}, {"text": "sign", "b": True}, {"text": " it."}),
           {**block({"text": "Milk"}), "list": {"kind": "bullet", "level": 0}}, "Rest.")
    before = p.blocks()
    p.js("app.prefs.set('review', '0')")
    p.fake.new_text.append("A plan\n\nPlease read our page and sign it today.\n\nOat milk")
    p.hear("Please change all of that", [call("rewrite", target=target("paragraph", "first", count=3), instruction="improve")])
    got = p.blocks()
    equal("each paragraph keeps its style", [[b["style"], (b.get("list") or {}).get("kind")] for b in got],
          [["h1", None], ["p", None], ["p", "bullet"], ["p", None]])
    marked = [r for r in got[1]["runs"] if len(r) > 1]
    equal("links and bold stay on the words that survive", marked, [link, {"text": "sign", "b": True}])
    p.press("Undo")
    equal("one Undo", p.blocks(), before)
    p.close()


# A rewrite or new text among other words, and what its cards take back.
def test_rewrite_among_words(open_page):
    p = open_page()
    shorter = call("rewrite", target=target("paragraph", "first"), instruction="shorter")
    p.open("Long old words.")
    p.fake.new_text.append("Short.")
    p.hear("Before. Make the first paragraph shorter.", answer(said("Before."), heard("Make the first paragraph shorter.", shorter)))
    p.js("editor.select({from: 1})")
    p.click(".review button:has-text('Use it')")
    equal("used", p.texts(), ["Short."])
    equal("the cursor is not moved onto the new wording", [p.js("editor.textAround(50).before"), p.js("editor.textAround(50).selection")], ["", ""])
    left = p.js("log.messages.filter(m => !m.closed && m.actions.some(a => a.label === 'Undo')).map(m => m.text)")
    equal("the card of the whole passage went with its offer", left, ["“Make the first paragraph shorter.” — Rewrote the passage."])
    p.press("Write it instead")
    equal("the rewrite's card writes its instruction, not the whole passage again",
          " ".join(p.texts()).count("Before."), 1)
    check("the instruction is there", "Make the first paragraph shorter." in " ".join(p.texts()), p.texts())

    p.open("Start. End.")
    p.js("editor.select({from: 7})")
    p.fake.new_text.append("A poem.")
    both = answer(said("Words."), heard("Write a poem.", call("compose", instruction="a poem")))
    p.hear("Words. Write a poem.", both)
    p.press("Undo")
    equal("words and new text taken back in turn", p.texts(), ["Start. Words. End."])
    equal("the cursor stays where the words ended", p.js("editor.textAround(50).before"), "Start. Words.")

    p.open("Start.")
    p.fake.new_text.append("A poem.")
    p.hear("Words. Write a poem.", both)
    p.press("Write it instead")
    equal("Write it instead after both", p.texts(), ["Start. Words. Write a poem."])

    # Typed while the model wrote: taken back all or nothing.
    p.open("One.")
    p.fake.hold.add("write")
    p.fake.new_text.append("Poem.")
    p.fake.calls.append(both)
    p.js("() => { window.job = app.assistant.handle({docId: editor.current, lang: 'en', text: 'Words. Write a poem.', raw: 'Words. Write a poem.'}); return 0 }")
    p.wait(lambda: p.fake.held)
    p.js("editor.insertDictated('Typed.')")
    p.fake.hold.clear()
    p.fake.held.pop().fulfill(json={"text": "Poem."})
    p.js("job")
    there = p.texts()
    p.press("Write it instead")
    check("no word typed meanwhile is lost", "Typed." in p.texts()[0] and p.texts()[0].startswith(there[0]), [there, p.texts()])
    p.close()


def test_without_parts(open_page):
    p = open_page()
    calls = lambda: {"calls": [LAST], "warning": None}
    p.open("One. Two.")
    long = "The sea was grey. Delete the last sentence, he wrote. Then he slept."
    p.hear(long, calls())
    equal("a longer passage without parts is written", p.texts(), ["One. Two. " + long])
    equal("and the instruction offered", p.js("log.messages.at(-1).actions.map(a => a.label)"), ["Do it instead: Remove the last sentence"])
    p.open("One. Two.")
    p.hear("Delete that sentence for me, would you.", calls())
    equal("one sentence is carried out", p.texts(), ["One."])
    p.close()


def test_offers_that_must_not_lose(open_page):
    p = open_page()
    gone = call("delete", target=target("word", containing="omega"))
    p.open("One.")
    p.hear("Cut omega. Two.", answer(doubt("Cut omega.", gone), said("Two.")))
    p.js("log.messages.at(-1).actions[0].run()")
    p.wait("log.messages.some(m => m.text.includes('Not done'))")
    equal("an offer that fails gives its words back", p.texts(), ["One. Cut omega. Two."])

    back = answer(doubt("Remove that previous sentence.", LAST))
    p.open("One. Two.")
    p.hear("Remove that previous sentence.", back)
    p.js("editor.insertDictated('“He said')")
    p.hear("Yes, do it.")
    equal("yes inside a quotation is story", p.texts(), ["One. Two. Remove that previous sentence. “He said yes, do it."])
    p.open("One. Two.")
    p.hear("Remove that previous sentence.", back)
    p.js("editor.insertDictated('Typed.')")
    p.hear("Yes, do it.")
    equal("a yes that is refused is written", p.texts(), ["One. Two. Remove that previous sentence. Typed. Yes, do it."])

    # The text changed while the model thought: nothing that followed may be hit.
    p.open("One.")
    p.fake.hold.add("assistant")
    p.js("() => { window.job = app.assistant.handle({docId: editor.current, lang: 'en', text: 'Delete the last sentence. He ran.', raw: 'Delete the last sentence. He ran.'}); return 0 }")
    p.wait(lambda: p.fake.held)
    p.js("editor.replaceText({find: 'One', with: 'Uno'})")
    p.fake.hold.clear()
    p.fake.held.pop().fulfill(json=answer(heard("Delete the last sentence.", LAST), said("He ran.")))
    p.js("job")
    equal("no Do it now when words followed", [p.texts(), "Do it now" in p.buttons()], [["Uno. He ran."], False])
    p.close()


@chromium_only(NO_MICROPHONE)
def test_cards_wait_their_turn(open_page):
    p = open_page()
    p.open("One.")
    p.fake.hold.add("assistant")
    p.js("() => { window.job = app.assistant.handle({docId: editor.current, lang: 'en', text: 'Delete it.', raw: 'Delete it.'}); return 0 }")
    p.wait(lambda: p.fake.held)
    p.js("editor.replaceText({find: 'One', with: 'Uno'})")
    p.fake.hold.clear()
    p.fake.held.pop().fulfill(json=answer(heard("Delete it.", LAST)))
    p.js("job")
    # A passage is on its way when the button is pressed: it is written first.
    p.fake.hold.add("transcribe")
    speak_until(p, 1)
    p.js("app.dictation.stop()")
    p.js("() => { window.pressed = log.messages.at(-1).actions.find(a => a.label === 'Do it now').run(); return 0 }")
    p.wait_for_timeout(300)
    equal("the button waits for the words on their way", p.texts(), ["Uno."])
    p.fake.hold.clear()
    p.fake.answer(p.fake.held.pop(0), "Newer words.")
    p.js("pressed")
    equal("and Do it now leaves a page that changed since its card", p.texts(), ["Uno. Newer words."])
    check("saying why", "changed since" in p.messages()[-1], p.messages())
    p.close()


def test_a_noise_keeps_the_offer(open_page):
    p = open_page()
    p.open("One. Two.")
    p.hear("Remove that previous sentence.", answer(doubt("Remove that previous sentence.", LAST)))
    p.hear("")
    p.hear(".")
    p.hear("Yes, do it.")
    equal("a cough does not take the offer away", p.texts()[0].startswith("One. Two. Remove"), False)
    p.close()


def test_spoken_punctuation_alone(open_page):
    p = open_page()
    p.open("The night was long.")
    p.fake.calls.append(answer(heard("new paragraph", call("new_document"))))
    p.hear("\u2029", raw="new paragraph")
    equal("no model is asked what its words mean", len(p.fake.calls), 1)
    p.fake.calls.clear()
    p.hear("The morning was cold.", raw="the morning was cold")
    equal("the break is written", p.texts(), ["The night was long.", "The morning was cold."])
    p.close()


def test_every_doubt_is_offered(open_page):
    p = open_page()
    first = call("delete", target=target("word", containing="Two"))
    p.open("One.")
    p.hear("Cut Two. Cut it.", answer(doubt("Cut Two.", first), doubt("Cut it.", LAST)))
    offers = lambda: p.js("log.messages.filter(m => !m.closed && m.actions.some(a => a.label.startsWith('Do it'))).map(m => m.text)")
    equal("the first of two doubts is offered first", offers(), ["“Cut Two.” was written."])
    p.press(p.js("log.messages.at(-1).actions[0].label"))
    equal("and the second after it", offers(), ["“Cut it.” was written."])
    p.close()


def test_offer_after_a_new_document(open_page):
    p = open_page()
    add = call("insert_text", text="Done.")
    both = answer(heard("Start a new one.", call("new_document")), doubt("Add the word.", add))
    for how in ("button", "voice"):
        p.open("One.")
        p.hear("Start a new one. Add the word.", both)
        new = p.js("editor.current")
        if how == "button":
            p.press(p.js("log.messages.findLast(m => m.actions[0]?.label.startsWith('Do it')).actions[0].label"))
        else:
            p.hear("Yes, do it.")
        equal(f"after “new document”, by {how}, it is done there", [p.js("editor.current") == new, p.texts()], [True, ["Done."]])
    p.close()


@chromium_only(NO_MICROPHONE)
def test_passages_are_sent_as_cut(open_page):
    p = open_page()
    p.open()
    p.fake.hold.add("assistant")
    p.fake.replies = [{"text": "Delete the “last", "recording": 1}, {"text": "Second passage.", "recording": 2}]
    p.js("app.dictation.start()")
    # Stored by the server while the model still thinks about the first.
    p.wait(lambda: p.fake.held and len(p.fake.queries) >= 2, timeout=30)
    equal("an open quotation of the passage before is known", [q["quote"] for q in p.fake.queries[:2]], ["0", "1"])
    equal("nothing is written out of turn", p.texts(), [""])
    p.js("editor.insertDictated('Typed meanwhile.')")
    equal("and no recording of theirs is called done", p.js("log.done"), [])
    p.js("editor.undoDictated()")
    p.js("app.dictation.stop()")
    p.fake.hold.clear()
    p.fake.held.pop().fulfill(json={"calls": [], "warning": None})
    check("all written", p.js("app.dictation.finished()"))
    check("in the order spoken", p.texts()[0].lower().startswith("delete the “last second passage."), p.texts())
    equal("now both recordings are", p.js("log.done"), [1, 2])
    p.close()


def test_japanese_has_no_spaces(open_page):
    p = open_page()
    p.open(lang="en")
    for words in ("彼は帰った。", "雨が降った。", "「行こう」", "と言った、", "それから。"):
        p.js("(w) => editor.insertDictated(w)", words)
    equal("no space after full-width punctuation", p.texts(), ["彼は帰った。雨が降った。「行こう」と言った、それから。"])
    p.close()


# ------------------------------------------------------------------ the user's own commands

def test_own_commands(open_page):
    p = open_page()
    own = [{"say": "My sign-off", "write": "Kind regards,\nAyşe\n\nAuthor"}, {"say": "standard clause", "write": "Clause."}]
    p.js("(l) => app.settings.phrases = l", own)
    p.open("Dear reader.")
    p.hear("my sign-off.")
    equal("a passage of its own", p.blocks()[0]["runs"][0]["text"], "Dear reader. Kind regards,\nAyşe")
    equal("an empty line starts a paragraph", p.texts()[1], "Author")
    equal("no model is asked", p.fake.asked, [])
    equal("with a card", p.buttons(), ["Undo", "Write it instead"])
    p.press("Undo")
    equal("one Undo", p.texts(), ["Dear reader."])

    p.open("A.")
    p.hear("First this. Standard clause! Then that.")
    equal("a sentence of its own", p.texts(), ["A. First this. Clause. Then that."])
    p.press("Write it instead")
    equal("or the words as said", p.texts(), ["A. First this. Standard clause! Then that."])
    p.open("A.")
    p.hear("I read the standard clause twice.")
    equal("not within a sentence", p.texts(), ["A. I read the standard clause twice."])
    p.open("A.", lang="pl")
    p.hear("STANDARD CLAUSE")
    equal("in every language", p.texts(), ["A. Clause."])
    p.js("app.engines.assistant = []")
    p.open("A.")
    p.hear("VocalInk, standard clause.")
    equal("without a model, and after the wake word", p.texts(), ["A. Clause."])
    p.js("app.prefs.set('instructions', '0')")
    p.open("A.")
    p.hear("Standard clause.")
    equal("off with instructions by voice", p.texts(), ["A. Standard clause."])
    p.close()


# ------------------------------------------------------------------ the microphone

def states(p):
    return p.js("log.events.filter(e => e[0] === 'dictation').map(e => e[1])")


def test_pauses(open_page):
    """A pause is not the end of a sentence."""
    p = open_page()

    def said(*passages, start="", lang="en", **how):
        p.open(start, lang=lang)
        for words in passages:
            p.hear(words, **how)
        return p.texts()

    # Without a model: only on plain evidence.
    equal("no sentence ends after 'the'", said("She walked to the.", "Old harbour at dawn."), ["She walked to the old harbour at dawn."])
    equal("nor when speech goes on in small letters", said("She walked slowly.", "and never looked back."), ["She walked slowly and never looked back."])
    equal("in doubt the stop stays", said("She walked slowly.", "The harbour was empty."), ["She walked slowly. The harbour was empty."])
    equal("I stays large", said("He said that.", "I was wrong because.", "I'm old."), ["He said that. I was wrong because I'm old."])
    equal("German nouns stay large", said("Er kam aus dem.", "Haus am See.", lang="de"), ["Er kam aus dem Haus am See."])
    equal("other German words do not", said("Er blieb, weil.", "Er müde war.", lang="de"), ["Er blieb, weil er müde war."])
    equal("Turkish letters", said("Sonra bir.", "Işık yandı.", lang="tr"), ["Sonra bir ışık yandı."])
    equal("what may be a name keeps its capital", said("We waited for hours because.", "Ann was late."), ["We waited for hours because Ann was late."])
    equal("an apostrophe is only one", said("We waited for hours because.", "Don't ask me."), ["We waited for hours because don't ask me."])
    equal("a small word does not", said("We waited for hours because.", "She was late."), ["We waited for hours because she was late."])
    equal("words that can end a sentence", said("Come with me and stay for a while.", "Ann is here."), ["Come with me and stay for a while. Ann is here."])
    equal("the period of a short form stays", said("She went to see Dr.", "And then home."), ["She went to see Dr. And then home."])
    equal("nor does a word the text has in small letters", said("The harbour was empty because.", "Harbour lights cost money."), ["The harbour was empty because harbour lights cost money."])
    p.open(block("She walked to the\n"))
    p.js("editor.select({from: 19})")
    p.hear("Old harbour.")
    equal("a new line begins anew", p.texts(), ["She walked to the\nOld harbour."])
    equal("a question stays one", said("Did she go to the?", "Harbour at dawn."), ["Did she go to the? Harbour at dawn."])
    p.open("")
    p.hear("She walked to the.", raw="She walked to the period.")
    p.hear("Harbour at dawn.")
    equal("a stop said aloud stays", p.texts(), ["She walked to the. Harbour at dawn."])
    p.open("She walked to the.")
    p.hear("Harbour at dawn.")
    equal("a stop that was typed stays", p.texts(), ["She walked to the. Harbour at dawn."])
    p.open("")
    p.hear("She walked to the.")
    p.hear("")
    p.hear("Harbour at dawn.")
    equal("a cough in between changes nothing", p.texts(), ["She walked to the harbour at dawn."])
    p.js("editor.undoDictated()")
    equal("taken back, the stop is there again", p.texts(), ["She walked to the."])
    p.js("app.prefs.set('join', '0')")
    equal("switched off", said("She walked to the.", "Old harbour."), ["She walked to the. Old harbour."])
    p.js("app.prefs.set('join', '1')")
    check("no model was asked before it was loaded", not p.fake.paused, p.fake.paused)

    # With one, which hears both sides.
    p.js("app.assistant.join.ready(true)")
    p.fake.joins = [", when the bell rang."]
    equal("a comma where one belongs", said("She walked slowly.", "When the bell rang."), ["She walked slowly, when the bell rang."])
    equal("what is asked", p.fake.paused[-1]["before"], "She walked slowly")
    equal("the ways to go on", p.fake.paused[-1]["options"], [". When the bell rang.", ", when the bell rang.", " when the bell rang.", ", When the bell rang.", " When the bell rang."])
    p.fake.joins = [" Ann at the gate."]
    equal("a name stays large", said("She met.", "Ann at the gate."), ["She met Ann at the gate."])
    p.fake.joins = [0]
    equal("the model is asked first, the rules only without it", said("She walked to the.", "Old harbour."), ["She walked to the. Old harbour."])
    equal("a new sentence", said("She walked slowly.", "The harbour was empty."), ["She walked slowly. The harbour was empty."])
    count = len(p.fake.paused)
    p.open("One.")
    p.hear("Two.")
    equal("nothing to ask after typed words", (p.texts(), len(p.fake.paused)), (["One. Two."], count))

    # Typed on while the model thinks: its answer is about another place.
    p.open("")
    p.hear("She walked slowly.")
    p.fake.hold.add("join")
    p.js("() => { window.late = app.assistant.handle({docId: editor.current, lang: 'en', text: 'When it rang.', raw: 'When it rang.', action: null, warning: null}); }")
    p.wait(lambda: p.fake.held)
    p.keyboard.type(" Yes.")
    p.fake.held.pop().fulfill(json={"scores": [-9, 0, -9, -9, -9]})
    p.js("late")
    equal("typing goes first", p.texts(), ["She walked slowly. Yes. When it rang."])
    # It never answers: the words come all the same.
    p.open("")
    p.hear("She walked slowly.")
    p.hear("When it rang.")
    equal("too slow, so as it was heard", p.texts(), ["She walked slowly. When it rang."])
    check("and the question is cancelled", p.fake.cancelled and p.fake.cancelled[-1][1].startswith("join"), p.fake.cancelled)
    p.fake.hold.clear()
    p.fake.held.clear()
    p.close()


def test_selection_replaced(open_page):
    """What was selected when somebody began to speak is what the words replace."""
    p = open_page()

    def over(text, start, end, words, lang="en"):
        p.open(text, lang=lang)
        p.js("([a, b]) => editor.select({from: 1 + a, to: 1 + b})", [start, end])
        p.js("(p) => app.assistant.handle({docId: editor.current, lang: app.lang, action: null, warning: null, over: editor.selected(), ...p})", {"text": words, "raw": words})
        return p.texts()

    line = "The old man sat by the fire."
    equal("in the middle of a sentence", over(line, 4, 11, "Young woman."), ["The young woman sat by the fire."])
    p.js("editor.undoDictated()")
    equal("one step brings the words back", p.texts(), [line])
    equal("and they are selected again", p.js("editor.selected() && [editor.selected().from, editor.selected().to]"), [5, 12])
    equal("before a full stop there is one", over(line, 16, 27, "In the kitchen."), ["The old man sat in the kitchen."])
    equal("a whole sentence", over(line, 0, len(line), "Nobody was there."), ["Nobody was there."])
    equal("a name for a name", over("Yesterday Ann came home.", 10, 13, "Peter."), ["Yesterday Peter came home."])
    p.keyboard.press("ControlOrMeta+z")
    equal("undo does the same", p.texts(), ["Yesterday Ann came home."])

    p.open(block("He was ", {"text": "very", "b": True}, " tired."))
    p.js("editor.select({from: 8, to: 12})")
    p.js("app.assistant.handle({docId: editor.current, lang: 'en', text: 'So.', raw: 'So.', action: null, warning: null, over: editor.selected()})")
    equal("new words look like the old", [(r["text"], bool(r.get("b"))) for r in p.blocks()[0]["runs"]], [("He was ", False), ("so", True), (" tired.", False)])

    p.open("One two three.")
    p.js("editor.select({from: 5, to: 8})")
    p.js("""async () => { const over = editor.selected(); editor.select({from: 9, to: 14});
        await app.assistant.handle({docId: editor.current, lang: 'en', text: 'Four', raw: 'Four', action: null, warning: null, over}); }""")
    check("what is selected only later is not replaced", "two" in p.texts()[0] and "three" in p.texts()[0], p.texts())

    long = " ".join(f"word{i}" for i in range(40)) + "."
    p.open(long)
    p.js("editor.select({from: 1, to: %d})" % (len(long) + 1))
    p.js("app.assistant.handle({docId: editor.current, lang: 'en', text: 'Gone.', raw: 'Gone.', action: null, warning: null, over: editor.selected()})")
    check("many words do not go in silence", any("40 selected words were replaced" in m for m in p.messages()), p.messages())
    p.press("Undo")
    equal("and come back", p.texts(), [long])
    p.close()


@chromium_only(NO_MICROPHONE)
def test_selection_by_microphone(open_page):
    p = open_page()
    p.open("The old man sat.")
    p.js("editor.select({from: 5, to: 12})")
    p.fake.replies = ["Young girl.", "Then she left."]
    p.js("app.dictation.toggle()")
    p.wait("editor.blocks()[0].runs.map(r => r.text).join('').includes('young girl')")
    p.js("app.dictation.toggle()")
    check("the first passage replaces, the next goes on", p.texts()[0].startswith("The young girl") and "old man" not in p.texts()[0], p.texts())
    p.close()


@chromium_only(NO_MICROPHONE)
def test_dictation(open_page):
    p = open_page()
    p.open()
    p.fake.replies = ["From the microphone."]
    p.js("app.dictation.start()")
    p.wait("app.dictation.on")
    p.wait("editor.blocks()[0].runs.length > 0")
    equal("a passage cut at the pause is written", p.texts()[0].startswith("From the microphone."), True)
    q = p.fake.queries[0]
    equal("what goes with it", [q["engine"], q["model"], q["lang"], q["commands"], q["smart"], q["quote"], q["doc"] == p.js("editor.current")],
          ["local", "speech", "en", "1", "helper", "0", True])
    wave = p.fake.audio
    equal("WAV at 16 kHz", [wave[:4], int.from_bytes(wave[24:28], "little")], [b"RIFF", 16000])
    told = states(p)
    check("level, state and what was heard are told", any(s.get("level", 0) > 0 for s in told)
          and any(s.get("state") == "listening" for s in told) and any(s.get("heard") == "From the microphone." for s in told), told[:3])
    equal("the assistant is got ready", [p.fake.prepared[0]["model"], len(p.fake.prepared[0]["tools"])], ["helper", len(KEYED) + 1])
    p.js("app.dictation.stop()")
    check("stopping leaves nothing behind", p.js("app.dictation.finished()") and not p.js("app.dictation.busy"))
    p.js("app.prefs.set('engine', 'cloud')")
    p.fake.replies = ["From afar."]
    n = len(p.fake.queries)
    p.js("app.dictation.start()")
    p.wait(lambda: len(p.fake.queries) > n)
    p.js("app.dictation.stop()")
    p.js("app.dictation.finished()")
    equal("the cloud engine goes through the network's door", [p.fake.queries[-1]["engine"], p.fake.queries[-1]["once"], p.js("log.network[0][0]")],
          ["cloud", "1", "speech.example"])
    check("and says who hears it, and what", all(w in p.js("log.network[0][1]") for w in ("speech.example", "list of names")))
    p.close()


def speak_until(p, held):
    """Starts dictating and waits for this many passages to be on their way."""
    p.js("app.dictation.start()")
    p.wait("app.dictation.on")
    p.wait(lambda: len(p.fake.held) >= held, timeout=30)


@chromium_only(NO_MICROPHONE)
def test_order_and_switching(open_page):
    p = open_page()
    b = p.open(title="B")
    a = p.open(title="A")
    p.fake.hold.add("assistant")
    p.fake.replies = ["Delete the last thing", "Second passage.", "Third."]
    p.js("app.dictation.start()")
    p.wait(lambda: p.fake.held, timeout=30)
    p.wait(lambda: len(p.fake.queries) > 1, timeout=30)  # another is spoken while the model thinks
    equal("later passages are not written while the model thinks", p.texts(), [""])
    p.js("app.dictation.stop()")
    p.fake.hold.clear()
    p.fake.held.pop().fulfill(json={"calls": [], "warning": None})
    check("all written", p.js("app.dictation.finished()"))
    text = p.texts()[0]
    check("in the order they were spoken", text.lower().startswith("delete the last thing second passage."), text)

    # A passage spoken in one document arrives when another is shown.
    p.open(title="C")
    c = p.js("editor.current")
    p.fake.hold.add("transcribe")
    speak_until(p, 1)
    p.js("(id) => app.docs.show(id)", b)
    p.js("app.dictation.stop()")
    p.fake.hold.clear()
    while p.fake.held:
        p.fake.answer(p.fake.held.pop(0), "Spoken into C.")
    p.js("app.dictation.finished()")
    equal("goes to the document it was spoken in", [p.js("(id) => editor.blocks(id)[0].runs.map(r => r.text).join('')", c)[:14], p.js("editor.current")], ["Spoken into C.", b])
    equal("and not to the one shown", p.texts(), [""])

    # Closed meanwhile: opened again rather than losing words.
    d = p.open(title="D")
    p.fake.hold.add("transcribe")
    speak_until(p, 1)
    p.js("app.dictation.stop()")
    p.js("(id) => app.docs.close(id)", d)
    p.fake.hold.clear()
    shown = p.js("editor.current")
    p.fake.answer(p.fake.held.pop(0), "Kept.")
    p.js("app.dictation.finished()")
    equal("a closed document gets its words", [p.js("(id) => editor.blocks(id)[0].runs[0].text", d), p.js("editor.current")], ["Kept.", shown])

    p.open(title="E")
    p.fake.hold.add("transcribe")
    speak_until(p, 1)
    p.js("app.dictation.stop()")
    p.fake.hold.clear()
    p.js("window.job = app.dictation.finished(); 0")
    p.fake.answer(p.fake.held.pop(0), 500)
    equal("a passage that cannot be written is told", p.js("job"), False)
    check("with where it is", any("Recordings not written down" in m for m in p.messages()), p.messages())
    p.close()


@chromium_only(NO_MICROPHONE)
def test_instruction_key(open_page):
    p = open_page()
    p.open(*STORY)
    p.fake.hold.add("transcribe")
    p.js("app.run('toggle_dictation', {instruction: true})")
    p.wait("app.dictation.on")
    p.wait_for_timeout(1500)
    p.js("app.run('toggle_dictation', {instruction: false})")
    p.wait("!app.dictation.on")
    p.wait(lambda: p.fake.held)
    p.fake.hold.clear()
    p.fake.answer(p.fake.held.pop(0), "Words said with the key held.")
    p.js("app.dictation.finished()")
    equal("what is said with the key held is never written", p.texts(), STORY)
    equal("but understood", p.fake.asked[-1]["utterance"], "Words said with the key held.")
    p.close()


# ------------------------------------------------------------------ reading

@chromium_only(NO_MICROPHONE)
def test_reading(open_page):
    p = open_page()
    p.open(*STORY)
    p.js("app.prefs.set('rate', '1.4'); app.prefs.set('voice.en', 'Ada')")
    p.js("editor.select({from: 16})")
    p.js("app.reading.start('here')")
    p.wait("document.querySelector('.vi-hl-reading')")
    equal("starts with the sentence at the cursor, highlighted", p.inner_text(".vi-hl-reading"), "Two is here.")
    p.wait(lambda: len(p.fake.spoken) >= 2)
    equal("voice, speed and the next one fetched", [p.fake.spoken[0], p.fake.spoken[1]["text"]],
          [{"text": "Two is here.", "lang": "en", "voice": "Ada", "rate": 1.4}, "Three is here."])
    p.js("app.reading.pause()")
    equal("pause", p.js("log.events.filter(e => e[0] === 'reading').at(-1)[1]"), {"on": True, "paused": True})
    p.js("app.reading.skip(1)")
    p.wait("document.querySelector('.vi-hl-reading')?.textContent === 'Three is here.'")
    p.js("app.reading.skip(-1)")
    p.wait("document.querySelector('.vi-hl-reading')?.textContent === 'Two is here.'")
    check("skip both ways", True)
    p.js("app.reading.stop()")
    equal("stop leaves the cursor there, and no highlight", [p.js("editor.textAround(50).after")[:12], p.js("document.querySelectorAll('.vi-hl-reading').length")],
          ["Two is here.", 0])
    p.fake.spoken.clear()
    p.js("app.reading.start(editor.resolve({unit: 'paragraph', which: 'final'}))")
    p.wait("!app.reading.on")
    equal("ranges are read, and only they", [s["text"] for s in p.fake.spoken], ["Alpha came.", "Beta went."])
    p.js("app.run('read_aloud', {scope: 'sentence'})")
    p.wait("!app.reading.on")
    p.js("app.run('read_faster')")
    equal("faster", p.js("app.prefs.get('rate')"), "1.5")

    # Reading must not be written down by the dictation that is on.
    p.js("app.dictation.start()")
    p.wait("app.dictation.on")
    p.js("app.dictation.pause(); app.dictation.resume()")
    p.js("editor.select({from: 1}); app.reading.start('here')")
    p.js("app.dictation.finished()")
    n = len(p.fake.queries)
    p.wait_for_timeout(3500)
    equal("nothing is heard while reading", [len(p.fake.queries), p.js("app.dictation.on")], [n, True])
    p.js("app.reading.pause()")
    p.wait(lambda: len(p.fake.queries) > n)
    check("a pause gives the microphone back", True)
    p.js("app.reading.pause()")
    p.wait_for_timeout(500)
    p.js("app.dictation.finished()")
    n = len(p.fake.queries)
    p.wait_for_timeout(3000)
    equal("and resuming holds it again", len(p.fake.queries), n)
    p.js("app.run('toggle_dictation', {instruction: true})")
    equal("the instruction key stops the reading", p.js("app.reading.on"), False)
    p.js("app.run('toggle_dictation', {instruction: false})")
    p.js("app.reading.start('here')")
    n = len(p.fake.queries)
    p.js("app.reading.stop()")
    p.wait(lambda: len(p.fake.queries) > n)
    check("and dictation goes on after", True)
    p.js("app.dictation.stop()")
    p.close()


def main():
    if not BINARY.exists():
        raise SystemExit(f"FAIL build first: {BINARY} is missing")
    write = "--write-tools" in sys.argv
    names = [a for a in sys.argv[1:] if "/" not in a and not a.startswith("-")]
    assert all("test_" + n in globals() for n in names), f"no such test among {names}"
    tests = [f for n, f in globals().items() if n.startswith("test_") and (not names or n[5:] in names)]
    # "2/3": the second of three equal parts, so that parts can run side by side.
    for part in [a for a in sys.argv[1:] if "/" in a]:
        i, n = map(int, part.split("/"))
        tests = tests[i - 1::n]
    tmp = Path(tempfile.mkdtemp(prefix="vocalink-voice-"))
    server, port = start_server(tmp)
    key = (tmp / "data" / "session").read_text()
    try:
        (tmp / "mic.wav").write_bytes(speech_like())
        with sync_playwright() as pw:
            browser = launch(pw, microphone=tmp / "mic.wav")
            if write:
                page = Page(browser, f"{address(port)}/?k={key}")
                TOOLS.write_text(json.dumps(page.js("actions.tools(app)"), ensure_ascii=False, indent=1) + "\n", encoding="utf-8")
                OTHERS_FILE.write_text(json.dumps(page.js("actions.others(app)"), ensure_ascii=False, indent=1) + "\n", encoding="utf-8")
                print("wrote", TOOLS, OTHERS_FILE)
                tests = []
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
