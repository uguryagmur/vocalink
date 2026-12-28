// The only place where the page asks the server.

export const GONE = "VocalInk is not running. Do not reload this page: start VocalInk again and your text will be saved.";

// The parsed answer: JSON as an object, anything else (sound) as bytes.
export async function api(path, { method = "GET", json, body, keepalive } = {}) {
  const options = { method, body, keepalive, headers: { "x-vocalink": "1" } };
  if (json !== undefined) {
    options.body = JSON.stringify(json);
    options.headers["content-type"] = "application/json";
  }
  let res;
  try {
    res = await fetch(path, options);
  } catch {
    // Browsers word a failed connection differently.
    throw Object.assign(new Error(GONE), { code: "gone" });
  }
  if (!res.ok) {
    const answer = await res.json().catch(() => ({}));
    throw Object.assign(new Error(answer.error || `The request failed (${res.status}).`), { code: answer.code ?? null, status: res.status });
  }
  return res.headers.get("content-type")?.startsWith("application/json") ? res.json() : res.arrayBuffer();
}
