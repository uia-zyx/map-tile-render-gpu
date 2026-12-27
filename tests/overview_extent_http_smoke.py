"""CPU composite and WMS exact visible pixels for dense coarse native sources."""
import io,json,math,os,pathlib,socket,subprocess,sys,tempfile,time,urllib.request,urllib.parse
from PIL import Image
BIN=pathlib.Path(sys.argv[1]).resolve(); ROOT=pathlib.Path(__file__).resolve().parents[1]
with tempfile.TemporaryDirectory() as d:
    root=pathlib.Path(d)
    styles=[{'fill':[0.1,0.6,0.2,1],'stroke':[0.3,0.1,0.1,1],'width':2,'generalize':True,'generalization':{'max_zoom':12,'min_polygon_bbox_px2':4,'min_line_extent_px':1,'aggregate_buildings':False}}, {'stroke':[0.1,0.2,0.9,1],'width':2,'generalize':True,'generalization':{'max_zoom':12,'min_polygon_bbox_px2':4,'min_line_extent_px':1,'aggregate_buildings':False}}]
    layers=[];trees=[];tables=[]
    for k,kind in enumerate(('polygon','line')):
        table='overview_perf_'+kind;tables.append({'id':table,'schema':'map_tile_test','table':table,'geometry_column':'geom'})
        nodes=[]
        for id,flt in ((kind,None),(kind+'-oracle',{'op':'lte','column':'id','value':12000})):
            layers.append({'id':id,'title':id,'kind':'postgis','style':styles[k],'postgis_simplify_m':60})
            nodes.append({'kind':'layer','layer_id':id,**({'filter':flt} if flt else {})})
        trees.append({'source_id':'fixture','table_id':table,'nodes':nodes})
    (root/'config.json').write_text(json.dumps({'renderer':'cpu','view':{'lon':0,'lat':0,'zoom':8},'layers':layers,'catalog':{'sources':[{'id':'fixture','title':'Fixture','dsn_env':'MAP_TILE_TEST_POSTGIS_DSN','tables':tables}],'trees':trees}}))
    with socket.socket() as s:s.bind(('127.0.0.1',0));port=s.getsockname()[1]
    base=f'http://127.0.0.1:{port}';env={k:v for k,v in os.environ.items() if not k.startswith('MAP_') or k=='MAP_TILE_TEST_POSTGIS_DSN'}
    env.update(MAP_BIND=f'127.0.0.1:{port}',MAP_RENDERER='cpu',MAP_CONFIG=str(root/'config.json'),MAP_WEB_DIST=str(ROOT/'web/dist'),MAP_AI_ENABLE='0',MAP_POSTGIS_PARENT_ZOOM='off',MAP_POSTGIS_QUERY_CACHE_MODE='off',MAP_DISK_TILE_CACHE_MODE='off')
    with (root/'server.log').open('w+') as log:
        proc=subprocess.Popen([str(BIN)],cwd=root,env=env,stdout=log,stderr=log)
        try:
            for _ in range(200):
                assert proc.poll() is None
                try:
                    with urllib.request.urlopen(base+'/healthz',timeout=1) as r:
                        if json.load(r)['status']=='ok':break
                except OSError:pass
                time.sleep(.15)
            else:raise AssertionError('renderer readiness')
            def tile(layers):
                url=base+'/composite/8/128/128.png?'+urllib.parse.urlencode(dict(layers=layers,renderer='cpu'))
                start=time.perf_counter()
                with urllib.request.urlopen(url,timeout=60) as r:
                    assert r.headers.get('X-Map-Partial') is None
                    return r.read(),(time.perf_counter()-start)*1000
            dense,ms=tile('polygon,line');oracle,_=tile('polygon-oracle,line-oracle')
            assert dense==oracle and Image.open(io.BytesIO(dense)).convert('RGBA').getchannel('A').getbbox()
            span=2*20037508.342789244/256
            params=dict(SERVICE='WMS',VERSION='1.1.1',REQUEST='GetMap',SRS='EPSG:3857',BBOX=f'0,{-span},{span},0',WIDTH=256,HEIGHT=256,LAYERS='polygon,line',STYLES='',FORMAT='image/png',TRANSPARENT='TRUE',DECLUTTER='shared',renderer='cpu')
            with urllib.request.urlopen(base+'/wms?'+urllib.parse.urlencode(params),timeout=60) as r:assert r.read()==dense
            print(f'OVERVIEW EXTENT HTTP PASS: complete >100k each polygon and line composite, exact oracle PNG and WMS, {ms:.2f}ms')
        except Exception:
            log.seek(0); print(log.read()[-8000:]);raise
        finally:proc.terminate();proc.wait(timeout=15)
