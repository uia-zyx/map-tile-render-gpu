"""Actual 3D XYZ server and optionally Studio browser, using repository synthetic GeoJSON."""
import hashlib,json,math,os,socket,subprocess,sys,tempfile,time,urllib.request
from pathlib import Path
ROOT=Path(__file__).resolve().parents[1]
BIN=Path(sys.argv[1]).resolve();OUT=Path(sys.argv[2]).resolve();OUT.mkdir(parents=True,exist_ok=True)
def sha(v):return hashlib.sha256(v).hexdigest()
def json_request(base,path,method,payload,headers=None):
 req=urllib.request.Request(base+path,data=json.dumps(payload).encode(),method=method,headers={'Content-Type':'application/json',**(headers or {})})
 with urllib.request.urlopen(req,timeout=45) as r:return json.loads(r.read())
def get(base,path):
 t=time.perf_counter()
 with urllib.request.urlopen(base+path,timeout=45) as r:body=r.read();headers=dict(r.headers)
 return body,{k.lower():v for k,v in headers.items()},(time.perf_counter()-t)*1000
with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
base=f'http://127.0.0.1:{port}';temp=tempfile.TemporaryDirectory(prefix='rustmap-oblique-smoke-');tmp=Path(temp.name);env={k:v for k,v in os.environ.items() if not k.startswith('MAP_')}
env.update(MAP_CONFIG=str(ROOT/'config.json'),MAP_RENDERER='cpu',MAP_OBLIQUE_BACKEND='cpu',MAP_BIND=f'127.0.0.1:{port}',MAP_WEB_DIST=str(ROOT/'web/dist'),MAP_AI_ENABLE='0',MAP_LOG_LEVEL='debug',MAP_LOG_FORMAT='json',MAP_PROJECTS_DIR=str(tmp/'projects'),MAP_DISK_TILE_CACHE_MODE='read-write',MAP_DISK_TILE_CACHE_DIR=str(tmp/'cache'),MAP_DISK_TILE_CACHE_EPOCH='oblique-http-smoke',MAP_DISK_TILE_CACHE_MAX_MIB='32',MAP_DISK_TILE_CACHE_TTL_SECS='300')
with (OUT/'native-server.log').open('wb') as log:
 p=subprocess.Popen([str(BIN)],cwd=ROOT,env=env,stdout=log,stderr=subprocess.STDOUT)
 try:
  for _ in range(1200):
   assert p.poll() is None,'native renderer exited'
   try:
    if json.loads(get(base,'/healthz')[0])['status']=='ok':break
   except OSError:pass
   time.sleep(.1)
  else:raise AssertionError('native server readiness')
  cap=json.loads(get(base,'/tiles3d/capabilities')[0]);assert cap['enabled'] and cap['renderer']=='cpu-reference'
  assert {'day','bright','dawn','sunset','night'}<=set(cap['lighting'])
  assert {'auto','cumulus','stratus','cirrus','cumulonimbus'}<=set(cap['weather']['cloud_types'])
  assert cap['raytrace']['backend']=='cpu-bvh' and cap['raytrace']['available'] and not cap['raytrace']['hardware']
  z=17;n=1<<z;lon,lat=37.596,55.746;x=int((lon+180)/360*n);y=int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*n)
  path=f'/tiles3d/{z}/{x}/{y}.png';day,head,cold=get(base,path+'?tilt=45&azimuth=135&lighting=day');assert day[:8]==b'\x89PNG\r\n\x1a\n' and head['x-map-3d-cache']=='rendered'
  warm,header,warm_ms=get(base,path+'?tilt=45&azimuth=135&lighting=day');assert day==warm and header['x-map-3d-cache']=='hit'
  sibling_path=f'/tiles3d/{z}/{x^1}/{y}.png';sib,header,sibling_ms=get(base,sibling_path+'?tilt=45&azimuth=135&lighting=day');assert header['x-map-3d-cache']=='hit'
  night,header,night_ms=get(base,path+'?tilt=45&azimuth=135&lighting=night');assert night!=day and header['x-map-3d-cache']=='rendered'
  top,_,_=get(base,path+'?tilt=0&azimuth=135&lighting=day');assert top!=day
  # Actual distinct V17 sun directions and bounded cloud profile; verify the
  # PNG route and profile cache keys, not only advertised capability strings.
  solar=[]
  for mode in ('bright','dawn','sunset'):
   pth=path+'?tilt=30&lighting='+mode+'&quality=performance'
   png,h,_=get(base,pth);assert png[:8]==b'\x89PNG\r\n\x1a\n' and h['x-map-3d-backend']=='cpu-reference' and h['x-map-3d-cache']=='rendered'
   assert get(base,pth)[0]==png
   solar.append(png);(OUT/f'solar-{mode}.png').write_bytes(png)
  assert len(set(solar))==3
  clouds=[]
  for cloud in ('cumulus','cirrus'):
   pth=path+'?tilt=30&weather=cloudy&weather_intensity=75&cloud_type='+cloud+'&quality=performance'
   png,h,_=get(base,pth);assert h['x-map-3d-cloud-type']==cloud and h['x-map-3d-cache']=='rendered'
   clouds.append(png);(OUT/f'cloud-{cloud}.png').write_bytes(png)
  assert clouds[0]!=clouds[1]
  # Sensor output is marked synthetic, parameter-specific and cacheable.
  assert 'x-map-imagery' not in head
  # Actual enhanced geometry lighting, independent cache identity.
  lighting_path=path+'?tilt=45&azimuth=135&lighting=day&light_quality=2&ambient=60&ao=90&shadow=80&shadow_softness=0'
  hard_lighting,h,lighting_cold=get(base,lighting_path);assert h['x-map-3d-cache']=='rendered' and hard_lighting!=day
  repeat,h,lighting_warm=get(base,lighting_path);assert repeat==hard_lighting and h['x-map-3d-cache']=='hit'
  soft_lighting,h,_=get(base,lighting_path.replace('shadow_softness=0','shadow_softness=5'));assert soft_lighting!=hard_lighting
  for name,data in [('lighting-hard',hard_lighting),('lighting-soft',soft_lighting)]: (OUT/f'{name}.png').write_bytes(data)
  try:get(base,path+'?light_quality=4')
  except urllib.error.HTTPError as e:assert e.code==400
  else:raise AssertionError('unbounded lighting quality')
  sensor_path=path+'?tilt=0&sensor=pan&gsd_cm=143&blur=2&haze=8&noise=3&noise_kind=2'
  pan,sens_head,sensor_cold=get(base,sensor_path)
  assert sens_head['x-map-imagery']=='synthetic-scene-not-satellite' and sens_head['x-map-3d-cache']=='rendered'
  assert pan!=top
  repeat,sens_head,sensor_warm=get(base,sensor_path)
  assert repeat==pan and sens_head['x-map-3d-cache']=='hit'
  optical,_,_=get(base,sensor_path.replace('sensor=pan','sensor=optical'));assert optical!=pan
  coarse,_,_=get(base,sensor_path.replace('gsd_cm=143','gsd_cm=1000'));assert coarse!=pan
  pixel,_,_=get(base,sensor_path.replace('sensor=pan','sensor=pixel'));assert pixel!=pan
  for name,data in [('synthetic-pan',pan),('synthetic-optical',optical),('synthetic-coarse',coarse),('synthetic-pixel',pixel)]: (OUT/f'{name}.png').write_bytes(data)
  try:get(base,path+'?sensor=pan&blur=9')
  except urllib.error.HTTPError as e:assert e.code==400
  else:raise AssertionError('unbounded sensor radius')
  ordinary,_,_=get(base,f'/tiles/buildings/{z}/{x}/{y}.png');assert ordinary[:8]==b'\x89PNG\r\n\x1a\n'
  # Real saved project scope, authored 3D paint, source revision and persistent cache namespace.
  project='/api/projects/oblique-fixture';created=json_request(base,project,'POST',{'title':'3D fixture','clone_configured':True});draft=created['active'];node=next(n for n in draft['nodes'] if n['id']=='buildings')
  project_path=project+path+'?tilt=45&azimuth=135&lighting=day';original,header,_=get(base,project_path);assert header['x-map-3d-cache']=='rendered'
  draft['view']={'lon':37.596,'lat':55.746,'zoom':17}
  node['style']['scene3d']={'role':'building','fixed_height_m':27,'fallback_height_m':10,'height_field':'height','levels_field':'building:levels','level_height_m':3.2,'color':[175,157,129]}
  saved=json_request(base,project,'PUT',draft);assert saved['revision']!=created['revision']
  changed,header,project_cold=get(base,project_path);assert changed!=original and header['x-map-3d-cache']=='rendered'
  warm_project,header,project_warm=get(base,project_path);assert warm_project==changed and header['x-map-3d-cache']=='hit'
  assert list((tmp/'cache').glob('*.bin')),'saved 3D tiles are stored on disk'
  p.terminate();p.wait(timeout=10)
  p=subprocess.Popen([str(BIN)],cwd=ROOT,env=env,stdout=log,stderr=subprocess.STDOUT)
  for _ in range(1200):
   assert p.poll() is None,'native renderer restart exited'
   try:
    if json.loads(get(base,'/healthz')[0])['status']=='ok':break
   except OSError:pass
   time.sleep(.1)
  else:raise AssertionError('native server restart readiness')
  persisted,header,restart_ms=get(base,project_path);assert persisted==changed and header['x-map-3d-cache']=='hit'
  for name,data in [('day',day),('night',night),('top',top),('ordinary-2d',ordinary)]: (OUT/f'{name}.png').write_bytes(data)
  result={'source':'Synthetic checked-in GeoJSON; fallback building heights are estimates, not measured','zxy':[z,x,y],'day_sha256':sha(day),'night_sha256':sha(night),'overhead_sha256':sha(top),'cold_http_ms':cold,'warm_http_ms':warm_ms,'sibling_http_ms':sibling_ms,'night_cold_http_ms':night_ms,'project_revision_cold_ms':project_cold,'project_revision_warm_ms':project_warm,'project_style_change_verified':True,'project_disk_png_verified':True,'project_restart_hit_ms':restart_ms,'lighting_cold_ms':lighting_cold,'lighting_warm_ms':lighting_warm,'sensor_cold_ms':sensor_cold,'sensor_warm_ms':sensor_warm,'sensor_cache_verified':True,'backend':'CPU reference','cache':'same response bytes on warm, sibling generated by cold 2×2 metatile'}
  print(json.dumps(result,ensure_ascii=False),flush=True);(OUT/'metrics.json').write_text(json.dumps(result,indent=2,ensure_ascii=False))
  chrome=os.environ.get('CHROME_BINARY')
  if chrome and (ROOT/'web/dist/index.html').is_file():
   from playwright.sync_api import sync_playwright
   with sync_playwright() as pw:
    browser=pw.chromium.launch(executable_path=chrome,args=['--no-sandbox','--disable-dev-shm-usage'])
    page=browser.new_page(viewport={'width':1440,'height':1000},color_scheme='dark');errors=[];tiles=[]
    page.on('pageerror',lambda e:errors.append(str(e)));page.on('response',lambda r:tiles.append((r.url,r.status)) if '/tiles3d/' in r.url and '.png' in r.url else None)
    page.goto(base+'/studio?project=oblique-fixture&lang=ru&glass=off');page.locator('#health[data-status=ok]').wait_for(timeout=90000);page.locator('.oblique-tab').click();page.locator('.oblique-controls').wait_for()
    page.wait_for_function("()=>document.querySelector('#zoomLabel')?.textContent==='z17'",timeout=90000)
    page.wait_for_function("()=>{const s=document.querySelector('.statusbar')?.textContent||'';return s.includes('3D CPU')||s.includes('3D · XYZ PNG')}",timeout=90000)
    settled="()=>{const el=document.querySelector('#tileStatus');return !!el&&!el.classList.contains('active')&&/PNG · [1-9]/.test(el.textContent||'')}"
    for _ in range(900):
     if any('lighting=day' in url and code==200 for url,code in tiles):break
     page.wait_for_timeout(100)
    else:raise AssertionError(('no day tiles',tiles[-10:]))
    page.wait_for_function(settled,timeout=90000);assert not errors,errors
    page.locator('[data-node-id="buildings"] .layer-name').click();page.get_by_text('3D-объекты',exact=True).click();page.wait_for_timeout(300)
    page.screenshot(path=str(OUT/'studio-3d-day.png'))
    page.locator('.oblique-controls summary').click();page.get_by_label('Освещение',exact=True).select_option('night');page.locator('.oblique-controls summary').click()
    for _ in range(900):
     if any('lighting=night' in url and code==200 for url,code in tiles):break
     page.wait_for_timeout(100)
    else:raise AssertionError(('no night tiles',tiles[-10:]))
    page.wait_for_function(settled,timeout=90000)
    page.screenshot(path=str(OUT/'studio-3d-night.png'))
    page.locator('.oblique-controls summary').click()
    page.get_by_label('Освещение',exact=True).select_option('day')
    page.get_by_label('Наклон 3D',exact=True).select_option('0')
    page.get_by_label('Имитация съёмки',exact=True).select_option('pan')
    page.locator('.oblique-controls summary').click()
    for _ in range(900):
     if any('sensor=pan' in url and code==200 for url,code in tiles):break
     page.wait_for_timeout(100)
    else:raise AssertionError(('no synthetic pan tiles',tiles[-10:]))
    page.wait_for_function(settled,timeout=90000)
    page.screenshot(path=str(OUT/'studio-synthetic-pan.png'))
    page.locator('.workspace-nav>button').nth(2).click();page.wait_for_function("()=>!document.querySelector('.oblique-controls')");assert not errors,errors;browser.close()
 finally:
  p.terminate()
  try:p.wait(timeout=10)
  except subprocess.TimeoutExpired:p.kill();p.wait()
