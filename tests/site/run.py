#!/usr/bin/env python3
"""Browser tests of the website. Needs Python Playwright (with Chromium) and a
built target/release/vocalink:  python tests/site/run.py

The site is served as GitHub Pages does, under /vocalink/. The program is run
with temporary folders only to compare the model picker with it."""

import functools, http.server, json, os, re, socket, subprocess, sys, tempfile, threading, time, traceback, urllib.request
from pathlib import Path
from urllib.parse import urlparse

from playwright.sync_api import sync_playwright

import models

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
SITE = ROOT / "site"
BINARY = ROOT / "target" / "release" / "vocalink"
RELEASE = "https://github.com/uguryagmur/vocalink/releases/latest/download/"
AGENTS = {
    "mac": "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Safari/605.1.15",
    "linux": "Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0",
    "windows": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) Chrome/140.0 Safari/537.36",
    "android": "Mozilla/5.0 (Linux; Android 15; Pixel 9) Chrome/140.0 Mobile Safari/537.36",
    "linux-arm": "Mozilla/5.0 (X11; Linux aarch64) Chrome/140.0 Safari/537.36",
}
failed = []


def check(name, ok, extra=""):
    print(("PASS " if ok else "FAIL ") + name + ("" if ok else f"  [{extra}]"), flush=True)
    if not ok:
        failed.append(name)


def equal(name, got, want):
    check(name, got == want, f"got {got!r}, wanted {want!r}")


class Quiet(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def translate_path(self, path):
        # Only what is under /vocalink/ exists, so an absolute link would fail.
        if not path.startswith("/vocalink/"):
            return str(SITE / "no such file")
        return super().translate_path(path[len("/vocalink"):])


def serve():
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(Quiet, directory=str(SITE)))
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return f"http://127.0.0.1:{server.server_port}/vocalink/"


class Visit:
    """One visitor, with what the browser complained about and asked for."""

    def __init__(self, browser, url, **context):
        self.context = browser.new_context(**context)
        self.page = self.context.new_page()
        self.errors, self.foreign = [], []
        host = urlparse(url).netloc
        self.page.on("console", lambda m: m.type in ("error", "warning") and self.errors.append(m.text))
        self.page.on("pageerror", lambda e: self.errors.append(str(e)))
        self.page.on("response", lambda r: r.status >= 400 and self.errors.append(f"{r.status} {r.url}"))
        self.page.on("request", lambda r: urlparse(r.url).netloc != host and self.foreign.append(r.url))
        self.page.goto(url)
        self.page.wait_for_load_state("networkidle")

    def close(self, name):
        equal(f"{name}: no console errors", self.errors, [])
        equal(f"{name}: nothing from another host", self.foreign, [])
        self.context.close()


def wide(page):
    return page.evaluate("document.documentElement.scrollWidth - document.documentElement.clientWidth")


# ------------------------------------------------------------------ tests

def files(browser, url):
    visit = Visit(browser, url)
    page = visit.page
    links = page.eval_on_selector_all(
        "[href], [src], [srcset]", "els => els.map(e => e.getAttribute('href') || e.getAttribute('src') || e.getAttribute('srcset'))")
    links += page.eval_on_selector_all("meta[property='og:image']", "els => els.map(e => e.content)")
    ids = set(page.eval_on_selector_all("[id]", "els => els.map(e => e.id)"))
    missing = []
    for link in links:
        link = link.replace("https://uguryagmur.github.io/vocalink/", "")
        if link.startswith("#"):
            if link[1:] not in ids:
                missing.append(link)
        elif not link.startswith("https://") and link != "./":
            path = link.split("#")[0]
            if path.startswith("/") or not (SITE / path).is_file():
                missing.append(link)
    equal("every relative link and anchor leads somewhere", missing, [])
    for sheet in SITE.rglob("*.css"):
        for target in re.findall(r"url\(([^)]*)\)", sheet.read_text()):
            check(f"{sheet.name}: url({target}) exists", (sheet.parent / target.strip("\"'")).is_file())

    # The downloads must be named as the release makes them.
    released = (ROOT / ".github/workflows/release.yml").read_text() + (ROOT / "linux/package.sh").read_text()
    names = {link[len(RELEASE):] for link in links if link.startswith(RELEASE)}
    equal("download names", names, {"VocalInk-macos-arm64.zip", "VocalInk-linux-x86_64.tar.gz", "SHA256SUMS"})
    check("the release makes every download", all(n.replace("VocalInk-linux-x86_64", "$name") in released
                                                  or n in released for n in names), names)

    text = page.content()
    check("the old slogan is gone", "AI for Authors" not in text)
    check("says it loads nothing from others", "This page loads nothing from anyone else" in text)
    size = sum(f.stat().st_size for f in SITE.rglob("*") if f.is_file() and not f.name.startswith("app-"))
    check("under 300 KB without pictures of the app", size < 300_000, size)
    if (SITE / "img/app-light.png").exists():
        check("the app's picture is on the page", page.locator(".shot img").count() == 1)
    visit.close("page")


