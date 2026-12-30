#!/usr/bin/env python3
"""Browser tests of the website. Needs Python Playwright (with Chromium) and a
built target/release/vocalink:  python tests/site/run.py

It also checks the documents: their links, and docs/shortcuts.md against the
actions of the page (--write-shortcuts writes that table anew).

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
DOWNLOADS = {
    "mac": ["VocalInk-macos-arm64.zip"],
    "windows": ["VocalInk-windows-x64-setup.exe", "VocalInk-windows-x64.zip"],
    "linux": ["VocalInk-linux-x86_64.deb", "VocalInk-linux-x86_64.rpm", "VocalInk-linux-x86_64.tar.gz"],
}
SHORTCUTS = ROOT / "docs" / "shortcuts.md"
AGENTS = {
    "mac": "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Safari/605.1.15",
    "linux": "Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0",
    "windows": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) Chrome/140.0 Safari/537.36",
    "iphone": "Mozilla/5.0 (iPhone; CPU iPhone OS 26_0 like Mac OS X) Mobile/15E148 Safari/604.1",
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


class Modules(http.server.SimpleHTTPRequestHandler):
    extensions_map = {**http.server.SimpleHTTPRequestHandler.extensions_map, ".js": "text/javascript"}

    def log_message(self, *args):
        pass


def start(handler, folder):
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(handler, directory=str(folder)))
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return f"http://127.0.0.1:{server.server_port}/"


def serve():
    return start(Quiet, SITE) + "vocalink/"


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
        link = link.replace("https://vocalink.uguryagmur.com/", "") or "./"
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
    released = "".join((ROOT / f).read_text() for f in (
        ".github/workflows/release.yml", ".github/workflows/mac.yml", ".github/release/publish.sh", "linux/package.sh", "windows/package.ps1"))
    names = {link[len(RELEASE):] for link in links if link.startswith(RELEASE)}
    equal("download names", names, {n for group in DOWNLOADS.values() for n in group} | {"SHA256SUMS"})
    check("the release makes every download", all(n.replace("VocalInk-linux-x86_64", "$name") in released
                                                  or n in released for n in names), names)
    check("a line leads to all releases", page.locator('.get a[href$="/releases"]').is_visible())
    for name in ("README.md", "CHANGELOG.md"):
        check(f"{name}: no longer says there is no Windows version", "no Windows" not in (ROOT / name).read_text())
    text = page.content()
    update = page.locator("#questions details", has_text="How do I get a new version?")
    check("answers how to update", update.count() == 1 and "install the new one over the old" in update.text_content()
          and update.locator('a[href$="/releases"]').count() == 1)
    check("the old slogan is gone", "AI for Authors" not in text)
    check("says it loads nothing from others", "This page loads nothing from anyone else" in text)
    size = sum(f.stat().st_size for f in SITE.rglob("*") if f.is_file() and not f.name.startswith("app-"))
    check("under 300 KB without pictures of the app", size < 300_000, size)
    pictures = sorted(f.name for f in (SITE / "img").glob("app-*"))
    shown = sorted(link.split("/")[-1] for link in links if "img/app-" in link)
    equal("every picture of the app is on the page, light and dark", shown, pictures)
    equal("pictures: a dark one for each light one", sorted(p.replace("-light", "-dark") for p in pictures if "-light" in p),
          [p for p in pictures if "-dark" in p])
    check("pictures of the app are small", all((SITE / "img" / p).stat().st_size < 80_000 for p in pictures), pictures)
    for img in page.locator(".shot img, .gallery img").all():
        img.scroll_into_view_if_needed()
        page.wait_for_function("i => i.complete && i.naturalWidth > 0", arg=img.element_handle())
        sizes = img.evaluate("i => [i.naturalWidth / i.naturalHeight, i.getAttribute('width') / i.getAttribute('height')]")
        check(f"{img.get_attribute('src')}: the given size fits", abs(sizes[0] - sizes[1]) < 0.01 and img.get_attribute("alt"), sizes)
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
    equal("without JS: every download", page.locator(".button:visible").count(), 6)
    check("without JS: the demo's text", page.locator(".story").inner_text().startswith("The keeper"))
    check("without JS: no dead controls", not page.locator("#demo-toggle, .picker, .picks, .other-system, .all-systems").locator("visible=true").count())
    check("without JS: the models are still explained", "8 GB" in page.locator("#computer").inner_text())
    visit.close("without JS")


def buttons(page):
    return page.eval_on_selector_all(
        ".button", "(els, base) => els.filter(e => e.offsetParent).map(e => e.href.slice(base.length))", RELEASE)


def systems(browser, url):
    for system in ("mac", "windows", "linux", "android", "iphone", "linux-arm"):
        visit = Visit(browser, url, user_agent=AGENTS[system])
        page = visit.page
        equal(f"{system}: its downloads", buttons(page), DOWNLOADS.get(system, []))
        equal(f"{system}: told there is none", page.locator(".other-system").is_visible(), system not in DOWNLOADS)
        page.click(".all-systems")
        equal(f"{system}: all downloads on request", len(buttons(page)), 6)
        equal(f"{system}: the keyboard goes on at a download",
              page.evaluate("document.activeElement.classList.contains('button')"), True)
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
                                             headers={"Host": f"localhost:{port}", "x-vocalink": key})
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
    for gb, lang, want in [(8, "en", ["cohere-transcribe-2.0-nano", "gemma-4-e2b"]),
                           (24, "tr", ["whisper-large-v3", "gemma-4-e4b"]),
                           (32, "ru", ["gigaam-multilingual-v2", "gemma-4-e4b"]),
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


def shortcut_table(browser):
    """docs/shortcuts.md as the page's own list of actions makes it."""
    url = start(Modules, ROOT / "ui")
    keys = {}  # (group, title) -> {(mac, word): keys as shown}
    for mac in (False, True):
        page = browser.new_page()
        if mac:
            page.add_init_script("Object.defineProperty(navigator, 'platform', {get: () => 'MacIntel'})")
        page.route(url + "blank", lambda r: r.fulfill(body="<!doctype html>", content_type="text/html"))
        page.goto(url + "blank")
        for word in (False, True):
            rows, groups = page.evaluate("""async (word) => {
                const { actions, GROUPS } = await import('/js/actions.js');
                const { createKeys, keysLabel } = await import('/js/shell/keys.js');
                const app = { actions, on() {}, emit() {}, prefs: { get: () => (word ? '1' : '0') } };
                return [createKeys(app).shortcuts().map((s) => [s.group, s.title, keysLabel(s.keys)]), Object.keys(GROUPS)];
            }""", word)
            for group, title, shown in rows:
                keys.setdefault((group, title), {})[mac, word] = " or ".join(f"`{k}`" for k in shown)
        page.close()

    def cell(found, mac):
        plain, word = found.get((mac, False), "–"), found.get((mac, True), "–")
        return plain if plain == word else f"{plain} (Word’s keys: {word})"

    lines = ["# Keyboard shortcuts", "",
             "In the app, `Ctrl+/` (`⌘/` on a Mac) shows this list, and you can search it. **Use Word’s keys**",
             "(in that list and in Settings) gives keys that differ Word’s meaning; they are noted below.",
             "A browser may keep a few of these for itself; they all work in the VocalInk window.",
             "On a Mac, `⌘Space` works only where Spotlight does not take it.", "",
             "<!-- Made from ui/js/actions/ by: python tests/site/run.py --write-shortcuts -->"]
    for group in groups:
        lines += ["", f"## {group}", "", "| What it does | Windows and Linux | Mac |", "|---|---|---|"]
        lines += [f"| {title} | {cell(found, False)} | {cell(found, True)} |"
                  for (g, title), found in keys.items() if g == group]
    return "\n".join(lines) + "\n"


def documents(browser, url):
    equal("docs/shortcuts.md matches the actions (--write-shortcuts)",
          SHORTCUTS.read_text(encoding="utf-8"), shortcut_table(browser))
    broken = []
    for doc in [*ROOT.glob("*.md"), *(ROOT / "docs").glob("*.md"), ROOT / "tests" / "README.md"]:
        for link in re.findall(r"\]\(([^)\s]+)\)|<img src=\"([^\"]+)\"", doc.read_text(encoding="utf-8")):
            target = (link[0] or link[1]).split("#")[0]
            if target and not target.startswith("https://") and not (doc.parent / target).exists():
                broken.append(f"{doc.name}: {target}")
    equal("links between the documents", broken, [])


def main():
    url = serve()
    with sync_playwright() as playwright:
        browser = playwright.chromium.launch()
        if "--write-shortcuts" in sys.argv:
            SHORTCUTS.write_text(shortcut_table(browser), encoding="utf-8")
            browser.close()
            return
        for test in (files, widths, without_script, systems, demo, markdown, picker, documents):
            try:
                test(browser, url)
            except Exception:
                check(test.__name__, False, traceback.format_exc())
        browser.close()
    print(f"{len(failed)} FAILED" if failed else "no failures")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
