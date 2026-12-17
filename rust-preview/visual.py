"""Render synthetic Rust SSR demo only, with an isolated headless browser."""
from pathlib import Path
from playwright.sync_api import sync_playwright
import os, subprocess, tempfile

root = Path(__file__).resolve().parent
def demo(*options):
    # Never let an installed user's saved PiP transparency alter the fixture.
    with tempfile.TemporaryDirectory() as home:
        return subprocess.check_output(
            [root/'target/release/cockdex-preview.exe', '--demo-html', *options],
            env={**os.environ, 'USERPROFILE':home, 'HOME':home, 'COCKDEX_TEST_HOME':home},
            creationflags=subprocess.CREATE_NO_WINDOW,timeout=20).decode()

html = demo()
assert 'Thiết kế giao diện' in html
with sync_playwright() as pw:
    browser = pw.chromium.launch(channel='msedge',headless=True)
    for width,height,scheme in [(1000,680,'light'),(390,780,'dark'),(320,640,'light')]:
        page=browser.new_page(viewport=dict(width=width,height=height),color_scheme=scheme,reduced_motion='reduce')
        page.route('**/*',lambda route:route.abort())
        page.set_content(html)
        if width<=660:
            page.locator('main').evaluate("el=>el.className='reader'")
        assert page.locator('article').count()==4
        assert page.locator('section').evaluate('el=>el.scrollWidth<=el.clientWidth')
        assert page.locator('.stream').evaluate('el=>el.scrollWidth<=el.clientWidth')
        page.screenshot(path=root/f'target/preview-{width}.png')
        page.close()
    mini=demo('--mini-html')
    for scheme in ('light','dark'):
        page=browser.new_page(viewport=dict(width=342,height=224),color_scheme=scheme)
        page.set_content(mini)
        assert page.locator('.minirows strong').count()==3
        page.screenshot(path=root/f'target/mini-{scheme}.png',omit_background=True)
        assert page.locator('.mini').evaluate('el=>getComputedStyle(el).backgroundColor.includes("0.88")')
        assert page.locator('.mini').evaluate('el=>el.scrollWidth<=el.clientWidth && el.scrollHeight<=el.clientHeight')
        page.close()
    browser.close()
print("PASS hidden layout 1000 390 320")
