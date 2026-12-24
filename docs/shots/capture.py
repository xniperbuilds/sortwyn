"""README screenshots of the real app UI (built dist/) with made-up files from mock.js.
Run: python -I docs/shots/capture.py <out dir>"""
import mimetypes, sys
from pathlib import Path
from playwright.sync_api import sync_playwright

HERE = Path(__file__).resolve().parent
DIST = HERE.parents[1] / "apps" / "desktop" / "dist"
OUT = Path(sys.argv[1]) if len(sys.argv) > 1 else HERE / "raw"
OUT.mkdir(parents=True, exist_ok=True)
MOCK = (HERE / "mock.js").read_text(encoding="utf-8")


def serve(route):
    rel = route.request.url.split("sortwyn.local/", 1)[1].split("?")[0] or "index.html"
    p = DIST / rel
    if not p.is_file():
        return route.fulfill(status=404, body="")
    route.fulfill(status=200, body=p.read_bytes(), content_type=mimetypes.guess_type(p.name)[0] or "application/octet-stream")


with sync_playwright() as pw:
    b = pw.chromium.launch()
    pg = b.new_page(viewport={"width": 1280, "height": 800}, device_scale_factor=2)
    errors = []
    pg.on("pageerror", lambda e: errors.append(str(e)))
    pg.on("console", lambda m: m.type == "error" and errors.append(m.text))
    pg.route("http://sortwyn.local/**", serve)
    pg.add_init_script(MOCK)
    pg.goto("http://sortwyn.local/index.html")
    pg.wait_for_timeout(800)

    pg.fill("#q", "invoice")
    pg.wait_for_timeout(700)
    pg.screenshot(path=str(OUT / "search.png"))

    pg.click('[data-page="organize"]')
    pg.wait_for_timeout(300)
    pg.click("#orgscan")
    pg.wait_for_timeout(800)
    pg.screenshot(path=str(OUT / "organize.png"))

    pg.click('[data-page="dupes"]')
    pg.wait_for_timeout(300)
    pg.click("#dupescan")
    pg.wait_for_timeout(900)
    pg.screenshot(path=str(OUT / "dupes.png"))

    pg.click('[data-page="drives"]')
    pg.wait_for_timeout(500)
    pg.evaluate("""() => window.__shot.emit('drive-arrived', { root: 'E:\\\\', label: 'KINGSTON', fs: 'exFAT', kind: 'removable', total: 64e9, free: 21.4e9, system: false, serial: 5905459 })""")
    pg.wait_for_timeout(800)
    pg.screenshot(path=str(OUT / "drive.png"))
    b.close()
    print("errors:", errors or "none")
