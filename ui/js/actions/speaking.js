// Dictating and reading aloud.

import { optionOf, valueFor } from "../core/options.js";
import {
  asks, nothing, object, onTarget, open, named, subject, text,
} from "./base.js";

const { list, action } = subject();

// Reading ends by itself; "Undone" would then not be true.
const ifReading = (app, back) => () => (app.reading.on ? void back() : "Reading has ended.");

action({
  id: "read_aloud", effect: "view",
  would: ({ target }) => (target ? `Read ${named(target)} aloud` : "Read aloud"), title: "Read aloud from here", keys: ["mod+4"], word: ["alt+shift+4"], wordMac: ["ctrl+shift+4"], palette: true, when: open,
  voice: { description: "Read part of the text to the user.", parameters: onTarget() },
  variants: ["sentence", "paragraph", "chapter", "here", "selection"].flatMap((scope, i) => scope === "here" ? [] :
    // ⌥ types [ ] | \\ on many Mac keyboards, so there it is ⌃.
    [{ title: `Read aloud: ${scope}`, keys: ["mod+" + (i + 1)], word: ["alt+shift+" + (i + 1)], wordMac: ["ctrl+shift+" + (i + 1)], args: { scope } }]),
  revert: (app) => ifReading(app, () => app.reading.stop()),
  run: async (app, { target, scope = "here" }, voice) => {
    if (!app.reading) throw new Error("Reading aloud is not available.");
    await app.reading.start(target ? app.editor.resolve(target) : scope);
    return app.reading.on ? "Reading aloud" : nothing(voice, "There was nothing to read.");
  },
});

action({
  id: "stop_reading", effect: "view",
  would: () => "Stop reading", title: "Stop reading", keys: ["Escape", "mod+Period"], palette: true,
  voice: { description: "Stop reading aloud.", parameters: object() },
  when: (app) => app.reading.on,
  run: (app) => void app.reading.stop() || "",
});

action({
  id: "stop_dictating", effect: "view",
  would: () => "Stop dictating", title: "Stop dictating", palette: true,
  voice: { description: "Stop listening: the user is done dictating.", parameters: object() },
  when: (app) => app.dictation.on,
  revert: (app) => () => app.dictation.start(),
  run: (app) => void app.dictation.stop() || "Stopped listening",
});

action({
  id: "answer", effect: "view",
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
  word: ["mod+D"], wordMac: ["mod+Space", "mod+D"], palette: true, effect: "view", ai: { as: "stop_dictating" },
  run: async (app, { instruction }) => {
    if (!app.dictation) throw new Error("Dictation is not available.");
    if (instruction === undefined) await app.dictation.toggle();
    else await app.dictation.instruct(instruction);
    return "";
  },
});

// At the end of the scale it stays there.
async function rate(app, value) {
  const option = optionOf("rate");
  await option.set(app, await valueFor(app, option, value).catch(() => option.get(app)));
  return `Voice speed ${(+option.get(app)).toFixed(1)}`;
}

const reading = (app) => app.reading.on;

action({ id: "pause_reading", title: "Pause or resume reading", keys: ["mod+shift+Space"], word: ["alt+shift+P"], wordMac: ["mod+shift+Space"], palette: true, when: reading, effect: "view",
  ai: { does: "Pause reading aloud, or go on with it." }, revert: (app) => ifReading(app, () => app.reading.pause()), run: (app) => void app.reading.pause() || "" });

action({ id: "read_next", title: "Next sentence while reading", keys: ["alt+ArrowDown"], palette: true, when: reading, effect: "view", ai: { does: "While reading aloud: on to the next sentence." }, run: (app) => void app.reading.skip(1) || "" });

action({ id: "read_previous", title: "Previous sentence while reading", keys: ["alt+ArrowUp"], palette: true, when: reading, effect: "view", ai: { does: "While reading aloud: back to the sentence before." }, run: (app) => void app.reading.skip(-1) || "" });

action({ id: "read_faster", title: "Faster voice", keys: ["mod+shift+Period"], word: ["alt+shift+Period"], wordMac: ["ctrl+shift+Period"], palette: true, effect: "view", ai: { as: "set_option", args: { option: "rate", value: "faster" } }, run: (app) => rate(app, "faster") });

action({ id: "read_slower", title: "Slower voice", keys: ["mod+shift+Comma"], word: ["alt+shift+Comma"], wordMac: ["ctrl+shift+Comma"], palette: true, effect: "view", ai: { as: "set_option", args: { option: "rate", value: "slower" } }, run: (app) => rate(app, "slower") });

export default list;
