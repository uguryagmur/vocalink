// Earlier versions of the document.

import { dialog } from "../core/dialogs.js";
import { h } from "../core/dom.js";

export async function showVersions(app) {
  const doc = app.docs.current;
  if (!doc) return;
  if (!(await app.docs.flush(doc.id))) return;
  const versions = await app.api(`/api/docs/${doc.id}/versions`);
  await dialog({ title: "Earlier versions", className: "ask versions" }, (el, close) => {
    const restore = (v) => async () => {
      try {
        if (!(await app.quietVoice(doc.id)) || !(await app.docs.flush(doc.id))) return;
        await app.docs.adopt(await app.api(`/api/docs/${doc.id}/versions/${v}`, { method: "POST" }));
        close();
        app.message("Restored. What was here before is in the versions too.", { kind: "done" });
      } catch (e) {
        app.report(e);
      }
    };
    el.append(
      h("h2", {}, "Earlier versions"),
      versions.length
        ? h("ul", {}, versions.map((v) => h("li", {}, h("button", { onclick: restore(v) }, "Restore " + new Date(+v).toLocaleString()))))
        : h("p", {}, "No earlier versions yet. One is kept every 10 minutes of writing."),
      h("div", { class: "buttons" }, h("button", { autofocus: true, onclick: () => close() }, "Close")));
  });
}
