// Decides what a spoken passage is: words to write, or an instruction to carry
// out. Instructions run as one unit that can be undone.

import { byId, OTHER, others, perform as act, reopen, sameAs, situation, stateOf, titled, tools, understood, wantsTarget } from "../actions.js";
import { quoted, working } from "../actions/base.js";
import { assistantInUse } from "../core/engines.js";
import { optionOf } from "../core/options.js";
import * as intent from "./intent.js";
import { createJoin } from "./join.js";
import { learnNames } from "./names.js";
import { throughNetwork } from "./network.js";
import { expand } from "./own.js";
import { steps as stepsOf, whole } from "./parts.js";
import { createReview } from "./review.js";

const HINT = "To give instructions in your own words, download an assistant model.";
const sentence = (s) => (/[.!?…]$/.test(s) ? s : s + ".");
// What a list of calls would do, in words.
const would = (calls) => calls.map(({ tool, args = {} }) => tool === OTHER.name ? quoted(args.what || "") : byId(tool)?.would?.(args) || byId(tool)?.title || tool).join(", then ");
// What a call acts on; a setting may belong to the document.
const effectOf = ({ tool, args }) => ((tool === "set_option" && optionOf(args?.option)) || byId(tool))?.effect;
// So many selected words are not replaced without a message.
const MUCH = 20;
// After these, what follows belongs to the document they show.
const MOVES = ["new_document", "open_document", "switch_document"];

