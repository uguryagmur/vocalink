// Where the cursor was: a document opened again shows the place where somebody
// stopped writing. Only numbers are kept, never words.

const PAUSE = 1000, MOST = 50;

export function createPlaces(app) {
  // Documents that were shown since the page was loaded: the editor knows theirs.
  const seen = new Set();
  let timer = 0;

  const places = () => {
    try {
      return Object.entries(JSON.parse(app.prefs.get("places")) || {});
    } catch {
      return [];
    }
  };

  function keep() {
    timer = 0;
    const id = app.docs.current?.id;
    if (!seen.has(id)) return;
    const all = places(), at = app.editor.place();
    const others = all.filter(([key]) => key !== id);
    if (String(all.find(([key]) => key === id)?.[1]) === String(at)) return;
    app.prefs.set("places", JSON.stringify(Object.fromEntries([...others, [id, at]].slice(-MOST))));
  }

  app.on("selection", () => (timer ||= setTimeout(keep, PAUSE)));
  app.on("document", (id) => {
    if (!id || seen.has(id)) return;
    seen.add(id);
    const at = places().find(([key]) => key === id)?.[1];
    if (Array.isArray(at) && at.some(Boolean)) app.editor.goTo(at);
  });
}
