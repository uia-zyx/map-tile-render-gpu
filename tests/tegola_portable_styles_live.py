#!/usr/bin/env python3
"""Actual standard MVT portable styling through native PNG and the Studio MapLibre camera."""
import io,json,math,os,pathlib,re,shutil,socket,subprocess,sys,tempfile,time
from urllib.request import urlopen,Request
from urllib.parse import urlencode,urlsplit
from PIL import Image
from playwright.sync_api import sync_playwright
ROOT=pathlib.Path(__file__).resolve().parents[1]
BIN=pathlib.Path(sys.argv[1]).resolve();GO=pathlib.Path(sys.argv[2]).resolve();CONTAINER=sys.argv[3]
OUT=pathlib.Path(sys.argv[4]).resolve();OUT.mkdir(parents=True,exist_ok=True)
def sql(q):
    return subprocess.check_output(['docker','exec',CONTAINER,'psql','-XAt','-v','ON_ERROR_STOP=1','-U','postgres','-d','map_test','-c',q],text=True).strip()
def count():
    return int(sql("SELECT coalesce(sum(calls),0) FROM pg_stat_statements WHERE userid=(SELECT oid FROM pg_roles WHERE rolname='map_reader') AND query ILIKE '%ST_AsMVT%'"))
def req(base,path,body=None,method='GET'):
    r=Request(base+path,data=None if body is None else json.dumps(body).encode(),headers={} if body is None else {'Content-Type':'application/json'},method=method)
    with urlopen(r,timeout=60) as response:
        return response.read()
def js(base,path,body=None,method='GET'):
    return json.loads(req(base,path,body,method))
def colors(raw):
    rgb=list(Image.open(io.BytesIO(raw)).convert('RGB').getdata())
    return dict(green=sum(g>230 and r<30 and b<30 for r,g,b in rgb),blue=sum(b>230 and r<30 and g<30 for r,g,b in rgb),cyan=sum(b>230 and g>230 and r<30 for r,g,b in rgb),magenta=sum(r>230 and b>230 and g<30 for r,g,b in rgb),yellow=sum(r>230 and g>230 and b<30 for r,g,b in rgb),red=sum(r>230 and g<30 and b<30 for r,g,b in rgb))
def require_colors(raw,red=False):
    c=colors(raw)
    assert c['green' if not red else 'red']>200 and all(c[k]>15 for k in ('blue','cyan','magenta','yellow')),c
    return c
def css_rgba(value):
    # The style compiler may encode alpha in either an opaque hex color or
    # an RGBA color. CSS rgba() alpha is in [0,1], not an RGB byte.
    if re.fullmatch(r'#[0-9a-fA-F]{6}',value):
        return tuple(int(value[i:i+2],16) for i in (1,3,5))+(1.,)
    m=re.fullmatch(r'rgba\(\s*(\d+)\s*,\s*(\d+)\s*,\s*(\d+)\s*,\s*([0-9.]+)\s*\)',value)
    assert m,value
    rgba=tuple(int(x) for x in m.groups()[:3])+(float(m.group(4)),)
    assert all(0<=x<=255 for x in rgba[:3]) and 0<=rgba[3]<=1,rgba
    return rgba
def require_park_paint(style,expected):
    # Check the precise layer, authorized property, category and fallback;
    # don't grep the whole style JSON for a particular CSS representation.
    layer=next(l for l in style['layers'] if l['id']=='park:fill')
    assert layer['type']=='fill',layer
    paint=layer['paint'];color=paint['fill-color'];opacity=paint['fill-opacity']
    def branch(expr,name):
        assert isinstance(expr,list) and len(expr)==5 and expr[:3]==['match',['get','name'],'park'],expr
        return expr[3 if name=='park' else 4]
    for name in ('park','second park',None):
        rgba=css_rgba(branch(color,name))
        alpha=branch(opacity,name) if isinstance(opacity,list) else opacity
        assert isinstance(alpha,(float,int)) and not isinstance(alpha,bool) and 0<=alpha<=1,paint
        # Native fixture has opaque selected fill and a fully transparent
        # fallback. The effective alpha is the color alpha times layer paint.
        assert rgba[:3]==(expected if name=='park' else (0,0,0)),paint
        assert rgba[3]*alpha==(1 if name=='park' else 0),paint
    return layer

