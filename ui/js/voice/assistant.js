// Decides what a spoken passage is: words to write, or an instruction to carry
// out. Instructions run as one unit that can be undone.

import { byId, reopen, stateOf, tools } from "../actions.js";
import * as intent from "./intent.js";
import { throughNetwork } from "./network.js";

const HINT = "To give instructions in your own words, download an assistant model.";
const sentence = (s) => (/[.!?…]$/.test(s) ? s : s + ".");

export function createAssistant(app) {
  // What takes the last instruction back, and whether the hint was given.
  let last = null, hinted = false;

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
    return throughNetwork(app, "assistant", (host) => `What you say, the passage to be changed, the text around your cursor and the document's title are sent to ${host}.`, post);
  }

  // Returns why nothing was written, or "".
  function write(words) {
    const why = app.editor.insertDictated(words);
    // Silence and noise are not worth a message.
    if (why === "Nothing was written.") return "";
    warn(why);
    return why;
  }

  // Passages of a document that is not shown any more still end up in it.
  async function writeInto(docId, words) {
    const before = app.docs.current?.id;
    // Closed meanwhile: opened again rather than losing words.
    const closed = !app.docs.tabs.some((d) => d.id === docId);
    if (closed) await reopen(app, docId);
    const shown = app.docs.current?.id;
    if (docId !== shown) app.editor.show(docId);
    const why = write(words);
    if (docId !== shown && shown) app.editor.show(shown);
    // Through the app, which everything that follows the shown document hears.
    if (closed && before && before !== docId) await app.docs.show(before);
    return why;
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
  async function carryOut(calls, voice) {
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
        const said = await entry.run(app, args, voice);
        if (said) done.push(said);
        const same = id && app.docs.current?.id === id;
        const after = same ? stateOf(app).doc : before;
        if (revert) reverts.push({ on: entry.on, id, before, after, run: revert });
        else if (same && !after.eq(before)) {
          const change = { on: "text", id, before, after, run: () => app.editor.undo() };
          changes.push(change);
          reverts.push(change);
        }
      } catch (e) {
        failed = e.message;
        break;
      }
    }
    const id = app.docs.current?.id;
    const alone = reverts.every((r) => r.on !== "text" || changes.includes(r));
    if (!history && alone && changes.length > 1 && changes.every((c) => c.id === id) && join(changes[0].before, changes.length)) {
      changes[0].after = stateOf(app).doc;
      for (const change of changes.slice(1)) reverts.splice(reverts.indexOf(change), 1);
    }
    return { done, failed, undo: reverts.length ? { id, after: id && stateOf(app).doc, reverts, text: changes.length > 0 } : null };
  }

  // Takes an instruction back, the newest step first. False, and said, when its
  // document is not as the instruction left it.
  async function takeBack(undo) {
    if (!undo) return true;
    try {
      for (const { on, id, before, after, run } of [...undo.reverts].reverse()) {
        if (on && app.docs.current?.id !== id) await reopen(app, id);
        if (on === "text" && !stateOf(app).doc.eq(after)) {
          warn("The page was changed since, so use Undo to go back step by step");
          return false;
        }
        const undone = await run();
        // A document opened again has no history to go back in. Otherwise what
        // differs from before was typed while the model was at work, and stays.
        if (on === "text" && !undone && !stateOf(app).doc.eq(before)) {
          app.editor.edit((tr) => { tr.replaceWith(0, tr.doc.content.size, before.content); });
        }
      }
    } catch (e) {
      warn("that could not be taken back: " + e.message);
      return false;
    }
    if (last === undo) last = null;
    return true;
  }

  // The card of an instruction. It keeps what was said within reach until it is
  // written after all, or closed by hand.
  // `calls`: not carried out yet. `copy`: writing did not work.
  function show(passage, words, text, { undo, calls, copy } = {}) {
    const said = passage.text || words;
    let card = null, busy = false;
    const button = (label, run) => ({
      label, keep: true,
      // Twice pressed is done once.
      run: async () => {
        if (busy) return;
        busy = true;
        try {
          await run();
        } finally {
          busy = false;
        }
      },
    });
    const undone = () => {
      card.close();
      show(passage, words, "Undone.");
    };
    const actions = [];
    if (undo) actions.push(button("Undo", async () => (await takeBack(undo)) && undone()));
    if (calls) actions.push(button("Do it now", async () => {
      if (app.docs.current?.id !== passage.docId) return warn("Show that document first");
      card.close();
      await run(passage, words, calls);
    }));
    actions.push(button("Write it instead", async () => {
      const back = await takeBack(undo);
      let why;
      try {
        why = await writeInto(passage.docId, said);
      } catch (e) {
        why = e.message;
      }
      card.close();
      if (why) return show(passage, words, "Could not be written: " + sentence(why), { copy: true });
      if (!back) app.message("Nothing was taken back. What you said is written at the cursor.");
    }));
    if (copy) actions.push(button("Copy", async () => {
      await navigator.clipboard.writeText(said);
      app.message("Copied.", { kind: "done" });
    }));
    if (undo) {
      last = undo;
      undo.undone = undone;
    } else last = null;
    card = app.message(`“${words}” — ${text}`, { kind: "done", sticky: true, actions });
  }

  async function run(passage, words, calls) {
    const { done, failed, undo } = await carryOut(calls, { ticket: passage.ticket });
    const text = [done.map(sentence).join(" "), failed && (done.length ? "Then it stopped: " : "Not done: ") + sentence(failed)]
      .filter(Boolean).join(" ");
    // An answer has its own card.
    if (text) show(passage, words, text, { undo });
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
        const { undone } = last;
        if (await takeBack(last)) undone();
        return;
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
      return show(passage, words, "Not done, because you changed documents.");
    }
    if (plain) return run(passage, words, plain);
    if (!model()) {
      if (forced) return show(passage, words, "I did not understand that. " + HINT);
      if (!hinted) {
        hinted = true;
        app.message(HINT, { kind: "info", actions: [{ label: "Choose one", run: () => app.show("settings/models") }] });
      }
      return writeInto(docId, text);
    }
    let reply;
    app.emit("dictation", { state: "thinking" });
    const was = stateOf(app);
    try {
      reply = await ask(false, { utterance: words, lang, tools: tools(app), context: context() });
    } catch (e) {
      reply = { calls: [], warning: "the assistant did not work: " + e.message };
    }
    // Not allowed to ask: the words are not lost for that.
    if (!reply) {
      // What was surely an instruction is only written when the user says so.
      if (forced) return show(passage, words, "Not done, because nothing was sent to the assistant.");
      app.message("Nothing was sent to the assistant, so this was written as dictation.");
      return writeInto(docId, text);
    }
    warn(reply.warning);
    // The user may have gone elsewhere while the model was thinking.
    const stillHere = docId === app.docs.current?.id;
    if (reply.calls.length && stillHere) {
      // "This sentence" must still be the one it was when it was said.
      const now = stateOf(app);
      if (now.doc.eq(was.doc) && now.from === was.from && now.to === was.to) return run(passage, words, reply.calls);
      return show(passage, words, "The text changed meanwhile.", { calls: reply.calls });
    }
    if (reply.calls.length || forced) {
      return show(passage, words, reply.calls.length ? "Not done, because you changed documents." : "I did not understand that as an instruction.");
    }
    await writeInto(docId, text);
  }

  return {
    get model() { return model(); },
    async write(instruction, text) {
      if (!model()) throw new Error(HINT);
      const answer = await ask(true, { instruction, text, lang: app.lang, context: context() });
      if (!answer) throw new Error("Nothing was sent, so nothing was changed.");
      return answer.text;
    },
    handle,
  };
}
