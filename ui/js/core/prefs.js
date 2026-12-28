// Looks and habits, kept in the browser. The keys of the old page stay readable.

const PREFIX = "vocalink.";

export const prefs = {
  get: (key) => localStorage.getItem(PREFIX + key) ?? undefined,
  set(key, value) {
    if (value === null || value === undefined) localStorage.removeItem(PREFIX + key);
    else localStorage.setItem(PREFIX + key, value);
  },
};
