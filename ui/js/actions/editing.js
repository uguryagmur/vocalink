// Suggestions of the AI: asking for them, deciding on them, and their rules.

import { TARGET, backToDocument, object, oneOf, open, quoted, sameAs, span, stateOf, subject, text } from "./base.js";

const { list, action } = subject();

const waiting = (app) => Boolean(app.editing?.active && app.editing.open);
// How the assistant may use each one; all of it can be taken back.
const add = (id, title, does, run, { parameters, ...more } = {}) => action({
  id, title, palette: true, effect: "view", ai: { does, ...(parameters ? { parameters } : {}) },
  when: open, run: async (app, args, voice) => (await run(app, args, voice)) || "", ...more,
});

const names = async (app) => (await app.api("/api/editing")).rulesets.map((r) => r.name);

add("edit_with_ai", "Suggest changes…", "Proofread or edit: suggest changes one by one, which the user accepts or rejects.",
  (app, { target, ...args }) => {
    // A piece of the text is selected: the user sees which, and may still choose.
    if (target?.unit && target.unit !== "document") {
      app.editor.select(span(app, target));
      target = "selection";
    } else if (target?.unit) target = "document";
    void app.editing.start({ ...args, target }).catch(app.report);
  }, {
    revert: (app) => {
      const { from, to } = stateOf(app), back = backToDocument(app);
      return async () => (await back(), app.editor.select({ from, to }));
    },
    parameters: async (app, cloud) => object({ ruleset: cloud ? text : oneOf(...await names(app)), strategy: oneOf("quick", "careful", "thorough"), target: TARGET }),
  });
add("next_change", "Next suggestion", "Go to the next suggested change.", (app) => app.editing.next(),
  { keys: ["F8"], mac: ["mod+alt+BracketRight"], when: waiting });
add("previous_change", "Previous suggestion", "Go to the previous suggested change.", (app) => app.editing.previous(),
  { keys: ["shift+F8"], mac: ["mod+alt+BracketLeft"], when: waiting });

// Rejecting is a step of the history that leaves the text as it is, so its Undo is
// not found by comparing texts. `after`: the page as this left it.
const decide = (all, how) => async (app, args, voice) => {
  const before = app.editing.open;
  const said = await app.editing[how + (all ? "All" : "")]();
  if (app.editing.open === before) return voice ? "This is the suggestion. Say it again to decide" : "";
  args.after = [stateOf(app).doc, app.editor.decided];
  return voice ? said || (how === "accept" ? "Accepted the suggestion" : "Rejected the suggestion") : "";
};
const unreject = (app, args) => () => {
  if (!args.after) return;
  if (!sameAs(app, ...args.after)) throw new Error("the page was changed since");
  app.editor.undo();
};
add("accept_change", "Accept suggestion", "Accept the chosen suggested change.", decide(false, "accept"),
  { keys: ["mod+alt+A"], edits: true, when: waiting, effect: "text" });
add("reject_change", "Reject suggestion", "Reject the chosen suggested change.", decide(false, "reject"),
  { keys: ["mod+alt+R"], edits: true, when: waiting, history: true, effect: "document", on: "document", revert: unreject });
add("accept_all_changes", "Accept all suggestions", "Accept every suggested change.", decide(true, "accept"), { when: waiting, effect: "text" });
add("reject_all_changes", "Reject all suggestions", "Reject every suggested change.", decide(true, "reject"), { when: waiting, history: true, effect: "document", on: "document", revert: unreject });
add("stop_editing", "Stop suggesting changes", "Stop the suggestions and remove those not decided.", async (app, args, voice) => {
  // It asks when some are still open.
  await app.editing.stop();
  return voice ? (app.editing.active ? "The suggestions stay" : "Stopped the suggestions") : "";
}, { effect: "document", when: (app) => Boolean(app.editing?.active) });
add("rulesets", "Rules for suggestions…", "Show the rules for suggested changes, to look at or change them.",
  (app) => void app.show("settings/editing"), { when: undefined });

// ------------------------------------------------------------------ their rules

