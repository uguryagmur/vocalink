// Reading aloud, sentence by sentence.

export function createReading(app) {
  let audio = null, session = null;

  const emit = () => app.emit("reading", { on: Boolean(session), paused: Boolean(session?.paused) });
  const fail = (e) => app.message(e.message, { kind: "error" });

  // Created and resumed inside the click, which Safari requires.
  function speaker() {
    audio ??= new AudioContext();
    audio.resume();
    return audio;
  }

  function sounds(lang) {
    const voice = app.prefs.get("voice." + lang) || undefined;
    const rate = +app.prefs.get("rate") || 1;
    return async (text) => {
      if (!text) return null;
      const data = await app.api("/api/speak", { method: "POST", json: { text, lang, voice, rate } });
      return audio.decodeAudioData(data instanceof ArrayBuffer ? data : await data.arrayBuffer());
    };
  }

  function play(mine, buffer) {
    return new Promise((done) => {
      mine.source = new AudioBufferSourceNode(audio, { buffer });
      mine.source.connect(audio.destination);
      mine.source.onended = done;
      mine.source.start();
    });
  }

  // A scope of the editor, or ranges: the sentences they hold.
  function sentences(scope) {
    const { editor } = app;
    if (typeof scope === "string") return editor.sentences(scope);
    if (!scope.length) return { list: [], from: 0, to: 0 };
    const [from, to] = editor.edit((tr) => [tr.selection.from, tr.selection.to]);
    editor.select({ from: scope[0].from, to: scope.at(-1).to });
    const found = editor.sentences("selection");
    editor.select({ from, to });
    return found;
  }

  async function run(mine) {
    const speak = sounds(app.lang);
    const fetched = new Map();
    // As the text stands, or with the suggestions of the AI.
    const which = () => (app.prefs.get("read_changes") === "new" ? "suggested" : "text");
    let reads = which();
    const sound = (i) => {
      if (!fetched.has(i)) {
        const made = speak(mine.list[i][reads]);
        made.catch(() => {});
        fetched.set(i, made);
      }
      return fetched.get(i);
    };
    try {
      while (mine.i < mine.to) {
        const i = mine.i;
        mine.moved = false;
        if (reads !== which()) {
          reads = which();
          fetched.clear();
        }
        // Sound is large: only the current and the next two are kept.
        for (const at of fetched.keys()) if (at < i || at > i + 2) fetched.delete(at);
        const buffer = await sound(i);
        if (session !== mine) return;
        if (mine.moved) continue;
        // Fetch the following sentence while this one plays, to avoid gaps.
        if (i + 1 < mine.to) sound(i + 1);
        if (buffer) {
          app.editor.highlight("reading", [mine.list[i]], { scroll: true });
          await play(mine, buffer);
          if (session !== mine) return;
        }
        if (!mine.moved) mine.i++;
      }
      stop(false);
    } catch (e) {
      if (session === mine) {
        stop(false);
        fail(e);
      }
    }
  }

  const text = () => app.editor.edit((tr) => tr.doc);

  // The microphone is held only while something is being said.
  function microphone() {
    if (!app.dictation.on) return;
    if (session && !session.paused) app.dictation.pause();
    else app.dictation.resume();
  }

  function begin(more) {
    stop(false);
    session = { i: 0, to: 0, list: [], moved: false, paused: false, source: null, doc: app.docs.current?.id, ...more };
    session.text = session.doc && text();
    microphone();
    emit();
    return session;
  }

  function start(scope = "here") {
    speaker();
    const { list, from, to } = sentences(scope);
    if (from >= to) {
      stop(false);
      return void app.message(scope === "selection" ? "Select the text to read first." : "There is nothing to read here.", { kind: "info" });
    }
    run(begin({ list, i: from, to, single: scope === "sentence" }));
  }

  // Words that are not in the document, such as an answer of the assistant.
  async function say(text) {
    speaker();
    const mine = begin({});
    try {
      const buffer = await sounds(app.lang)(text);
      if (session === mine && buffer) await play(mine, buffer);
    } catch (e) {
      fail(e);
    }
    if (session === mine) stop(false);
  }

  // Stopping leaves the cursor at the sentence being read, ready to be changed.
  function stop(moveCursor = true) {
    if (!session) return;
    const { list, i, source, doc, text: read } = session;
    session = null;
    source?.stop();
    audio.resume();
    const { editor } = app;
    // The highlight stays with the document that was read.
    const shown = editor.current;
    if (doc === shown) editor.highlight("reading", []);
    else {
      try {
        editor.show(doc);
        editor.highlight("reading", []);
        editor.show(shown);
      } catch { /* it was closed meanwhile */ }
    }
    // Words dictated during a pause have moved the sentences: the cursor stays.
    if (moveCursor && doc === shown && list[i] && text().eq(read)) {
      editor.select({ from: list[i].from });
      editor.focus();
    }
    app.dictation.resume();
    emit();
  }

  // Old or new chosen while it reads: the sentence begins anew.
  let voice = app.prefs.get("read_changes");
  app.on("settings", () => {
    const now = app.prefs.get("read_changes");
    if (now === voice) return;
    voice = now;
    if (!session?.list.length) return;
    session.moved = true;
    session.source?.stop();
  });
  app.on("document", () => session && session.doc !== app.docs.current?.id && stop(false));

  return {
    get on() { return Boolean(session); },
    start,
    say,
    stop,
    pause() {
      if (!session) return;
      session.paused = !session.paused;
      session.paused ? audio.suspend() : audio.resume();
      microphone();
      emit();
    },
    // Previous (-1) or next (1) sentence.
    skip(by) {
      if (!session?.list.length) return;
      const to = Math.max(0, session.i + by);
      if (session.single) {
        if (to >= session.list.length) return;
        session.to = to + 1;
      }
      session.i = to;
      session.moved = true;
      session.paused = false;
      microphone();
      audio.resume();
      session.source?.stop();
      emit();
    },
  };
}
