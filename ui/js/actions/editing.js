// Suggestions of the AI: asking for them, and deciding on them.

import { object, oneOf, open, subject, text } from "./base.js";

const { list, action } = subject();

const waiting = (app) => Boolean(app.editing?.active && app.editing.open);
// How the assistant may use each one; all of it can be taken back.
const add = (id, title, does, run, more = {}) => action({
  id, title, palette: true, effect: "text", ai: { does, ...(more.parameters ? { parameters: more.parameters } : {}) },
  when: open, run: async (app, args) => (await run(app, args)) || "", ...more,
});

add("edit_with_ai", "Suggest changes…", "Suggest changes to the writing, which the user accepts or rejects",
  (app, args) => void app.editing.start(args).catch(app.report), {
    parameters: object({ ruleset: text, strategy: oneOf("quick", "careful", "thorough"), target: oneOf("document", "selection", "here") }),
  });
add("next_change", "Next suggestion", "Go to the next suggested change", (app) => app.editing.next(),
  { keys: ["F8"], mac: ["mod+alt+BracketRight"], when: waiting });
add("previous_change", "Previous suggestion", "Go to the previous suggested change", (app) => app.editing.previous(),
  { keys: ["shift+F8"], mac: ["mod+alt+BracketLeft"], when: waiting });
add("accept_change", "Accept suggestion", "Accept the chosen suggested change", (app) => app.editing.accept(),
  { keys: ["mod+alt+A"], edits: true, when: waiting });
add("reject_change", "Reject suggestion", "Reject the chosen suggested change", (app) => app.editing.reject(),
  { keys: ["mod+alt+R"], edits: true, when: waiting });
add("accept_all_changes", "Accept all suggestions", "Accept every suggested change", (app) => app.editing.acceptAll(), { when: waiting });
add("reject_all_changes", "Reject all suggestions", "Reject every suggested change", (app) => app.editing.rejectAll(), { when: waiting });
add("stop_editing", "Stop suggesting changes", "Stop the suggestions and remove those not decided", (app) => app.editing.stop(),
  { when: (app) => Boolean(app.editing?.active) });
add("rulesets", "Rules for suggestions…", "Show the rules for suggested changes, to copy or change them",
  (app) => void app.show("settings/editing"), { when: undefined });

export default list;
