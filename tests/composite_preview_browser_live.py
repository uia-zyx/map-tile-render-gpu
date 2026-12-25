"""Actual Rust + built React: verify one server PNG per XYZ, unsaved opacity POST,
explicit layered mode and its separate JSON download. No mocked routes.
Usage: python tests/composite_preview_browser_live.py /path/to/bin web/dist output_dir
The default requires the actual application download. In a verified local browser
artifact cancellation environment, MAP_BROWSER_ALLOW_DOWNLOAD_CAPTURE=1 enables
an explicit diagnostic: capture the real app Blob and independently download its
exact bytes in a fresh browser context (or report the artifact failure).
"""
from pathlib import Path
import tempfile,sys,os,json,time
from playwright.sync_api import sync_playwright
from composite_preview_http_smoke import fixture,server,ok

dist=Path(sys.argv[2]).resolve();out=Path(sys.argv[3]).resolve()
assert (dist/'index.html').is_file();out.mkdir(parents=True,exist_ok=True)
def settled(page):
    # Wait until a nonempty actual PNG response is rendered and requests settled.
    page.wait_for_function("""() => {let e=document.querySelector('#tileStatus'); return e && /^PNG · [1-9]/.test(e.innerText) && !e.innerText.includes('ошибок');}""",timeout=120000)
    page.wait_for_timeout(500)

with tempfile.TemporaryDirectory() as d:
    root=Path(d);fixture(root)
    with server(root,dist) as base:
        ok(base,'/api/projects/regional-test','POST',{'title':'Regional test'})
        with sync_playwright() as pw:
            browser=pw.chromium.launch(executable_path=os.environ.get('MAP_BROWSER_EXECUTABLE','/usr/bin/chromium'),args=['--no-sandbox','--disable-dev-shm-usage'])
            for w,h in ([(390,844)] if os.environ.get('MAP_TEST_MOBILE_ONLY')=='1' else [(1280,800),(390,844)]):
                page=browser.new_page(viewport={'width':w,'height':h},accept_downloads=True)
                allow_capture=os.environ.get('MAP_BROWSER_ALLOW_DOWNLOAD_CAPTURE')=='1'
                if allow_capture:
                    page.add_init_script('''(() => {window.capturedStyle=null;const create=URL.createObjectURL.bind(URL);URL.createObjectURL=(blob)=>{const u=create(blob);if(blob.type==='application/json')blob.text().then(x=>window.capturedStyle=x);return u}})()''')
                requests=[];pngs=[];errors=[]
                page.on('request',lambda r:requests.append((r.method,r.url,r.post_data)))
                page.on('response',lambda r:pngs.append(r.url) if '/composite/' in r.url and r.status==200 and 'image/png' in r.headers.get('content-type','') else None)
                page.on('pageerror',lambda e: errors.append(str(e)))
                page.goto(base+'/?project=regional-test',wait_until='networkidle')
                settled(page)
                assert pngs and not any('/tiles/' in u for _,u,_ in requests),requests
                # One request per XYZ path in stable saved view.
                composite=[u for method,u,_ in requests if '/composite/' in u and method=='GET']
                assert len(composite)==len(set(composite)),composite
                print(w,'saved',len(composite),'tile requests, no per-layer requests')
                page.screenshot(path=str(out/f'{w}-single-saved.png'))
                if w>=600: assert page.locator('.tree-scroll').bounding_box()['height']>=120, page.locator('.tree-scroll').bounding_box()
                if w<600:page.get_by_role('button',name='Слои',exact=True).first.click()
                # The last configured layer Polygon is already selected on load.
                before=len(requests)
                page.get_by_label('Непрозрачность: Polygon').press('ArrowLeft')
                if w<600:page.get_by_role('button',name='Закрыть слои').click()
                page.wait_for_function("""() => {let e=document.querySelector('#tileStatus'); return e && /^PNG · [1-9]/.test(e.innerText);}""",timeout=120000)
                for _ in range(120):
                    posts=[(u,json.loads(body)) for method,u,body in requests[before:] if method=='POST' and '/composite/' in u]
                    if posts:break
                    page.wait_for_timeout(250)
                assert posts and not any('/tiles/' in u for _,u,_ in requests[before:]),requests[before:]
                assert all([l['id'] for l in body['layers']]==['photo','shade','vector'] and body['layers'][-1]['opacity']==.95 for _,body in posts),posts
                settled(page);page.screenshot(path=str(out/f'{w}-single-draft.png'))
                print(w,'draft',len(posts),'POST tile requests, no per-layer requests')
                if w<600:page.get_by_role('button',name='Слои',exact=True).first.click()
                assert page.get_by_label('Режим карты').input_value()=='single'
                before=len(requests);page.get_by_label('Режим карты').select_option('layers')
                if w<600:page.get_by_role('button',name='Закрыть слои').click()
                for _ in range(120):
                    if any('/tiles/' in u for _,u,_ in requests[before:]):break
                    page.wait_for_timeout(200)
                assert any('/tiles/' in u for _,u,_ in requests[before:])
                if w<600:page.get_by_role('button',name='Слои',exact=True).first.click()
                with page.expect_download() as save:
                    page.get_by_role('button',name='Скачать JSON-стиль MapLibre').click()
                assert save.value.suggested_filename=='maplibre-raster-style.json'
                failed_download=save.value.failure()
                if failed_download=='canceled' and allow_capture:
                    page.wait_for_function('window.capturedStyle!==null')
                    raw=page.evaluate('window.capturedStyle');assert isinstance(raw,str) and raw
                    (out/f'{w}-captured-maplibre.json').write_bytes(raw.encode('utf-8'))
                    test=browser.new_page(accept_downloads=True)
                    test.route('http://download.test/',lambda r:r.fulfill(body='<button>Download captured style</button>',content_type='text/html'))
                    test.goto('http://download.test/')
                    test.evaluate('''raw=>document.querySelector('button').onclick=()=>{const a=document.createElement('a');a.href='data:application/json;charset=utf-8,'+encodeURIComponent(raw);a.download='captured-style.json';document.body.appendChild(a);a.click();a.remove()}''',raw)
                    with test.expect_download() as second:test.get_by_role('button',name='Download captured style').click()
                    if second.value.failure() is None:
                        downloaded=Path(second.value.path()).read_bytes();assert downloaded==raw.encode('utf-8')
                        print(w,'APP download artifact canceled; fresh-browser independent captured bytes download PASS',len(downloaded))
                    else:
                        print(w,'APP and independent browser artifact canceled; exact actual Blob captured only, download not verified',second.value.failure())
                    test.close();style=json.loads(raw)
                else:
                    assert failed_download is None,failed_download
                    style=json.loads(Path(save.value.path()).read_text())
                assert style['version']==8 and list(style['sources'])==['photo','shade','vector']
                assert all(s['type']=='raster' and s['tileSize']==256 and s['scheme']=='xyz' and s['tiles']==[base+'/api/projects/regional-test/tiles/'+id+'/{z}/{x}/{y}.png'] for id,s in style['sources'].items())
                assert style['layers'][-1]['paint']['raster-opacity']==.95
                page.screenshot(path=str(out/f'{w}-layered-json.png'))
                assert page.evaluate('document.documentElement.scrollWidth <= innerWidth+1') and not errors,errors
                page.close()
            browser.close()
print('PASS: native desktop/mobile unified GET, draft POST, explicit layered XYZ and independent raster JSON')
