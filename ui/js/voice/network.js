// The user's own service on the internet: only through app.withNetwork, which
// asks before anything is sent and says who will see it.

export function hostOf(app, service) {
  const url = app.settings.cloud[service].url;
  try {
    return new URL(url).host;
  } catch {
    return url; // the server says what is wrong with it
  }
}

// Null when the user says no: nothing was sent.
export function throughNetwork(app, service, why, send) {
  const host = hostOf(app, service);
  return app.withNetwork(host, why(host), send);
}