// What the buttons of the settings do. They have no key and are not in the palette:
// without a name there is nothing they could act on.
const rules = (id, title, does, properties, required, run, confirm) => add(id, title, does, async (app, args) => {
  const all = (await app.api("/api/editing")).rulesets;
  const said = await run(app, args, all);
  // The settings show them, if they are open.
  app.emit("settings");
  return said;
}, {
  palette: false, when: undefined, parameters: object(properties, required), confirm,
  revert: (app, args) => async () => {
    if (!args.back) return;
    await args.back();
    app.emit("settings");
  },
});
const create = (app, json) => app.api("/api/rulesets", { method: "POST", json });
const change = (app, r, json) => app.api(`/api/rulesets/${encodeURIComponent(r.id)}`, { method: "PUT", json });
const remove = (app, r) => app.api(`/api/rulesets/${encodeURIComponent(r.id)}`, { method: "DELETE" });
const fields = ({ name, about, text, level }) => ({ name, about, text, level });
const LEVEL = { ...oneOf("mistakes", "light", "free"), description: "how far changes may go" };

function named(all, name) {
  const wanted = String(name || "").trim().toLocaleLowerCase();
  const exact = all.filter((r) => r.name.toLocaleLowerCase() === wanted);
  const found = exact.length ? exact : all.filter((r) => wanted && r.name.toLocaleLowerCase().includes(wanted));
  if (found.length !== 1) throw new Error(`Say which rules: ${all.map((r) => quoted(r.name)).join(", ")}.`);
  return found[0];
}
// Two with one name could not be told apart by voice.
function free(all, name) {
  if (all.some((r) => r.name.toLocaleLowerCase() === name.trim().toLocaleLowerCase())) throw new Error(`There are rules called ${quoted(name)} already.`);
  return name.trim();
}

rules("make_rules", "Make new rules for suggestions", "Make new rules for suggested changes: a name and what to change.",
  { name: text, rules: text, level: LEVEL }, ["name", "rules"], async (app, args, all) => {
    const made = await create(app, { name: free(all, args.name || ""), about: "", text: args.rules, level: args.level || "light" });
    args.back = () => remove(app, made);
    return `Made the rules ${quoted(made.name)}`;
  });
rules("copy_rules", "Copy rules for suggestions", "Copy the rules for suggested changes with this name.",
  { name: text, new_name: text }, ["name"], async (app, args, all) => {
    const from = named(all, args.name);
    let name = args.new_name?.trim();
    for (let i = 1; !name; i++) {
      const next = `${from.name} (copy${i > 1 ? " " + i : ""})`;
      if (!all.some((r) => r.name === next)) name = next;
    }
    const made = await create(app, { ...fields(from), name: free(all, name) });
    args.back = () => remove(app, made);
    return `Copied the rules ${quoted(from.name)} as ${quoted(made.name)}`;
  });
rules("change_rules", "Rename or change rules for suggestions", "Rename the rules for suggested changes with this name, or change what they say.",
  { name: text, new_name: text, rules: text, level: LEVEL }, ["name"], async (app, args, all) => {
    const old = named(all, args.name);
    const name = args.new_name?.trim();
    const part = { ...(name && name !== old.name ? { name: free(all.filter((r) => r !== old), name) } : {}), ...(args.rules?.trim() ? { text: args.rules } : {}), ...(args.level ? { level: args.level } : {}) };
    if (!Object.keys(part).length) throw new Error("Say the new name or what the rules should say.");
    await change(app, old, part);
    args.back = () => (old.shipped && !old.changed ? remove(app, old) : change(app, old, fields(old)));
    return part.name ? `Renamed the rules ${quoted(old.name)} to ${quoted(part.name)}` : `Changed the rules ${quoted(old.name)}`;
  });
rules("delete_rules", "Delete rules for suggestions", "Delete the rules for suggested changes with this name, or put shipped ones back.",
  { name: text }, ["name"], async (app, args, all) => {
    const old = named(all, args.name);
    if (old.shipped && !old.changed) throw new Error(`The rules ${quoted(old.name)} came with VocalInk and stay.`);
    await remove(app, old);
    args.back = () => (old.shipped ? change(app, old, fields(old)) : create(app, { id: old.id, ...fields(old) }));
    return old.shipped ? `The rules ${quoted(old.name)} are as VocalInk shipped them` : `Deleted the rules ${quoted(old.name)}`;
  }, async (app, args) => {
    const old = named((await app.api("/api/editing")).rulesets, args.name);
    if (old.shipped) return old.changed ? `Put the rules “${old.name}” back as VocalInk shipped them?` : "";
    return `Delete the rules “${old.name}”?`;
  });

export default list;