export function createAssistant(app) {
  // What "scratch that" takes back, whether the hint was given, and the
  // "Do it instead" that waits for the next passage.
  let last = null, hinted = false, offered = null;
  const wrote = learnNames(app);
  const join = createJoin(app);
  const reviews = createReview(app, {
    again: (instruction, text, attempt) => working(app, (job) => api.write(instruction, text, { job, attempt })),
    used: ({ said }, before, after) => {
      if (!said?.passage) return;
      const id = app.docs.current.id;
      const revert = { on: "text", id, before, after, decided: app.editor.decided, run: () => void app.editor.undo() };
      // Said among other words: this card is for the instruction alone, or
      // "Write it instead" would write the rest a second time.
      const { heard } = said;
      const passage = heard === undefined ? said.passage : { ...said.passage, text: heard };
      show(passage, heard ?? said.words, "Rewrote the passage.", { undo: { id, after, text: true, reverts: [revert] } });
    },
  });

  const off = () => app.prefs.get("instructions") === "0";
  const warn = (text) => text && app.message(sentence(text[0].toUpperCase() + text.slice(1)), { kind: "error" });

  function model() {
    const used = assistantInUse(app);
    if (used === "off" || (used !== "cloud" && app.engines?.helper?.available === false)) return "";
    return used;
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

  // Returns why nothing was written, or "". `how`: see `insertDictated`.
  function write(words, how) {
    const { over } = how || {};
    const replaced = over ? app.editor.replaced(over).trim() : "";
    const why = app.editor.insertDictated(words, how);
    if (!why) wrote(app.editor.current, words);
    // Seen at once when a few words go; more could be a slip.
    const gone = replaced ? replaced.split(/\s+/).length : 0;
    // Chinese and Japanese have no spaces to count.
    if (!why && (gone > MUCH || replaced.length > MUCH * 6)) {
      const { doc } = stateOf(app);
      app.message(gone > MUCH ? `${gone.toLocaleString("en")} selected words were replaced.` : "The selected text was replaced.", { kind: "info", actions: [{ label: "Undo", run: () => {
        if (!sameAs(app, doc)) return warn("The page was changed since, so use Undo to go back step by step");
        app.editor.undoDictated();
      } }] });
    }
    // Silence and noise are not worth a message.
    if (why === "Nothing was written.") return "";
    warn(why);
    return why;
  }

  const fitted = async (words, passage) => ({ over: passage.over, ...await join.fit(words, passage, passage.over) });

  // Passages of a document that is not shown any more still end up in it.
  // `passage`: the words are fresh dictation, which may go on a sentence and
  // replaces what was selected when it was spoken.
  async function writeInto(docId, words, passage) {
    const how = passage && docId === app.docs.current?.id ? await fitted(words, passage) : { text: words };
    const before = app.docs.current?.id;
    // Closed meanwhile: opened again rather than losing words.
    const closed = !app.docs.tabs.some((d) => d.id === docId);
    if (closed) await reopen(app, docId);
    const shown = app.docs.current?.id;
    if (docId !== shown) app.editor.show(docId);
    // Another one was shown meanwhile: then nobody knows what stands there.
    const why = docId === shown && !closed ? write(how.text, how) : write(words);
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

  // The second step: which of the other functions and settings was meant. Only a
  // title said plainly needs no model.
  async function other(what, heard, lang) {
    let calls = await titled(app, what) || await titled(app, heard);
    if (!calls) {
      if (!model()) throw new Error("I did not understand that. " + HINT);
      app.emit("dictation", { state: "thinking" });
      // The names of the other documents are nobody else's business.
      const cloud = model() === "cloud";
      const state = cloud ? "" : situation(app);
      const reply = await ask(false, { utterance: heard, what, lang, other: true, tools: await others(app, cloud), state });
      if (!reply) throw new Error("Nothing was sent to the assistant");
      if (reply.warning) throw new Error(reply.warning);
      calls = reply.calls;
    }
    if (!calls?.length) throw new Error("I do not know how to do that");
    return understood(calls).map(({ tool, args = {} }) => ({ tool, args: wantsTarget(tool) && !args.target ? { target: that(), ...args } : args }));
  }

  // The calls with those of the second step in place of each `other_command`.
  async function resolved(calls, { words = "", heard = words, passage }) {
    const list = [];
    const id = app.docs.current?.id;
    const before = id && stateOf(app).doc;
    for (const call of calls) {
      if (call.tool === OTHER.name) list.push(...await other(call.args?.what || "", heard, passage?.lang || app.lang));
      else list.push(call);
    }
    // "This document" is the one it was said to.
    if (app.docs.current?.id !== id && list.some((c) => effectOf(c) !== "view")) throw new Error("You changed documents");
    // The page may have been written on while the model was thinking.
    const now = app.docs.current && stateOf(app).doc;
    if (calls.some((c) => c.tool === OTHER.name) && now && !(before && now.eq(before)) && list.some((c) => byId(c.tool)?.effect === "text")) {
      throw new Error("The text changed meanwhile");
    }
    return list;
  }

  // Runs the calls in order. Returns what was said, how to take it all back and
  // why it stopped.
  async function carryOut(asked, voice) {
    const done = [], reverts = [], changes = [];
    let failed = "", calls = [];
    try {
      calls = await resolved(asked, voice);
    } catch (e) {
      failed = e.message;
    }
    // Several changes are one Undo step, unless one of the calls goes through
    // the history itself.
    const gathered = calls.length > 1 && !calls.some((c) => byId(c.tool)?.history) && app.editor.gather();
    for (const { tool, args = {} } of calls) {
      try {
        const id = app.docs.current?.id;
        const was = id && stateOf(app);
        const before = was?.doc;
        const at = was && { from: was.from, to: was.to };
        const { said, revert, cancelled } = await act(app, tool, args, voice);
        if (cancelled) {
          failed = "Cancelled";
          break;
        }
        if (said) done.push(said);
        const same = id && app.docs.current?.id === id;
        const after = same ? stateOf(app).doc : before;
        if (revert) reverts.push({ on: byId(tool).on, id, before, after, at, run: revert, args, told: said, decided: same ? app.editor.decided : undefined });
        else if (same && !after.eq(before)) {
          const change = {
            on: "text", id, before, after, at, decided: app.editor.decided,
            run: () => {
              const done = app.editor.undo();
              // Words it had written like dictation are not the last any more,
              // else the step before cannot be taken back as dictation.
              app.editor.forgetUndone(change.before, change.after);
              return done;
            },
          };
          changes.push(change);
          reverts.push(change);
        }
      } catch (e) {
        failed = e.code === "cancelled" ? "Cancelled" : e.message;
        break;
      }
    }
    const steps = gathered ? gathered() : 0;
    const id = app.docs.current?.id;
    const alone = reverts.every((r) => r.on !== "text" || changes.includes(r));
    if (steps === 1 && alone && changes.length > 1 && changes.every((c) => c.id === id)) {
      changes[0].after = stateOf(app).doc;
      changes[0].decided = app.editor.decided;
      for (const change of changes.slice(1)) reverts.splice(reverts.indexOf(change), 1);
    }
    return { done, failed, undo: reverts.length ? { id, after: id && stateOf(app).doc, reverts, text: changes.length > 0 } : null };
  }

  // Takes an instruction back, the newest step first: all of it or nothing.
  // False, and said, when its document is not as the instruction left it. A step
  // that left something behind says what: that is returned instead of true.
  async function takeBack(undo) {
    if (!undo) return true;
    // How to put back the changes of the text already taken back.
    const forth = [], stays = [];
    const putBack = () => {
      for (const { id, again } of forth.reverse()) if (app.docs.current?.id === id) again();
      return false;
    };
    try {
      for (const { on, id, before, after, at, run, decided } of [...undo.reverts].reverse()) {
        if (on && app.docs.current?.id !== id) await reopen(app, id);
        if (on === "text" && !sameAs(app, after, decided)) {
          warn("The page was changed since, so use Undo to go back step by step");
          return putBack();
        }
        const undone = await run();
        if (on !== "text") {
          if (typeof undone === "string") stays.push(undone);
          continue;
        }
        let again = () => app.editor.redo();
        // A document opened again has no history to go back in. Otherwise what
        // differs from before was typed while the model was at work, and stays.
        if (!undone && !stateOf(app).doc.eq(before)) {
          app.editor.restore(before);
          again = () => app.editor.undo();
        }
        forth.push({ id, again });
        if (at && stateOf(app).doc.eq(before)) app.editor.select(at);
      }
    } catch (e) {
      warn("that could not be taken back: " + e.message);
      return putBack();
    }
    if (last && last === undo) last = null;
    return stays.join(" ") || true;
  }

  // A card's button takes its turn like a passage: nothing said later is
  // written while it asks or waits for the model.
  const press = (job) => () => app.dictation.inTurn(job);

  // The card of an instruction. It keeps what was said within reach until it is
  // written after all, or closed by hand.
  // `calls`: not carried out yet. `copy`: writing did not work. `back`: what
  // Undo does, when not all of `undo` at once. `rest`: what "Write it instead"
  // writes when nothing can be taken back.
  function show(passage, words, text, { undo, calls, copy, back, rest } = {}) {
    const said = passage.text || words;
    let card = null, busy = false;
    const button = (label, run) => ({
      label, keep: true,
      // Twice pressed is done once.
      run: async () => {
        if (busy) return;
        busy = true;
        try {
          await press(run)();
        } finally {
          busy = false;
        }
      },
    });
    const undone = (taken) => {
      card.close();
      show(passage, words, taken === true ? "Undone." : taken);
    };
    if (back === undefined && undo) {
      back = async () => {
        const taken = await takeBack(undo);
        if (taken) undone(taken);
      };
    }
    const actions = [];
    if (back) actions.push(button("Undo", async () => void await back(card)));
    // The page as the card found it: "this" meant something there.
    const seen = calls && stateOf(app).doc;
    if (calls) actions.push(button("Do it now", async () => {
      if (app.docs.current?.id !== passage.docId) return warn("Show that document first");
      if (!stateOf(app).doc.eq(seen)) return warn("The page was changed since, so nothing was done");
      card.close();
      await run(passage, words, calls);
    }));
    actions.push(button("Write it instead", async () => {
      const taken = await takeBack(undo);
      const lost = !taken && rest !== undefined ? rest : said;
      let why;
      try {
        why = await writeInto(passage.docId, lost);
      } catch (e) {
        why = e.message;
      }
      card.close();
      if (why) return show({ ...passage, text: lost }, words, "Could not be written: " + sentence(why), { copy: true });
      if (!taken) app.message("Nothing was taken back. What you said is written at the cursor.");
    }));
    if (copy) actions.push(button("Copy", async () => {
      await navigator.clipboard.writeText(said);
      app.message("Copied.", { kind: "done" });
    }));
    // "Scratch that" takes back what Undo here would, when that is text.
    last = back && undo?.text ? { id: undo.id, after: undo.after, back: () => back(card) } : null;
    card = app.message(`“${words}” — ${text}`, { kind: "done", sticky: true, actions });
    return card;
  }

  const report = (done, failed) => [done.map(sentence).join(" "), failed && (done.length ? "Then it stopped: " : "Not done: ") + sentence(failed)]
    .filter(Boolean).join(" ");

  async function run(passage, words, calls) {
    const voice = { ticket: passage.ticket, passage, words };
    const { done, failed, undo } = await carryOut(calls, voice);
    const text = report(done, failed);
    // An answer has its own card.
    if (!text) return;
    let card = show(passage, words, text, { undo });
    // What came of a rewrite that was shown first, in place of "have a look".
    // Without `what` (it was used, and has a card of its own) it is only left out.
    voice.settle = (args, what) => {
      const offer = undo?.reverts.find((r) => r.args === args);
      if (!offer) return;
      undo.reverts.splice(undo.reverts.indexOf(offer), 1);
      const left = done.map((d) => (d === offer.told ? what : d)).filter(Boolean);
      card.close();
      if (left.length || failed) card = show(passage, words, report(left, failed), { undo: undo.reverts.length ? undo : undefined });
    };
  }

  // ------------------------------------------------------- text and instructions

  // Writes one stretch of text. `job.log` gets what takes it back.
  async function writeStep(job, words) {
    if (app.docs.current?.id !== job.target) return writeInto(job.target, words);
    // Only the first words of a passage meet what was said before it.
    const how = job.log.length || job.done.length ? undefined : await fitted(words, job.passage);
    if (app.docs.current?.id !== job.target) return writeInto(job.target, words);
    const { doc: before, from, to } = stateOf(app);
    const why = write(how?.text ?? words, how);
    const after = stateOf(app).doc;
    if (!after.eq(before)) job.log.push({ on: "text", id: job.target, before, after, at: { from, to }, words, decided: app.editor.decided, run: () => void app.editor.undoDictated() });
    return why;
  }

  // The steps of a passage from `from` on, in spoken order, then its card.
  // `job.log`: how to take back what was done, the oldest first.
  async function perform(job, from = 0) {
    const { passage, words } = job;
    let doubt = null;
    for (let i = from; i < job.steps.length; i++) {
      const step = job.steps[i];
      if (step.calls) {
        if (job.failed) continue;
        let result = null;
        if (app.docs.current?.id !== job.target) job.failed = "You changed documents";
        else {
          const settle = (args, what) => {
            const at = job.log.findIndex((r) => r.args === args);
            if (at < 0) return;
            const [offer] = job.log.splice(at, 1);
            job.done = job.done.map((d) => (d === offer.told ? what : d)).filter(Boolean);
            card(job, report(job.done, job.failed));
          };
          result = await carryOut(step.calls, { ticket: passage.ticket, passage, words, heard: step.heard, settle });
          job.done.push(...result.done);
          job.failed = result.failed;
          const first = job.log.length;
          for (const revert of result.undo?.reverts || []) job.log.push({ ...revert, call: first + 1 });
          if (step.calls.some((c) => MOVES.includes(c.tool) || c.tool === OTHER.name)) job.target = app.docs.current?.id || job.target;
        }
        // "Do it instead" that did nothing: the words it took are written again.
        if (job.failed && step.instead !== undefined && !result?.undo) {
          job.steps[i] = { text: step.instead };
          i--;
        }
      } else {
        const at = job.log.length;
        let why;
        try {
          why = await writeStep(job, step.text);
        } catch (e) {
          why = e.message;
        }
        // Whatever happens, the words stay within reach.
        if (why && why !== "Nothing was written.") show({ ...passage, text: step.text }, step.text, "Could not be written: " + sentence(why), { copy: true });
        // The first of several: taking it goes on with what follows, and offers the next.
        else if (step.maybe && job.log.length > at) doubt ||= { i, at };
      }
    }
    card(job, report(job.done, job.failed));
    if (doubt) offer(job, doubt);
  }

  const current = (job) => ({ id: app.docs.current?.id, after: app.docs.current && stateOf(app).doc, text: true, reverts: job.log });

  // The one card of the passage; Undo takes back one instruction at a time.
  function card(job, text) {
    job.card?.close();
    job.card = null;
    if (!text) return;
    const rest = job.steps.filter((s) => s.calls).map((s) => s.heard).join(" ");
    const back = job.log.some((r) => r.call) ? () => undoOne(job) : null;
    job.card = show(job.passage, job.words, text, { undo: current(job), back, rest });
    // "Scratch that" after words that came last takes back those words.
    if (!job.log.at(-1)?.call) last = null;
  }

  // Back to where the log had `length` entries. False, and said, when it cannot.
  async function rewind(job, length) {
    const taken = await takeBack({ reverts: job.log.slice(length) });
    if (taken) job.log.length = length;
    return taken;
  }

  async function undoOne(job) {
    const end = job.log.findLastIndex((r) => r.call);
    const group = job.log[end].call;
    const start = job.log.findIndex((r) => r.call === group);
    // Words written after the instruction stay: taken away and written again.
    const later = job.log.slice(end + 1).map((r) => r.words);
    const taken = await rewind(job, start);
    if (!taken) return false;
    job.target = app.docs.current?.id;
    for (const words of later) await writeStep(job, words);
    card(job, taken === true ? "Undone." : taken);
    return true;
  }

  // In doubt the words are written, and the instruction is one click away.
  function offer(job, { i, at }) {
    const { text, maybe, heard } = job.steps[i];
    const after = stateOf(app).doc;
    // Not always where the passage was spoken: "new document" moves on.
    const shown = job.target, written = job.log[at].id;
    let taken = false;
    const refuse = (why) => {
      warn(why);
      return false;
    };
    const mine = {
      docId: shown,
      take: async () => {
        if (taken) return;
        // False: refused, so that a spoken "yes" is written like any words.
        if (app.docs.current?.id !== shown) return refuse("Show that document first");
        if (!stateOf(app).doc.eq(after)) return refuse("The page was changed since, so nothing was done");
        taken = true;
        mine.card.close();
        if (offered === mine) offered = null;
        if (!await rewind(job, at)) return;
        job.target = written;
        job.done = [];
        job.failed = "";
        job.steps[i] = { calls: maybe, heard, instead: text };
        await perform(job, i);
      },
    };
    mine.card = app.message(`“${heard}” was written.`, {
      // Closed by hand: a later "yes, do it" is only words.
      kind: "info", sticky: true, dismissed: () => offered === mine && (offered = null), actions: [{ label: `Do it instead: ${would(maybe)}`, keep: true, run: press(mine.take) }],
    });
    offered = mine;
  }

  const job = (passage, words, steps) => ({ passage, words, steps, target: passage.docId, log: [], done: [], failed: "" });

  // A passage as /api/transcribe wrote it, with the document and language it was
  // spoken in. `instruction`: the instruction key was held.
  async function handle(passage) {
    const { text = "", raw = text, action, warning, docId, lang, instruction } = passage;
    warn(warning);
    // A cough or noise is not the next thing said: the offer stays.
    if (!action && !/[\p{L}\p{N}\n\u2029]/u.test(text)) return writeInto(docId, text, passage);
    const here = docId === app.docs.current?.id;
    const woken = intent.wake(raw);
    const words = (woken ?? raw).trim();
    const answered = here && !off() && action !== "undo" ? intent.answer(lang, words) : null;
    // What was offered for the passage before goes with this one.
    const waiting = offered;
    offered = null;
    // Inside a quotation "yes, do it" belongs to the story.
    if (answered === "yes" && waiting?.docId === docId && !app.editor.quoteOpen() && !/["“”„«»]/.test(text)) {
      if (await waiting.take() === false) await writeInto(docId, text, passage);
      return;
    }
    waiting?.card.close();
    if (answered && answered !== "yes" && reviews.shown) return void await reviews[answered]();
    if (action === "undo") {
      // "Scratch that" after an instruction takes the instruction back.
      if (last && here && last.id === docId && stateOf(app).doc.eq(last.after)) {
        await last.back();
        return;
      }
      if (!here) return void warn("You changed documents, so nothing was removed");
      return void warn(app.editor.undoDictated());
    }
    const forced = instruction || woken !== null;
    // Spoken punctuation alone, and a quotation still open, are the story.
    const wordless = (s) => !/[\p{L}\p{N}]/u.test(s);
    if (off() || wordless(words) || (!forced && (wordless(text) || (here && app.editor.quoteOpen())))) return writeInto(docId, text, passage);
    const { mode } = app.docs.tabs.find((d) => d.id === docId) || {};
    const own = expand(app.settings.phrases, lang, forced ? words : text, mode);
    if (own !== null) return here ? run(passage, words, [{ tool: "insert_text", args: { text: own } }]) : writeInto(docId, own);
    const plain = intent.fixed(lang, words, here ? that() : null);
    if (!plain && !forced && !intent.worthAsking(lang, words)) return writeInto(docId, text, passage);
    if (!here) {
      // Never carried out on another document than the one it was said to.
      if (!plain && !forced) return writeInto(docId, text, passage);
      return show(passage, words, "Not done, because you changed documents.");
    }
    if (plain) return run(passage, words, plain);
    // Surely an instruction, and one that names what it wants: at once.
    if (forced && await titled(app, words)) return run(passage, words, [{ tool: OTHER.name, args: { what: words } }]);
    if (!model()) {
      if (forced) return show(passage, words, "I did not understand that. " + HINT);
      if (!hinted) {
        hinted = true;
        app.message(HINT, { kind: "info", actions: [{ label: "Choose one", run: () => app.show("settings/models") }] });
      }
      return writeInto(docId, text, passage);
    }
    let reply;
    app.emit("dictation", { state: "thinking" });
    const was = stateOf(app);
    try {
      reply = await ask(false, { utterance: words, lang, tools: tools(app), context: context(), ...(forced ? { sure: true } : {}) });
    } catch (e) {
      reply = { calls: [], warning: "the assistant did not work: " + e.message };
    }
    // Not allowed to ask: the words are not lost for that.
    if (!reply) {
      // What was surely an instruction is only written when the user says so.
      if (forced) return show(passage, words, "Not done, because nothing was sent to the assistant.");
      app.message("Nothing was sent to the assistant, so this was written as dictation.");
      return writeInto(docId, text, passage);
    }
    warn(reply.warning);
    // The user may have gone elsewhere while the model was thinking.
    const stillHere = docId === app.docs.current?.id;
    const now = stillHere && stateOf(app);
    // "This sentence" must still be the one it was when it was said.
    const same = stillHere && now.doc.eq(was.doc) && now.from === was.from && now.to === was.to;
    const parts = reply.parts?.length && whole(reply.parts, words) ? reply.parts : null;
    let calls = reply.calls || [];
    if (parts?.every((p) => p.heard !== undefined)) calls = parts.flatMap((p) => p.calls || []);
    else if (parts && !forced) {
      if (parts.every((p) => p.heard === undefined && !p.maybe?.length)) return writeInto(docId, text, passage);
      // Parts that cannot be found in the written text: written as said, and offered.
      const list = stepsOf(parts, words, text, lang) ||
        [{ text, heard: words, maybe: parts.flatMap((p) => p.calls || p.maybe || []) }];
      if (same) return perform(job(passage, words, list));
      // Elsewhere or changed: the words are written, the instructions wait.
      for (const step of list) if (!step.calls) await writeInto(docId, step.text);
      const left = list.filter((s) => s.calls);
      if (!left.length) return;
      const heard = left.map((s) => s.heard).join(" ");
      // Done now, it would also act on what was said after it.
      const followed = list.slice(list.indexOf(left[0])).some((s) => !s.calls);
      return show({ ...passage, text: heard }, heard, stillHere ? "The text changed meanwhile, so it was not done." : "Not done, because you changed documents.",
        stillHere && !followed ? { calls: left.flatMap((s) => s.calls) } : {});
    }
    // An answer without parts does not say which words were the instruction: in
    // a longer passage all of them are written, and the instruction is offered.
    if (!parts && !forced && calls.length && !(intent.single(lang, words) && intent.single(lang, text))) {
      if (!same) return writeInto(docId, text, passage);
      return perform(job(passage, words, [{ text, maybe: calls, heard: words }]));
    }
    if (calls.length && stillHere) {
      if (same) return run(passage, words, calls);
      return show(passage, words, "The text changed meanwhile.", { calls });
    }
    if (calls.length || forced) {
      return show(passage, words, calls.length ? "Not done, because you changed documents." : "I did not understand that as an instruction.");
    }
    await writeInto(docId, text, passage);
  }

  const api = {
    get model() { return model(); },
    join,
    review: (next) => reviews.open(next),
    dropReview: (args) => reviews.close(args),
    // `job`: the name it can be cancelled by. `attempt`: 2 and up after "Try again".
    async write(instruction, text, { job, attempt } = {}) {
      if (!model()) throw new Error(HINT);
      const answer = await ask(true, { instruction, text, lang: app.lang, context: context(), job, ...(attempt ? { attempt } : {}) });
      if (!answer) throw new Error("Nothing was sent, so nothing was changed.");
      return answer.text;
    },
    handle,
  };
  return api;
}
