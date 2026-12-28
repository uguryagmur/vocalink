#!/usr/bin/env python3
"""Draws site/img/social.png, the picture shown where the website is shared:
    python3 tests/site/social.py      (needs Python Playwright with Chromium)"""

from pathlib import Path

from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parent.parent.parent
MARK = (ROOT / "site" / "img" / "mark.svg").read_text(encoding="utf-8")

PAGE = f"""<!doctype html><meta charset="utf-8"><style>
body {{ margin: 0; width: 1200px; height: 630px; background: #f8f7ef; color: #0b1b2d; position: relative; overflow: hidden;
  font-family: "Iowan Old Style", Palatino, "Palatino Linotype", "URW Palladio L", P052, Georgia, serif; }}
.margin {{ position: absolute; left: 70px; top: 0; bottom: 0; border-left: 3px solid #e8b557; }}
h1 {{ position: absolute; left: 130px; top: 130px; margin: 0; font-size: 150px; line-height: .98; font-weight: 400; letter-spacing: -3px; }}
em {{ text-decoration: underline 10px #e8b557; text-underline-offset: 18px; text-decoration-skip-ink: none; }}
p {{ position: absolute; left: 132px; bottom: 50px; margin: 0; font-size: 36px; }}
.mark {{ position: absolute; right: 90px; top: 90px; width: 250px; }}
.mark svg {{ width: 100%; height: auto; --accent: #e8b557; }}
</style><div class="margin"></div><h1>Say it.<br>It’s <em>written.</em></h1>
<div class="mark">{MARK}</div><p><b>VocalInk</b> · free · on your own computer · Mac, Windows, Linux</p>"""

with sync_playwright() as playwright:
    browser = playwright.chromium.launch()
    page = browser.new_page(viewport={"width": 1200, "height": 630})
    page.set_content(PAGE)
    page.screenshot(path=ROOT / "site" / "img" / "social.png")
    browser.close()
print("wrote site/img/social.png")
