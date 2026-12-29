#!/usr/bin/env python3
"""How the browser tests show the program's secret, and the check that the page
keeps it:  python tests/ui/session.py

The page gets the secret after the address's # and sends it as a header. What a
test asks for itself, past the page, needs the header too: `sign_in`."""


def headers(key):
    return {"x-vocalink": key}


def sign_in(context, url):
    """`context.request` shows the secret in `url` (".../?k=SECRET"). The page's
    own requests are left alone: it has to manage by itself."""
    key = url.partition("?k=")[2]
    request = context.request
    for name in ("get", "post", "put", "patch", "delete"):
        def signed(to, _send=getattr(request, name), **options):
            options["headers"] = {**(options.get("headers") or {}), **headers(key)}
            return _send(to, **options)

        setattr(request, name, signed)


def main():
    import shutil, sys, tempfile
    from pathlib import Path

    from playwright.sync_api import sync_playwright

    from run import address, check, equal, failed, start_server

    tmp = Path(tempfile.mkdtemp(prefix="vocalink-session-"))
    server, port = start_server(tmp)
    key = (tmp / "data" / "session").read_text()
    base = address(port)
    try:
        with sync_playwright() as pw:
            browser = pw.chromium.launch()
            context = browser.new_context()
            equal("nothing without the secret", context.request.get(base + "/api/docs").status, 403)
            sign_in(context, f"{base}/?k={key}")
            equal("a signed request", context.request.get(base + "/api/docs").status, 200)
            page = context.new_page()
            page.goto(f"{base}/?k={key}")
            page.wait_for_selector("body[data-ready]")
            equal("the address is cleared", page.url, base + "/")
            equal("no cookie", context.cookies(), [])
            page.reload()
            page.wait_for_selector("body[data-ready]")
            check("a reload finds the secret", page.evaluate("app.api('/api/docs').then(Array.isArray)"))
            browser.close()
    finally:
        server.kill()
        server.wait()
        shutil.rmtree(tmp, ignore_errors=True)
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
