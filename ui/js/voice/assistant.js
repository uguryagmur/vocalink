// Decides what a spoken passage is: words to write, or an instruction to carry
// out. Instructions run as one unit that can be undone.

import { byId, stateOf, tools } from "../actions.js";
import * as intent from "./intent.js";
import { throughNetwork } from "./network.js";

const HINT = "To give instructions in your own words, download an assistant model.";
const sentence = (s) => (/[.!?…]$/.test(s) ? s : s + ".");

export function createAssistant(app) {
  // The card of the last instruction, what takes it back, and whether the hint was given.
  let card = null, last = null, hinted = false;

  const off = () => app.prefs.get("instructions") === "0";
  const warn = (text) => text && app.message(sentence(text[0].toUpperCase() + text.slice(1)), { kind: "error" });

  function model() {
    const wanted = app.prefs.get("assistant");
    if (wanted === "off") return "";
    if (wanted === "cloud") return "cloud";
    if (app.engines?.helper?.available === false) return "";
    // The program lists the best first.
    const list = (app.engines?.assistant || []).filter((m) => m.downloaded);
    return (list.find((m) => m.id === wanted) || list.find((m) => m.fit !== "too_big"))?.id || "";
  }

  const context = () => ({ title: app.docs.current.title, mode: app.docs.current.mode, ...app.editor.textAround(600) });

  // `writing`: new text for a passage; otherwise what an utterance asks for.
  async function ask(writing, body) {
    const id = model();
    const post = async (once) => {
      const request = { method: "POST", json: { ...body, model: id, ...(once ? { once: true } : {}) } };
      return writing ? app.api("/api/assistant/write", request) : app.api("/api/assistant", request);
    };
    if (id !== "cloud") return post(false);
    return throughNetwork(app, "assistant", (host) => `What you say and the text around your cursor are sent to ${host}.`, post);
  }

  function write(words) {
    const why = app.editor.insertDictated(words);
    // Silence and noise are not worth a message.
    if (why && why !== "Nothing was written.") warn(why);
  }

  // Passages of a document that is not shown any more still end up in it.
  async function writeInto(docId, words) {
    const shown = app.docs.current?.id;
    if (docId === shown) return write(words);
    try {
      app.editor.show(docId);
    } catch {
      // Closed meanwhile: opened again rather than losing words.
      await app.docs.open(docId);
      write(words);
      // Through the app, which everything that follows the shown document hears.
      if (shown) await app.docs.show(shown);
      return;
    }
    write(words);
    if (shown) app.editor.show(shown);
  }

  // What "that" means: the selection, else the words dictated last.
  function that() {
    const { from, to } = stateOf(app);
    if (from !== to) return { unit: "selection", which: "current" };
    try {
      app.editor.resolve({ unit: "dictated" });
      return { unit: "dictated", which: "last" };
    } catch {
      return { unit: "sentence", which: "current" };
    }
  }

  // Makes the last `count` changes one Undo step, when they are the only ones.
  function join(before, count) {
    const after = stateOf(app);
    for (let i = 0; i < count; i++) app.editor.undo();
    if (!stateOf(app).doc.eq(before)) {
      for (let i = 0; i < count; i++) app.editor.redo();
      return false;
    }
    app.editor.edit((tr) => { tr.replaceWith(0, tr.doc.content.size, after.doc.content); });
    app.editor.select(after);
    return true;
  }

  // Runs the calls in order. Returns what was said, how to take it all back and
  // why it stopped.
  async function carryOut(calls) {
    const done = [], reverts = [], changes = [];
    let history = false, failed = "";
    for (const { tool, args = {} } of calls) {
      try {
        const entry = byId(tool);
        if (!entry) throw new Error("I cannot do that.");
        if (entry.when && !entry.when(app)) throw new Error(`“${entry.title}” is not possible right now.`);
        const question = entry.confirm?.(app, args);
        if (question && !await app.ask({
          title: question, text: "You asked for this by voice.",
          buttons: [{ label: "Cancel", value: false }, { label: "Yes", value: true, kind: "primary" }],
        })) {
          failed = "Cancelled";
          break;
        }
        history ||= Boolean(entry.history);
        const id = app.docs.current?.id;
        const before = id && stateOf(app).doc;
        const revert = entry.revert?.(app, args);
        const said = await entry.run(app, args);
        if (said) done.push(said);
        if (revert) reverts.push(revert);
        else if (id && app.docs.current?.id === id && !stateOf(app).doc.eq(before)) {
          const change = { id, before, run: () => app.editor.undo() };
          changes.push(change);
          reverts.push(change.run);
        }
      } catch (e) {
        failed = e.message;
        break;
      }
    }
    if (!history && changes.length > 1 && changes.every((c) => c.id === app.docs.current?.id) && join(changes[0].before, changes.length)) {
      for (const change of changes.slice(1)) reverts.splice(reverts.indexOf(change.run), 1);
    }
    const id = app.docs.current?.id;
    return { done, failed, undo: reverts.length ? { id, after: id && stateOf(app).doc, reverts, text: changes.length > 0 } : null };
  }

  // Takes an instruction back. False when the page has changed since.
  async function takeBack(undo) {
    if (!undo) return true;
    if (undo.text) {
      if (app.docs.current?.id !== undo.id) await app.docs.show(undo.id);
      if (!stateOf(app).doc.eq(undo.after)) {
        warn("The page was changed since, so use Undo to go back step by step");
        return false;
      }
    }
    for (const revert of [...undo.reverts].reverse()) await revert();
    if (last === undo) last = null;
    return true;
  }

  function show(passage, words, text, undo) {
    card?.close();
    const actions = [];
    if (undo) actions.push({ label: "Undo", run: async () => (await takeBack(undo)) && card.close() });
    actions.push({
      label: "Write it instead",
      run: async () => {
        if (!await takeBack(undo)) return;
        card.close();
        await writeInto(passage.docId, passage.text || words);
      },
    });
    last = undo;
    card = app.message(`“${words}” — ${text}`, { kind: "done", sticky: true, actions });
  }

  async function run(passage, words, calls) {
    const { done, failed, undo } = await carryOut(calls);
    const text = [done.map(sentence).join(" "), failed && (done.length ? "Then it stopped: " : "Not done: ") + sentence(failed)]
      .filter(Boolean).join(" ");
    // An answer has its own card.
    if (text) show(passage, words, text, undo);
  }

  // A passage as /api/transcribe wrote it, with the document and language it was
  // spoken in. `instruction`: the instruction key was held.
  async function handle(passage) {
    const { text = "", raw = text, action, warning, docId, lang, instruction } = passage;
    warn(warning);
    const here = docId === app.docs.current?.id;
    if (action === "undo") {
      // "Scratch that" after an instruction takes the instruction back.
      if (last && here && last.text && last.id === docId && stateOf(app).doc.eq(last.after)) {
        await takeBack(last);
        return void card?.close();
      }
      if (!here) return void warn("You changed documents, so nothing was removed");
      return void warn(app.editor.undoDictated());
    }
    const woken = intent.wake(raw);
    const forced = instruction || woken !== null;
    const words = (woken ?? raw).trim();
    // Spoken punctuation alone, and a quotation still open, are the story.
    if (off() || !/[\p{L}\p{N}]/u.test(words) || (!forced && here && app.editor.quoteOpen())) return writeInto(docId, text);
    const plain = intent.fixed(lang, words, here ? that() : null);
    if (!plain && !forced && !intent.could(lang, words)) return writeInto(docId, text);
    if (!here) {
      // Never carried out on another document than the one it was said to.
      if (!plain && !forced) return writeInto(docId, text);
      return show(passage, words, "Not done, because you changed documents.", null);
    }
    if (plain) return run(passage, words, plain);
    if (!model()) {
      if (forced) return show(passage, words, "I did not understand that. " + HINT, null);
      if (!hinted) {
        hinted = true;
        app.message(HINT, { kind: "info", actions: [{ label: "Choose one", run: () => app.show("settings/models") }] });
      }
      return writeInto(docId, text);
    }
    let reply;
    app.emit("dictation", { state: "thinking" });
    try {
      reply = await ask(false, { utterance: words, lang, tools: tools(app), context: context() });
    } catch (e) {
      reply = { calls: [], warning: "the assistant did not work: " + e.message };
    }
    warn(reply.warning);
    // The user may have gone elsewhere while the model was thinking.
    const stillHere = docId === app.docs.current?.id;
    if (reply.calls.length && stillHere) return run(passage, words, reply.calls);
    if (reply.calls.length || forced) {
      return show(passage, words, reply.calls.length ? "Not done, because you changed documents." : "I did not understand that as an instruction.", null);
    }
    await writeInto(docId, text);
  }

  return {
    get model() { return model(); },
    async write(instruction, text) {
      if (!model()) throw new Error(HINT);
      return (await ask(true, { instruction, text, lang: app.lang, context: context() })).text;
    },
    handle,
  };
}
