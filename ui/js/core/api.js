// The only place where the page asks the server.

export const GONE = "VocalInk is not running. Do not reload this page: start VocalInk again and your text will be saved.";
// Its login has run out, or is from an earlier start of the program.
const LOCKED = "VocalInk no longer knows this page. Open VocalInk again from your applications, and go on there.";

// The program's secret comes after the address's #, once. Each port keeps its
// own, so no other program on this computer is sent it; a reload finds it.
const KEY = "vocalink.secret";
const given = location.hash.match(/^#s=(\w+)$/)?.[1];
if (given) {
  sessionStorage.setItem(KEY, given);
  history.replaceState(null, "", location.pathname);
}

// The parsed answer: JSON as an object, anything else (sound) as bytes.
export async function api(path, { method = "GET", json, body, keepalive } = {}) {
  const options = { method, body, keepalive, headers: { "x-vocalink": sessionStorage.getItem(KEY) ?? "" } };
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
    throw Object.assign(new Error(answer.error || (res.status === 403 ? LOCKED : `The request failed (${res.status}).`)), { code: answer.code ?? null, status: res.status, stored: answer.stored === true });
  }
  return res.headers.get("content-type")?.startsWith("application/json") ? res.json() : res.arrayBuffer();
}
