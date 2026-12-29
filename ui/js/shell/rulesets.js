// Settings, "AI Editing": the rulesets, and where suggestions still wait.

import { dialog } from "../core/dialogs.js";
import { h } from "../core/dom.js";

const LEVELS = [["mistakes", "Only mistakes"], ["light", "Also clumsy sentences"], ["free", "Also order and rhythm in a paragraph"]];
const MOST = 4000;

// `show(doc)` opens a document with its suggestions.
export function rulesetSection(app, { show }) {
  const box = h("div", { class: "rulesets" });
  // The one whose name is being typed.
  let renaming = null;

  const button = (label, about, onclick, more = {}) => h("button", {
    type: "button", "aria-label": `${label}: ${about}`, "data-do": label, ...more,
    onclick: () => Promise.resolve(onclick()).catch(app.report),
  }, label);

  const fields = ({ name, about, text, level }) => ({ name, about, text, level });
  const save = (r, part) => app.api(`/api/rulesets/${encodeURIComponent(r.id)}`, { method: "PUT", json: part });
  const create = (r) => app.api("/api/rulesets", { method: "POST", json: r });

  // `focus`: [ruleset id, button] to give the keyboard to.
  async function draw(focus) {
    const { rulesets, jobs } = await app.api("/api/editing");
    const names = new Set(rulesets.map((r) => r.name));
    const free = (name) => {
      for (let i = 1; ; i++) {
        const next = `${name} (copy${i > 1 ? " " + i : ""})`;
        if (!names.has(next)) return next;
      }
    };
    const row = (r) => {
      const name = renaming === r.id
        ? h("input", { type: "text", value: r.name, maxlength: "80", "aria-label": `New name for ${r.name}` })
        : h("b", { dir: "auto" }, r.name);
      if (renaming === r.id) {
        let finished = false;
        const finish = async (keep) => {
          if (finished) return;
          finished = true;
          renaming = null;
          const next = name.value.trim();
          if (keep && next && next !== r.name) await save(r, { name: next });
          await draw(keep === null ? null : [r.id, "Rename"]);
        };
        name.onkeydown = (e) => {
          if (e.key !== "Enter" && e.key !== "Escape") return;
          e.preventDefault();
          e.stopPropagation();
          finish(e.key === "Enter").catch(app.report);
        };
        // Going elsewhere keeps the name, and the keyboard where it went.
        name.onblur = () => name.isConnected && finish(true).catch(app.report);
      }
      return h("li", { "data-id": r.id },
        h("div", { class: "about" }, name, h("small", { dir: "auto" }, r.about)),
        h("div", { class: "actions" },
          button("Copy", r.name, async () => {
            const made = await create({ ...fields(r), name: free(r.name) });
            await draw([made.id, "Rename"]);
          }),
          button("Rename", r.name, async () => {
            renaming = r.id;
            await draw();
          }),
          button("Change", r.name, () => edit(r)),
          r.shipped
            ? r.changed && button("Put back", r.name, async () => {
              const before = fields(r);
              await app.api(`/api/rulesets/${encodeURIComponent(r.id)}`, { method: "DELETE" });
              await draw([r.id, "Change"]);
              app.message(`“${r.name}” is as VocalInk shipped it.`, {
                actions: [{ label: "Undo", run: async () => (await save(r, before), draw()) }],
              });
            })
            : button("Delete", r.name, async () => {
              const gone = await app.api(`/api/rulesets/${encodeURIComponent(r.id)}`, { method: "DELETE" });
              await draw([null, "New"]);
              app.message(`Deleted the rules “${r.name}”.`, {
                actions: [{ label: "Undo", run: async () => (await create({ id: gone.id, ...fields(gone) }), draw()) }],
              });
            }, { class: "danger-text" })));
    };
    box.replaceChildren(
      h("p", { class: "muted" }, "Rules say what the assistant may suggest. Changes you accept are yours; the text never changes by itself."),
      h("ul", {}, rulesets.map(row)),
      h("button", { type: "button", "data-do": "New", onclick: () => edit(null).catch(app.report) }, "New rules…"),
      ...(jobs.length ? [h("h3", {}, "Suggestions waiting"), h("ul", {}, jobs.map((j) => h("li", {},
        h("div", { class: "about" }, h("b", { dir: "auto" }, j.title || "Untitled"),
          h("small", {}, ["waiting", "running"].includes(j.state) ? "Still being read" : `${j.open} to decide on`)),
        h("div", { class: "actions" }, button("Show", j.title || "Untitled", async () => {
          box.closest("dialog")?.close();
          await show(j.doc);
        })))))] : []));
    const field = box.querySelector("li input");
    if (field) return void (field.focus(), field.select());
    if (focus) box.querySelector(`${focus[0] ? `li[data-id="${CSS.escape(focus[0])}"] ` : ""}[data-do="${focus[1]}"]`)?.focus();
  }

  async function edit(r) {
    const title = r ? "Change the rules" : "New rules";
    const saved = await dialog({ title, className: "ask sheet editing" }, (el, close) => {
      const name = h("input", { type: "text", id: "rules-name", value: r?.name || "", required: true, maxlength: "80", autofocus: true });
      const about = h("input", { type: "text", id: "rules-about", value: r?.about || "", maxlength: "200" });
      const text = h("textarea", { id: "rules-text", rows: "10", required: true, maxlength: String(MOST) });
      text.value = r?.text || "";
      const level = h("select", { id: "rules-level" }, LEVELS.map(([value, label]) => h("option", { value }, label)));
      level.value = r?.level || "light";
      el.append(h("form", {
        // What was written stays on the screen until it is stored.
        onsubmit: async (e) => {
          e.preventDefault();
          const store = el.querySelector("button[type=submit]");
          if (store.disabled) return;
          store.disabled = true;
          const made = { name: name.value.trim(), about: about.value.trim(), text: text.value, level: level.value };
          try {
            close(await (r ? save(r, made) : create(made)));
          } catch (e) {
            app.report(e);
            store.disabled = false;
          }
        },
      },
        h("h2", {}, title),
        h("label", { for: "rules-name" }, "Name"), name,
        h("label", { for: "rules-about" }, "In one sentence, what for"), about,
        h("label", { for: "rules-level" }, "How far the changes may go"), level,
        h("label", { for: "rules-text" }, "What to change and what to leave alone"), text,
        h("div", { class: "buttons" }, h("button", { type: "button", onclick: () => close() }, "Cancel"),
          h("button", { type: "submit", class: "primary" }, "Save"))));
    });
    if (!saved) return;
    await draw([saved.id, "Change"]);
  }

  draw().catch(app.report);
  return box;
}
