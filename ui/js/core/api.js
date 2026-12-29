// The only place where the page asks the server.

export const GONE = "VocalInk is not running. Do not reload this page: start VocalInk again and your text will be saved.";
// The program was started again since, and has another secret.
const LOCKED = "VocalInk no longer knows this page. Open VocalInk again from your applications. If this message stays, copy your text into the new window.";

// The program's secret comes after the address's #, once. Each port keeps its
// own, so no other program on this computer is sent it; a reload finds it.
const KEY = "vocalink.secret";
let secret = sessionStorage.getItem(KEY) ?? "";
// Whether it worked the last time, and whether it came with this page's address.
let good = false, fresh = false;
const given = location.hash.match(/^#s=(\w+)$/)?.[1];
if (given) {
  fresh = true;
  sessionStorage.setItem(KEY, (secret = given));
  history.replaceState(null, "", location.pathname);
}

// After a new start of the program the other tabs of this address, which may hold
// unsaved words, get its secret from the new one. Only from tab to tab: nothing is
// stored for it.
const tabs = new BroadcastChannel("vocalink");
const renewed = new Set();
// Runs `fn` whenever this page got a new secret.
export const onRenewed = (fn) => void renewed.add(fn);
tabs.onmessage = ({ data }) => {
  if (data.ask) return void (good && tabs.postMessage({ secret }));
  // Another old tab may answer too; what works here is not given up for that.
  if (!data.secret || data.secret === secret || (good && !data.fresh)) return;
  sessionStorage.setItem(KEY, (secret = data.secret));
  for (const fn of [...renewed]) fn();
};

// A new secret is only passed on once it has worked: anybody can make an address.
function worked(used) {
  if (used !== secret) return;
  good = true;
  if (fresh) tabs.postMessage({ secret, fresh: true });
  fresh = false;
}

// Asks the other tabs for a secret that is not `used`. False: none has one.
const PATIENCE = 400, TRIES = 5;
function another(used) {
  if (used !== secret) return Promise.resolve(true);
  good = false;
  return new Promise((done) => {
    const answer = (found) => {
      clearTimeout(timer);
      renewed.delete(got);
      done(found);
    };
    const got = () => answer(true);
    const timer = setTimeout(() => answer(false), PATIENCE);
    renewed.add(got);
    tabs.postMessage({ ask: true });
  });
}

// The parsed answer: JSON as an object, anything else (sound) as bytes.
export async function api(path, { method = "GET", json, body, keepalive } = {}) {
  const options = { method, body, keepalive, headers: {} };
  if (json !== undefined) {
    options.body = JSON.stringify(json);
    options.headers["content-type"] = "application/json";
  }
  for (let tries = 1; ; tries++) {
    const used = secret;
    options.headers["x-vocalink"] = used;
    let res;
    try {
      res = await fetch(path, options);
    } catch {
      // Browsers word a failed connection differently.
      throw Object.assign(new Error(GONE), { code: "gone" });
    }
    const answer = res.ok ? null : await res.json().catch(() => ({}));
    // A refusal without a word is that of the door, before anything was done.
    const locked = res.status === 403 && !answer.error;
    if (locked && tries < TRIES && await another(used)) continue;
    if (!locked) worked(used);
    if (!res.ok) {
      throw Object.assign(new Error(answer.error || (locked ? LOCKED : `The request failed (${res.status}).`)),
        { code: locked ? "locked" : answer.code ?? null, status: res.status, stored: answer.stored === true });
    }
    return res.headers.get("content-type")?.startsWith("application/json") ? res.json() : res.arrayBuffer();
  }
}
