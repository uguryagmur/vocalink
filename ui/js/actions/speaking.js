// Dictating and reading aloud.

import {
  asks, nothing, object, onTarget, open, rate, named, subject, text,
} from "./base.js";

const { list, action } = subject();

action({
  id: "read_aloud",
  would: ({ target }) => (target ? `Read ${named(target)} aloud` : "Read aloud"), title: "Read aloud from here", keys: ["mod+4"], word: ["alt+shift+4"], wordMac: ["ctrl+shift+4"], palette: true, when: open,
  voice: { description: "Read part of the text to the user.", parameters: onTarget() },
  variants: ["sentence", "paragraph", "chapter", "here", "selection"].flatMap((scope, i) => scope === "here" ? [] :
    // ⌥ types [ ] | \\ on many Mac keyboards, so there it is ⌃.
    [{ title: `Read aloud: ${scope}`, keys: ["mod+" + (i + 1)], word: ["alt+shift+" + (i + 1)], wordMac: ["ctrl+shift+" + (i + 1)], args: { scope } }]),
  revert: (app) => () => app.reading.stop(),
  run: async (app, { target, scope = "here" }, voice) => {
    if (!app.reading) throw new Error("Reading aloud is not available.");
    await app.reading.start(target ? app.editor.resolve(target) : scope);
    return app.reading.on ? "Reading aloud" : nothing(voice, "There was nothing to read.");
  },
});

action({
  id: "stop_reading",
  would: () => "Stop reading", title: "Stop reading", keys: ["Escape", "mod+Period"], palette: true,
  voice: { description: "Stop reading aloud.", parameters: object() },
  when: (app) => app.reading.on,
  run: (app) => void app.reading.stop() || "",
});

action({
  id: "stop_dictating",
  would: () => "Stop dictating", title: "Stop dictating", palette: true,
  voice: { description: "Stop listening: the user is done dictating.", parameters: object() },
  when: (app) => app.dictation.on,
  revert: (app) => () => app.dictation.start(),
  run: (app) => void app.dictation.stop() || "Stopped listening",
});

action({
  id: "answer",
  would: () => "Answer that", title: "Answer a question",
  voice: { description: "Answer a question the user asks you about the text.", parameters: object({ text }, ["text"]) },
  run: (app, args) => {
    app.message(args.text, { kind: "info", sticky: true, actions: [{ label: "Read it aloud", run: () => app.reading.say(args.text) }] });
    return "";
  },
});

// { instruction: true } while the instruction key is held, { instruction: false }

// when it is let go: what is said in between is never written.

action({
  // With Word's keys, Ctrl+Space (⌃Space on a Mac) clears the formatting.
  id: "toggle_dictation", title: "Start or stop dictating", keys: ["ctrl+Space", "mod+Space", "mod+D"],
  word: ["mod+D"], wordMac: ["mod+Space", "mod+D"], palette: true,
  run: async (app, { instruction }) => {
    if (!app.dictation) throw new Error("Dictation is not available.");
    if (instruction === undefined) await app.dictation.toggle();
    else await app.dictation.instruct(instruction);
    return "";
  },
});

const reading = (app) => app.reading.on;

action({ id: "pause_reading", title: "Pause or resume reading", keys: ["mod+shift+Space"], word: ["alt+shift+P"], wordMac: ["mod+shift+Space"], palette: true, when: reading, run: (app) => void app.reading.pause() || "" });

action({ id: "read_next", title: "Next sentence while reading", keys: ["alt+ArrowDown"], palette: true, when: reading, run: (app) => void app.reading.skip(1) || "" });

action({ id: "read_previous", title: "Previous sentence while reading", keys: ["alt+ArrowUp"], palette: true, when: reading, run: (app) => void app.reading.skip(-1) || "" });

action({ id: "read_faster", title: "Faster voice", keys: ["mod+shift+Period"], word: ["alt+shift+Period"], wordMac: ["ctrl+shift+Period"], palette: true, run: (app) => rate(app, 0.1) });

action({ id: "read_slower", title: "Slower voice", keys: ["mod+shift+Comma"], word: ["alt+shift+Comma"], wordMac: ["ctrl+shift+Comma"], palette: true, run: (app) => rate(app, -0.1) });

export default list;