def require_road_width(raw,dpr):
    # The fixture has a 15px blue casing and 6px cyan core at native XYZ14.
    # Measure solid-colored vertical runs in the actual Studio canvas rather
    # than rely on nominal JSON widths: MapLibre's 256px TileJSON path used
    # to draw both strokes about twice as wide. Allow antialiasing/subpixel
    # differences and require substantial support along the horizontal road.
    im=Image.open(io.BytesIO(raw)).convert('RGB');px=im.load();profiles=[]
    for x in range(im.width):
        run=core=0
        for y in range(im.height+1):
            if y<im.height:
                r,g,b=px[x,y]
                if r<30 and b>230:
                    run+=1;core+=g>230;continue
            if core>=2*dpr and run-core>=2*dpr:profiles.append((core/dpr,run/dpr))
            run=core=0
    assert len(profiles)>15*dpr,profiles
    widths=sorted(x[0] for x in profiles);casings=sorted(x[1] for x in profiles)
    core=widths[len(widths)//2];casing=casings[len(casings)//2]
    assert 4<=core<=8 and 12<=casing<=18,(core,casing)

def require_browser_colors(browser,base,w,h,red=False):
    page=browser.new_page(viewport={'width':w,'height':h},device_scale_factor=2 if w<600 else 1);errors=[];requests=[]
    try:
        page.on('pageerror',lambda e:errors.append(str(e)));page.on('request',lambda r:requests.append(r.url))
        page.goto(base+'/studio?project=portable-style&lang=ru')
        page.locator('#health[data-status=ok]').wait_for(state='attached')
        canvas=page.locator('#map canvas.maplibregl-canvas');canvas.wait_for(state='attached',timeout=120000)
        page.evaluate("window.__rmsCanvas=document.querySelector('#map canvas.maplibregl-canvas')")
        before=len(requests);page.get_by_role('button',name='PBF + JSON',exact=True).click()
        page.wait_for_function("document.querySelector('[data-vector-state=ready],[data-vector-state=error]')!==null",timeout=120000)
        assert page.locator('[data-vector-state=ready]').count()==1,page.locator('.maplibre-state').inner_text()
        assert page.evaluate("!!window.__rmsCanvas && window.__rmsCanvas===document.querySelector('#map canvas.maplibregl-canvas')")
        file=f'portable-pbf-{w}'+('-red' if red else '')+'.png'
        raw=page.locator('#map').screenshot(path=str(OUT/file));require_colors(raw,red=red)
        # Inspect the canvas itself, not HTML controls that could happen to
        # be red or green. A stale copy of the previous paint must be absent.
        canvas_raw=canvas.screenshot();c=require_colors(canvas_raw,red=red)
        require_road_width(canvas_raw,2 if w<600 else 1)
        assert c['green' if red else 'red']==0,c
        assert any('/tegola/tiles/14/' in u for u in requests[before:])
        assert not errors,errors
    finally:page.close()

def leaves(nodes):
    for n in nodes:
        if n['kind']=='layer':yield n
        elif n['kind']=='group':yield from leaves(n['children'])
def run():
    # This database is the workflow's disposable private Docker fixture. The
    # renderer continues to run solely under the existing read-only role.
    sql("""CREATE TABLE map_tile_test.portable_lines (name text,geom geometry(LineString,3857) NOT NULL);
    INSERT INTO map_tile_test.portable_lines SELECT 'line',ST_MakeLine(ST_Translate(c,-350,-120),ST_Translate(c,350,-120)) FROM (SELECT ST_Centroid(ST_TileEnvelope(14,5000,5000)) c) center;
    CREATE INDEX ON map_tile_test.portable_lines USING gist(geom);
    GRANT SELECT ON map_tile_test.portable_lines TO map_reader;""")
    with tempfile.TemporaryDirectory() as td:
        root=pathlib.Path(td)
        for n in ('projects','export','cache','ipc'):(root/n).mkdir(mode=0o700)
        with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
        base=f'http://127.0.0.1:{port}';lon=(5000.5/16384)*360-180;lat=math.degrees(math.atan(math.sinh(math.pi*(1-2*5000.5/16384))))
        layers=[
            {'id':'park','title':'Park','kind':'postgis','style':{'generalize':False,'fill':[0,0,0,0],'stroke':[0,0,0,0],'width':0,'point':[0,0,0,0],'radius':0,'feature_fill':{'field':'name','categories':{'park':[0,1,0,1]}}}},
            {'id':'road','title':'Road','kind':'postgis','style':{'generalize':False,'fill':[0,0,0,0],'stroke':[0,1,1,1],'width':4,'point':[0,0,0,0],'radius':0,'casing':{'color':[0,0,1,1],'width':10},'line_options':{'cap':'butt','join':'bevel','width_stops':[[10,1],[14,1.5],[18,2]]}}},
            {'id':'poi','title':'POI','kind':'postgis','style':{'generalize':False,'fill':[0,0,0,0],'stroke':[0,0,0,0],'width':0,'point':[1,0,1,1],'radius':8,'point_outline':{'color':[1,1,0,1],'width':3}}}
        ]
        tables=[{'id':i,'schema':'map_tile_test','table':t,'geometry_column':'geom'} for i,t in [('parks','tegola_polygons'),('roads','portable_lines'),('pois','tegola_points')]]
        cfg={'renderer':'cpu','view':{'lon':lon,'lat':lat,'zoom':14},'layers':layers,'catalog':{'sources':[{'id':'fixture','title':'Portable style read-only fixture','dsn_env':'MAP_TILE_TEST_POSTGIS_DSN','tables':tables}],'trees':[{'source_id':'fixture','table_id':t['id'],'nodes':[{'kind':'layer','layer_id':l['id']}]} for t,l in zip(tables,layers)]}}
        conf=root/'config.json';conf.write_text(json.dumps(cfg))
        env={k:v for k,v in os.environ.items() if not k.startswith('MAP_') or k=='MAP_TILE_TEST_POSTGIS_DSN'}
        env.update(MAP_CONFIG=str(conf),MAP_BIND=f'127.0.0.1:{port}',MAP_WEB_DIST=str(ROOT/'web/dist'),MAP_PROJECTS_DIR=str(root/'projects'),MAP_TEGOLA_PROJECT_EXPORT_ROOT=str(root/'export'),MAP_TEGOLA_CACHE_ROOT=str(root/'cache'),MAP_TEGOLA_IPC_ROOT=str(root/'ipc'),MAP_TEGOLA_IPC_BINARY=str(GO),MAP_TEGOLA_ACTIVATION='1',MAP_MVT_ENABLE='1',MAP_TEGOLA_EXTERNAL_REVISIONS_JSON='{"fixture":"fixture-v1"}',MAP_TEGOLA_PROJECT_FIELDS_JSON='{"project/portable-style/park":["name"]}',MAP_TILEJSON_ORIGIN=base)
        with (root/'server.log').open('wb') as log:
            proc=subprocess.Popen([str(BIN)],cwd=ROOT,env=env,stdout=log,stderr=log)
            try:
                for _ in range(200):
                    assert proc.poll() is None
                    try:
                        if js(base,'/healthz')['status']=='ok':break
                    except OSError:pass
                    time.sleep(.15)
                else:raise AssertionError('server not ready')
                prefix='/api/projects/portable-style'
                project=js(base,prefix,{'title':'Portable style','clone_configured':True},'POST')
                rev=project['revision'];draft=project['active']
                plan=js(base,prefix+'/tegola/plan',{'revision':rev,'cache_maxzoom':14},'POST')
                assert plan['compile_ready'] and plan['maplibre_style_compatible'] and plan['query_groups']==3,plan
                # Independently render the authoritative native style BEFORE freezing
                # PBF. The plan retains the shared-extent warnings for styles
                # whose native context cannot fit a standard overzoomed tile.
                tile=prefix+'/composite/14/5000/5000.png?layers=park,road,poi&priorities=0,1,2&buffer=4&renderer=cpu'
                raw=req(base,tile);(OUT/'portable-native-exact.png').write_bytes(raw)
                native=require_colors(raw)
                assert any(x['reason']=='shared_extent_requires_covered_viewport' for x in plan['native_fidelity_issues']),plan
                activated=js(base,prefix+'/tegola/activate',{'revision':rev,'cache_maxzoom':14,'probe':[14,5000,5000],'allow_quantized_preview':True},'POST')
                mid=activated['map']
                query=urlencode({'map':mid,'rev':rev})
                style=js(base,prefix+'/tegola/style.json?'+query)
                paint={l['id']:l for l in style['layers']}
                require_park_paint(style,(0,255,0))
                assert paint['road:line']['layout']['line-cap']=='butt' and paint['road:line']['layout']['line-join']=='bevel',paint
                assert paint['road:casing']['paint']['line-width'][3+2*14+1]==15 and paint['road:line']['paint']['line-width'][3+2*14+1]==6,paint
                assert paint['poi:circle']['paint']['circle-stroke-width']==3,paint
                raw_pbf=req(base,prefix+'/tegola/tiles/14/5000/5000.pbf?'+query);assert raw_pbf
                warm=count();assert req(base,prefix+'/tegola/tiles/14/5000/5000.pbf?'+query)==raw_pbf
                assert count()==warm
                # Paint-only change: same authorized feature field and physical
                # query. Neither the worker nor the vector cache should rebuild.
                park=next(n for n in leaves(draft['nodes']) if n['id']=='park')
                park['style']['feature_fill']['categories']['park']=[1,0,0,1]
                updated=js(base,prefix,draft,'PUT');new=updated['revision']
                status=js(base,prefix+'/tegola/status')
                assert status['available'] and status['map']==mid and status['style_revision']==new and not status['maplibre_unsupported'],status
                newquery=urlencode({'map':mid,'rev':new})
                painted=js(base,prefix+'/tegola/style.json?'+newquery)
                require_park_paint(painted,(255,0,0))
                assert req(base,prefix+'/tegola/tiles/14/5000/5000.pbf?'+newquery)==raw_pbf and count()==warm
                with sync_playwright() as pw:
                    browser=pw.chromium.launch(executable_path=shutil.which('google-chrome') or shutil.which('chromium'),args=['--no-sandbox','--disable-dev-shm-usage','--use-gl=angle','--use-angle=swiftshader','--enable-unsafe-swiftshader'])
                    # Observe the red repaint in the actual PBF canvas before
                    # restoring green, while retaining the immutable map/SQL checks.
                    require_browser_colors(browser,base,1280,900,red=True)
                    # Repaint back to green, keeping the same immutable vector map.
                    rev_draft=updated['active'];next(n for n in leaves(rev_draft['nodes']) if n['id']=='park')['style']['feature_fill']['categories']['park']=[0,1,0,1]
                    new=js(base,prefix,rev_draft,'PUT')['revision']
                    assert js(base,prefix+'/tegola/status')['map']==mid
                    require_park_paint(js(base,prefix+'/tegola/style.json?'+urlencode({'map':mid,'rev':new})),(0,255,0))
                    for w,h in ((1280,900),(390,844)):
                        require_browser_colors(browser,base,w,h)
                    browser.close()
                print('TEGOLA_PORTABLE_MAPLIBRE_ACTUAL_PASS categorical fill transparent fallback, solid casing, line cap/join and zoom widths, point outline; actual vector browser desktop/mobile and authoritative pre-activation native PNG; shared-extent notices retained; paint-only vector generation and SQL unchanged',native)
            finally:
                proc.terminate()
                try:proc.wait(timeout=20)
                except subprocess.TimeoutExpired:proc.kill();proc.wait()
                uri=env['MAP_TILE_TEST_POSTGIS_DSN'];pw=urlsplit(uri).password
                (OUT/'portable-style.log').write_text((root/'server.log').read_text(errors='replace').replace(uri,'<redacted>').replace(pw,'<redacted>'))
if __name__=='__main__':run()
