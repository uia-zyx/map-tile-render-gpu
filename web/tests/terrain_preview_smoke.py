#!/usr/bin/env python3
"""Real Rust + GDAL + React browser regression on the bundled synthetic fixture DEM.
npm ci --prefix web && npm run build --prefix web && cargo build --locked
MAP_CHROMIUM=/usr/bin/chromium python web/tests/terrain_preview_smoke.py
Set MAP_TERRAIN_SHOTS to retain the before/after screenshots.
"""
import io, json, os, socket, subprocess, tempfile, time
from pathlib import Path
from urllib.request import urlopen
from PIL import Image, ImageChops
from playwright.sync_api import sync_playwright

root = Path(__file__).resolve().parents[2]
example = root / 'tests/fixtures/regional'
with tempfile.TemporaryDirectory(prefix='map-terrain-browser-') as tmp:
    temp = Path(tmp)
    config = json.loads((example / 'config.json').read_text())
    # No PostGIS or external service is needed; use synthetic diagnostic DSM and vector files.
    config.pop('catalog', None)
    config['layers'] = [l for l in config['layers'] if l['id'] in ('relief', 'coastline')]
    for layer in config['layers']:
        layer['path'] = str(example / layer['path'])
    config_path = temp / 'config.json'
    config_path.write_text(json.dumps(config))
    with socket.socket() as sock:
        sock.bind(('127.0.0.1', 0))
        port = sock.getsockname()[1]
    base = f'http://127.0.0.1:{port}'
    env = {k: v for k, v in os.environ.items() if not k.startswith('MAP_')}
    env.update(MAP_CONFIG=str(config_path), MAP_RENDERER='cpu',
               MAP_DEM_CONFIG=str(example / 'dem-registry.json'),
               MAP_WEB_DIST=str(root / 'web/dist'), MAP_BIND=f'127.0.0.1:{port}',
               RUST_LOG='warn')
    with (temp / 'server.log').open('w') as log:
        process = subprocess.Popen([str(root / 'target/debug/map-tile-render-gpu')],
                                   cwd=root, env=env, stdout=log, stderr=log)
        try:
            for _ in range(120):
                try:
                    with urlopen(base + '/healthz', timeout=1) as r:
                        assert json.load(r)['status'] == 'ok'
                        break
                except Exception:
                    if process.poll() is not None:
                        raise RuntimeError((temp / 'server.log').read_text())
                    time.sleep(.25)
            else:
                raise RuntimeError('Rust backend failed to start')
            with sync_playwright() as pw:
                browser = pw.chromium.launch(executable_path=os.getenv('MAP_CHROMIUM'),
                                             args=['--no-sandbox', '--disable-dev-shm-usage'])
                page = browser.new_page(viewport={'width': 1440, 'height': 900}, color_scheme='light')
                page.set_default_timeout(90000)
                errors, previews = [], []
                page.on('pageerror', lambda e: errors.append(str(e)))
                page.on('response', lambda r: previews.append(r.status) if r.url.endswith('/terrain/preview') else None)
                page.goto(base.rstrip('/')+'/studio')
                page.locator('#health[data-status=ok]').wait_for()
                page.get_by_role('tab', name='Рельеф').click()
                page.get_by_label('Операция').select_option('hillshade')
                page.get_by_label('Режим отмывки').select_option('multidirectional')
                page.get_by_label('Усиление высот').fill('2')
                page.get_by_role('button', name='Показать рельеф на карте').click()
                page.get_by_label('Наложение рельефа').wait_for()
                page.get_by_text('Отмывка отображена на карте.', exact=False).wait_for()
                page.wait_for_function("document.querySelector('#tileStatus').innerText.includes('PNG') && /[1-9]\\d* получено/.test(document.querySelector('#tileStatus').innerText)")
                page.wait_for_timeout(500)
                page.wait_for_function("!document.querySelector('#tileStatus').innerText.includes('Загрузка')")
                region = page.locator('#map')
                shaded = Image.open(io.BytesIO(region.screenshot())).convert('RGB')
                slider = page.get_by_label('Интенсивность рельефа')
                slider.focus()
                slider.press('Home')
                page.wait_for_timeout(400)
                plain = Image.open(io.BytesIO(region.screenshot())).convert('RGB')
                # Exclude map status chips and bottom attribution/coordinates.
                width,height=shaded.size
                difference=ImageChops.difference(shaded, plain).crop((0,80,width,height-80))
                assert difference.getbbox(), 'No rendered change from terrain opacity'
                assert previews == [200], previews
                slider.press('End')
                page.wait_for_timeout(250)
                page.get_by_role('tab', name='Стиль').click()
                assert page.get_by_label('Наложение рельефа').is_visible()
                page.get_by_role('tab', name='Рельеф').click()
                page.get_by_label('Операция').select_option('contours')
                page.get_by_label('Сечение, м').fill('20')
                page.get_by_label('Утолщённая каждая N-я').fill('5')
                page.get_by_role('button', name='Показать горизонтали на карте').click()
                page.get_by_text('Горизонтали · 20 м', exact=True).wait_for()
                assert page.get_by_label('Наложение рельефа').is_visible()
                assert page.get_by_text('основные 100 м', exact=False).is_visible()
                page.get_by_role('tab', name='Легенда').click()
                assert page.get_by_text('Легенда карты', exact=False).is_visible()
                page.get_by_role('tab', name='Рельеф').click()
                page.get_by_role('button', name='Убрать горизонтали').click()
                assert not page.get_by_text('Горизонтали · 20 м', exact=True).count()
                page.get_by_role('button', name='Убрать отмывку с карты').click()
                assert not page.get_by_label('Наложение рельефа').count()
                assert previews == [200, 200] and not errors, (previews, errors)
                assert page.evaluate('document.documentElement.scrollWidth===innerWidth')
                if os.getenv('MAP_TERRAIN_SHOTS'):
                    shots = Path(os.environ['MAP_TERRAIN_SHOTS'])
                    shots.mkdir(parents=True, exist_ok=True)
                    shaded.save(shots / 'terrain-overlay.png')
                    plain.save(shots / 'terrain-base.png')
                browser.close()
        finally:
            process.terminate()
            try:
                process.wait(timeout=10)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()
print('PASS: actual synthetic UTM shade on EPSG:3857 map, intensity without request, tab persistence and removal')