def widths(browser, url):
    for script in (True, False):
        for width in (360, 768, 1440):
            for scheme in ("light", "dark"):
                name = f"{width} {scheme}{'' if script else ' without JavaScript'}"
                visit = Visit(browser, url, viewport={"width": width, "height": 800}, color_scheme=scheme,
                              java_script_enabled=script)
                equal(f"{name}: no horizontal scrolling", wide(visit.page), 0)
                visit.close(name)


def without_script(browser, url):
    visit = Visit(browser, url, java_script_enabled=False)
    page = visit.page
    check("without JS: both downloads", page.locator(".button:visible").count() == 2)
    check("without JS: the demo's text", page.locator(".story").inner_text().startswith("The keeper"))
    check("without JS: no dead controls", not page.locator("#demo-toggle, .picker, .picks, .other-system").locator("visible=true").count())
    check("without JS: the models are still explained", "8 GB" in page.locator("#computer").inner_text())
    visit.close("without JS")


def systems(browser, url):
    wanted = {"mac": ["mac"], "linux": ["linux"], "windows": [], "android": [], "linux-arm": []}
    for system, buttons in wanted.items():
        visit = Visit(browser, url, user_agent=AGENTS[system])
        page = visit.page
        shown = page.eval_on_selector_all(".button", "els => els.filter(e => !e.hidden).map(e => e.dataset.system)")
        equal(f"{system}: download buttons", shown, buttons)
        equal(f"{system}: told to build it", page.locator(".other-system").is_visible(), not buttons)
        page.click(".all-systems")
        equal(f"{system}: all downloads on request", page.locator(".button:visible").count(), 2)
        visit.close(system)
    visit = Visit(browser, url, user_agent=AGENTS["mac"], has_touch=True)
    visit.page.add_init_script("Object.defineProperty(navigator, 'maxTouchPoints', {get: () => 5})")
    visit.page.reload()
    equal("iPad: no download", visit.page.locator(".button:visible").count(), 0)
    visit.close("iPad")


def sheet(page):
    return page.locator(".sheet").inner_html()


def demo(browser, url):
    visit = Visit(browser, url)
    page = visit.page
    before = sheet(page)
    page.wait_for_timeout(700)
    check("the demo runs", sheet(page) != before)
    page.click("#demo-toggle")
    page.wait_for_timeout(300)
    before = sheet(page)
    page.wait_for_timeout(1000)
    equal("the demo pauses", sheet(page), before)
    equal("the button offers to play", page.inner_text("#demo-toggle"), "Play")
    page.click("#demo-toggle")
    page.wait_for_timeout(700)
    check("the demo goes on", sheet(page) != before)
    page.wait_for_selector(".s.struck", timeout=30_000)
    check("the last three sentences are struck", page.locator(".s.struck").count() == 3)
    page.wait_for_selector(".doc-title.big-title", timeout=15_000)
    page.wait_for_selector(".doc-title:not(.big-title)", timeout=15_000)
    page.wait_for_selector(".s.gone", state="detached", timeout=15_000)
    check("the demo strikes, enlarges and undoes", True)
    visit.close("demo")

    visit = Visit(browser, url, reduced_motion="reduce")
    before = sheet(visit.page)
    visit.page.wait_for_timeout(1000)
    equal("reduced motion: the demo stands still", sheet(visit.page), before)
    check("reduced motion: nothing to pause", not visit.page.locator("#demo-toggle").is_visible())
    visit.close("reduced motion")


