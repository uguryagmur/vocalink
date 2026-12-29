// Which model answers. In core: the page also works without its voice.

// The assistant that answers: "cloud", "off", or the id of a downloaded model
// ("" when there is none). Settings show it and questions go to it.
export function assistantInUse(app) {
  const wanted = app.prefs.get("assistant");
  if (wanted === "off" || wanted === "cloud") return wanted;
  // The program lists the best first.
  const ready = (app.engines?.assistant || []).filter((m) => m.downloaded);
  const found = ready.find((m) => m.id === wanted) || ready.find((m) => m.id === app.engines?.recommended?.assistant) ||
    ready.find((m) => m.fit !== "too_big");
  return found?.id || "";
}
