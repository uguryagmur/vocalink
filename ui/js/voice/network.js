// The user's own service on the internet: only through app.withNetwork, which
// asks before anything is sent and says who will see it.

export function throughNetwork(app, service, why, send) {
  let host = app.settings.cloud[service].url;
  try {
    host = new URL(host).host;
  } catch { /* the server says what is wrong with it */ }
  return app.withNetwork(host, why(host), send);
}