def markdown(browser, url):
    visit = Visit(browser, url)
    page = visit.page
    raw = lambda: page.eval_on_selector_all(".md .raw", "els => els.filter(e => !e.hidden).map(e => e.textContent)")
    equal("one raw line", raw(), ["The sea had turned *the colour of slate*."])
    page.click(".md .line >> nth=0")
    equal("the clicked line is raw", raw(), ["# Night watch"])
    page.keyboard.press("ArrowDown")
    equal("the arrow keys move", raw(), ["The lamp was **already warm**."])
    visit.close("markdown")


def pick(page, gb, lang, mac):
    return page.evaluate(
        """async ([gb, lang, mac]) => {
            const { models } = await (await fetch("models.json")).json();
            const { speech, assistant } = recommend(models, lang, gb, mac);
            return [speech?.id ?? null, assistant?.id ?? null];
        }""", [gb, lang, mac])


def recommended(gb, lang, tmp):
    """What the program itself suggests on a computer with this much memory."""
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        port = s.getsockname()[1]
    server = subprocess.Popen(
        [BINARY, "--port", str(port), "--data", tmp / "data", "--models", tmp / "models", "--no-open"],
        env={**os.environ, "VOCALINK_MEMORY_GB": str(gb)}, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    try:
        line = server.stdout.readline()
        key = re.search(r"\?k=(\w+)", line)[1]
        answers = {}
        for code in lang:
            request = urllib.request.Request(f"http://127.0.0.1:{port}/api/engines?lang={code}",
                                             headers={"Host": f"localhost:{port}", "Cookie": f"vocalink-{port}={key}"})
            with urllib.request.urlopen(request) as answer:
                got = json.load(answer)["recommended"]
            answers[code] = [got["speech"], got["assistant"]]
        return answers
    finally:
        server.kill()
        server.wait()


def picker(browser, url):
    equal("models.json matches the program (python3 tests/site/models.py)",
          json.loads(models.OUT.read_text(encoding="utf-8")), models.build(BINARY))
    listed = [l["code"] for l in models.build(BINARY)["languages"]]
    equal("the page lists the program's languages",
          re.findall(r'<li lang="(\w+)"', (SITE / "index.html").read_text()), listed)

    visit = Visit(browser, url, user_agent=AGENTS["linux"])
    page = visit.page
    # A Mac asks the program's Mac rules, which only run on a Mac: the table of
    # src/models/fit.rs instead.
    for gb, lang, want in [(8, "en", ["cohere-transcribe-2.0-nano", "qwen3.5-2b"]),
                           (24, "tr", ["whisper-large-v3", "qwen3.5-9b"]),
                           (32, "ru", ["gigaam-multilingual-v2", "gemma-4-26b-a4b"]),
                           (48, "hi", ["qwen3-asr-1.7b", "qwen4-35b-a3b"])]:
        equal(f"picker, Mac {gb} GB {lang}", pick(page, gb, lang, True), want)
    if sys.platform == "linux":
        with tempfile.TemporaryDirectory() as tmp:
            for gb in (8, 16, 24, 32, 48, 64, 96, 128):
                program = recommended(gb, listed, Path(tmp))
                mine = {code: pick(page, gb, code, False) for code in listed}
                equal(f"picker, Linux {gb} GB: as the program", mine, program)
    equal("the picker starts on the visitor's system", page.is_checked('[value="linux"]'), True)
    page.fill("#memory", "0")
    page.select_option("#language", "tr")
    equal("the slider and the language choose", [page.inner_text("#memory-shown"), page.inner_text("#pick-speech")],
          ["8 GB", "Whisper large v3 turbo"])
    visit.close("picker")


def main():
    url = serve()
    with sync_playwright() as playwright:
        browser = playwright.chromium.launch()
        for test in (files, widths, without_script, systems, demo, markdown, picker):
            try:
                test(browser, url)
            except Exception:
                check(test.__name__, False, traceback.format_exc())
        browser.close()
    print(f"{len(failed)} FAILED" if failed else "no failures")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
