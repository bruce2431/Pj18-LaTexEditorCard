"""Browser integration checks for paint_benchmark.py --check, on its temporary copy."""
import json
import os
import time
import urllib.request


def check(page, base, book, paths):
    page.set_default_timeout(35000)
    api = base + "api/"
    http = page.request
    pdf = book / "main.pdf"
    source = book / "main.tex"
    original = source.read_bytes()
    errors = []
    page.on("pageerror", lambda error: errors.append(str(error)))
    for card in ("pdf", "log"):
        entry = http.get(base + card + "/index.html")
        assert entry.ok and "<script" in entry.text()

    def version():
        books = http.get(api + "books").json()
        return next(b["pdf"]["mtime"] for b in books if b["name"] == book.name)

    def render(v, n=93, width=564):
        return http.get(api + f"render?book=PHYSIC&page={n}&w={width}&h=798&v={v}")

    v = version()
    first = render(v)
    assert first.ok and first.headers["x-render-cache"] == "miss"
    assert first.body().startswith(b"\x89PNG")
    again = render(v)
    assert again.headers["x-render-cache"] == "hit" and again.body() == first.body()
    assert render(v, width=565).headers["x-render-cache"] == "miss"
    assert render(v, n=0).status == 409 and render(v, width=99999).status == 409
    pdf.touch()
    changed = version()
    assert v != changed and render(v).status == 409
    assert render(changed).headers["x-render-cache"] == "miss"
    print("PNG, cache hits, dimensions, stale version rejection OK", flush=True)

    def replay():
        with urllib.request.urlopen(api + "events?book=PHYSIC", timeout=5) as stream:
            assert stream.headers.get_content_type() == "text/event-stream"
            for line in stream:
                if line.startswith(b"data: "):
                    return json.loads(line[6:])
        raise AssertionError("no SSE replay")

    assert replay()["mtime"] == changed
    # Same-origin test host with the real iframe and the standard command bridge.
    host = base + "host-test.html"
    html = ('<script>window.notes=[];addEventListener("message",e=>notes.push(e.data))</script>'
            f'<iframe width="1220" height="835" src="{base}pdf/index.html"></iframe>')
    page.route(host, lambda route: route.fulfill(content_type="text/html", body=html))
    page.goto(host, wait_until="domcontentloaded")
    page.wait_for_function("notes.some(m=>m.ev==='ready')")
    frame = page.frames[1]

    def command(cmd, **fields):
        page.evaluate("""data => document.querySelector('iframe').contentWindow.postMessage(
            {type:'floria-pv-cmd', ...data}, '*')""", dict(cmd=cmd, **fields))

    def shown(n=93, renderer="native"):
        frame.wait_for_function("""([n,r])=>PdfView.currentPage()===n &&
            document.querySelector('.pv-page[data-n="'+n+'"] canvas')?.dataset.renderer===r""",
                                arg=[n, renderer])

    def idle(status="ok"):
        frame.wait_for_function("s=>!Floria.state.busy && Floria.state.state===s", arg=status)

    command("open", book="PHYSIC", page=93)
    shown()
    page.wait_for_function("notes.some(m=>m.ev==='ack' && m.cmd==='open' && m.ok)")
    assert frame.locator(".pv-page").count() == 111
    frame.locator("#toc-toggle").click()
    frame.wait_for_function("document.querySelectorAll('#toc-body .toc-item').length===62")
    frame.locator("#toc-close").click()
    canvas = frame.locator('.pv-page[data-n="93"] canvas')
    box = canvas.bounding_box()
    point = (box["x"] + .21 * box["width"], box["y"] + .26 * box["height"])
    page.mouse.dblclick(*point)
    page.wait_for_function("notes.some(m=>m.ev==='src-open')")
    pick = page.evaluate("notes.find(m=>m.ev==='src-open')")
    assert pick["path"] == "PHYSIC/main.tex" and pick["line"] == 4144, pick
    frame.locator("#annot-toggle").click()
    page.mouse.move(*point)
    page.mouse.down()
    page.mouse.move(point[0]+65, point[1]+4, steps=8)
    page.mouse.up()
    frame.locator("#annot-toggle").click()
    assert frame.locator(".pv-annot polyline").count() == 1
    command("zoom", mode=1.25)
    frame.wait_for_function("PdfView.getZoom()===1.25")
    shown()
    assert frame.locator(".pv-annot polyline").count() == 1
    command("zoom", mode="fitpage")
    frame.wait_for_function("PdfView.getZoom()==='fitpage'")
    command("page", page=2)
    shown(2)
    frame.locator('.pv-page[data-n="2"] a.pv-link[href="#"]').first.click()
    frame.wait_for_function("PdfView.currentPage()>3")
    command("page", page=93)
    shown()
    print("host, 111 pages, 62 bookmarks, link, annotation, zoom and SyncTeX line 4144 OK", flush=True)

    page.route("**/api/render?*", lambda route: route.fulfill(status=503))
    frame.evaluate("PdfView.zoomSet(1.1)")
    shown(renderer="pdfjs")
    frame.wait_for_function("""() => {
        const c=document.querySelector('.pv-page[data-n="93"] canvas');
        return c.getContext('2d').getImageData(0,0,c.width,c.height).data.some((v,i,a)=>
            i%4===0 && v<100 && a[i+3]===255);
    }""")
    page.unroute("**/api/render?*")
    frame.evaluate("PdfView.zoomFitPage()")
    shown()
    # A second request joins an existing compile. Hold the test book lock until
    # both requests have been acknowledged so this does not depend on CPU speed.
    lock = book / ".build/.main.lock"
    def start_job():
        with lock.open("x") as f:
            json.dump({"pid": os.getpid()}, f)
        r = http.post(api + "compile", data={"async": True, "book": "PHYSIC"}).json()
        assert r["accepted"]
        return r["ts"]

    paths.clear()
    source.write_bytes(original.replace("经典物理在解释微观现象".encode(), "联调经典物理在解释微观现象".encode()))
    ts = start_job()
    with page.expect_response(lambda r: "/api/compile" in r.url and r.status == 409):
        frame.locator("#v-compile").click()
    assert ("compile", 409) in paths, paths[-10:]
    lock.unlink()
    idle()
    shown()
    last = replay()["record"]
    assert last["ok"] and last["started_at"] == ts and "log" not in last
    page.wait_for_timeout(450)
    assert paths.count(("pdf", 200)) == 1 and ("history", 200) not in paths, paths[-12:]
    print("PDF.js fallback, 409, single refresh and SSE replay OK", flush=True)

    paths.clear()
    pdf.touch()
    stamp = version()
    frame.wait_for_function("v=>Floria.state.pdfMtime===v", arg=stamp)
    shown()
    page.wait_for_timeout(3300)
    assert paths.count(("pdf", 200)) == 1, paths[-12:]
    print("external PDF change handled exactly once OK", flush=True)

    good_pdf = pdf.read_bytes()
    source.write_text(r"\begin{document}\appendix", encoding="utf8")
    frame.locator("#v-compile").click()
    idle("err")
    page.wait_for_function("notes.some(m=>m.type==='floria-wk-card-switch' && m.card==='log')")
    assert not replay()["record"]["ok"] and pdf.read_bytes() == good_pdf
    ts = start_job()
    frame.locator("#v-compile").click()
    frame.wait_for_function("Floria.state.busy")
    command("open", book="SECOND", page=93)
    frame.wait_for_function("Floria.state.book==='SECOND'")
    idle()
    shown()
    lock.unlink()
    for _ in range(25):
        if replay()["record"]["started_at"] == ts:
            break
        page.wait_for_timeout(200)
    else:
        raise AssertionError("missing failure for original book")
    assert page.evaluate("notes.filter(m=>m.card==='log').length") == 1
    idle()
    print("failure, last good PDF, switch to log and book isolation OK", flush=True)

    # Simulate a proxy delivering only the first event, then no more bytes.
    frame.evaluate("""() => {
      const Original=window.EventSource;
      window.EventSource=class extends Original {
        constructor(url) {
          super(url);
          let count=0;
          this.addEventListener('message',e=>{if (++count>1) e.stopImmediatePropagation()});
        }
      };
    }""")
    command("open", book="PHYSIC", page=93)
    frame.wait_for_function("Floria.state.book==='PHYSIC'")
    frame.wait_for_function("!Floria.state.busy && ['stale','ok'].includes(Floria.state.state)")
    shown()
    page.wait_for_timeout(400)
    paths.clear()
    before = time.monotonic()
    frame.locator("#v-compile").click()
    idle("err")
    assert ("history", 200) in paths and time.monotonic() - before < 14
    assert not errors, errors
    print("buffered SSE recovery OK, no uncaught browser errors", flush=True)
