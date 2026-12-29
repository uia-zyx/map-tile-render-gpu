"""Real PostGIS filtered full-feature archive -> offline XYZ (no DB alias)."""
import io,json,math,os,pathlib,sqlite3,sys,tempfile,time,subprocess
from PIL import Image,ImageChops
from urllib.request import Request,urlopen
from urllib.error import HTTPError
from metatile_http_smoke import Native,xyz
def tile(z,lon,lat):
    n=2**z
    return int((lon+180)/360*n),int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*n)
def wait(s,p):
    deadline=time.monotonic()+120
    while time.monotonic()<deadline:
        j=s.json(p+'/vector-snapshot')
        if j['state'] not in ('running','publishing'):return j
        time.sleep(.2)
    raise AssertionError('snapshot timed out')
def put(s,p,draft,rev):
    req=Request(s.base+p,method='PUT',data=json.dumps(draft).encode(),headers={'Content-Type':'application/json','If-Match':'"'+rev+'"'})
    try:
        with urlopen(req,timeout=15) as res:return res.status,json.loads(res.read())
    except HTTPError as e:return e.code,e.read()
def native(binary,container,root):
    live=root/'live';live.mkdir();snap=root/'snapshots';snap.mkdir()
    style={'point':[1,0,0,1],'radius':8,'generalize':False}
    cfg={'renderer':'cpu','layers':[{'id':i,'title':i,'kind':'postgis','style':style} for i in ('places','three-d')],
      'catalog':{'sources':[{'id':'fixture','title':'Fixture','dsn_env':'MAP_TILE_TEST_POSTGIS_DSN','tables':[{'id':i,'schema':'map_tile_test','table':table,'geometry_column':'geom'} for i,table in [('places','places'),('three-d','wkb_z')]]}],
       'trees':[{'source_id':'fixture','table_id':i,'nodes':[{'kind':'layer','layer_id':i,**({'filter':{'op':'eq','column':'id','value':'A'}} if i=='places' else {})}]} for i in ('places','three-d')]}}
    (live/'config.json').write_text(json.dumps(cfg));env={'MAP_TILE_TEST_POSTGIS_DSN':os.environ['MAP_TILE_TEST_POSTGIS_DSN'],'MAP_VECTOR_SNAPSHOTS_DIR':str(snap)}
    s=Native(binary,live,root/'live.log',live/'projects',env)
    p='/api/projects/live';expected={}
    try:
        project=s.json(p,{'title':'Snapshot test','clone_configured':True},'POST')
        req={'revision':project['revision'],'layer_ids':['places'],'max_bytes':1024**3}
        plan=s.json(p+'/vector-snapshot/plan',req,'POST')
        assert plan['scope']=='all_available_filtered_source_rows' and plan['whole_earth_claim'] is False
        assert s.call(p+'/vector-snapshot',{**req,'revision':'0'*32},'POST')[0]>=400
        for z in [0,14,18,22]:
            x,y=tile(z,37.6,55.7);url=f'/tiles/places/{z}/{x}/{y}.png?renderer=cpu'
            expected[z]=s.get(p+url)[0]
            assert Image.open(io.BytesIO(expected[z])).convert('RGBA').getbbox()
        s.json(p+'/vector-snapshot',req,'POST');job=wait(s,p)
        assert job['state']=='complete',(job,(root/'live.log').read_text()[-4000:])
        assert job['features']==1 and job['finished_layers']==1
        folder=snap/job['id'];f=json.loads((folder/'config.json').read_text())
        assert 'catalog' not in f and all(x['kind']=='vector' and 'dsn_env' not in x for x in f['layers'])
        with sqlite3.connect(folder/'map.rmsvector') as db:
            feature,ewkb=db.execute('SELECT feature,ewkb FROM features').fetchone()
            expected_wkb=subprocess.check_output(['docker','exec',container,'psql','-XAt','-U','postgres','-d','map_test','-c',"SELECT encode(ST_AsEWKB(geom),'hex') FROM map_tile_test.places WHERE id='A'"],text=True).strip()
            assert ewkb.hex()==expected_wkb and json.loads(feature)['properties']=={'id':'A'}
            assert json.loads(db.execute("SELECT value FROM metadata WHERE key='manifest'").fetchone()[0])['complete']
        assert s.json(p)['revision']==project['revision'],'original project changed'
        s.json(p+'/vector-snapshot',{**req,'layer_ids':['three-d']},'POST')
        rejected=wait(s,p);assert rejected['state']=='failed',rejected
        assert [x for x in snap.iterdir() if x.is_dir()]==[folder],'failed capture published partial archive'
    finally:s.close()
    # Persisted completed archive can be found after restart, even after a later failed attempt.
    s=Native(binary,live,root/'restart.log',live/'projects',env)
    try:assert s.json(p+'/vector-snapshot')['id']==job['id']
    finally:s.close()
    # Independent runtime contains no DB aliases. Intentionally broken DSN.
    s=Native(binary,folder,root/'offline.log',root/'offline-projects',{'MAP_TILE_TEST_POSTGIS_DSN':'host=127.0.0.1 port=1 dbname=unavailable connect_timeout=1'})
    try:
        for z in [0,14,18,22]:
            x,y=tile(z,37.6,55.7);url=f'/tiles/places/{z}/{x}/{y}.png?renderer=cpu'
            got=s.get(url)[0]
            a,b=[Image.open(io.BytesIO(v)).convert('RGBA') for v in (expected[z],got)]
            assert a.tobytes()==b.tobytes(),('offline pixel mismatch',z)
        x,y=tile(22,12.4,41.9)
        assert not Image.open(io.BytesIO(s.get(f'/tiles/places/22/{x}/{y}.png?renderer=cpu')[0])).convert('RGBA').getbbox(),'excluded source feature leaked'
        pp='/api/projects/offline';project=s.json(pp,{'title':'Offline','clone_configured':True},'POST');draft=project['active']
        draft['nodes'][0]['style']['point']=[0,0,1,1]
        code,updated=put(s,pp,draft,project['revision']);assert code==200,updated
        x,y=tile(22,37.6,55.7)
        after=s.get(pp+f'/tiles/places/22/{x}/{y}.png?renderer=cpu')[0]
        assert any(b>200 and r<20 and a for r,g,b,a in Image.open(io.BytesIO(after)).convert('RGBA').getdata())
        draft=updated['active'];draft['nodes'][0]['filter']={'op':'ne','column':'id','value':'A'}
        assert put(s,pp,draft,updated['revision'])[0]>=400,'frozen source filter edit accepted'
        assert s.json('/healthz')['postgis_query_cache']['queries_started']==0
        print('FULL_VECTOR_SNAPSHOT_NATIVE_PASS: original EWKB exact, filtered attrs, independent restart, z0/14/18/22 exact pixels, empty excluded point, repaint, frozen filter, zero PostGIS queries')
    finally:s.close()
if __name__=='__main__':
    with tempfile.TemporaryDirectory() as work:native(pathlib.Path(sys.argv[1]).resolve(),sys.argv[2],pathlib.Path(work))
