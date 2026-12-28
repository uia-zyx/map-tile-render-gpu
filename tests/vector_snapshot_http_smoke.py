"""Managed immutable MBTiles writer/decode oracle; optional real PostGIS + offline native renderer."""
import base64,io,json,math,os,pathlib,sqlite3,sys,tempfile,time
from PIL import Image
from vector_mbtiles_http_smoke import msg,vi,feature,ROOT
from metatile_http_smoke import Native,xyz
READER=(ROOT/'src/server/api/vector_mbtiles.py').read_text().split("if __name__=='__main__':")[0]
WRITER=(ROOT/'src/server/api/vector_snapshot_writer.py').read_text()

def make_mvt(points,identity):
    f=feature(2,[points],[0,0,1,1])
    return msg(3,msg(1,b'roads')+msg(2,f)+msg(3,b'_snapshot_id')+msg(3,b'name')+msg(4,msg(1,identity.encode()))+msg(4,msg(1,b'Road'))+vi(5,4096)+vi(15,2))

def writer_oracle(root):
    ns={};exec(READER+'\n'+WRITER,ns)
    # Test the real writer in the disposable fixture even on small CI volumes,
    # without changing the production reserve constant or exposing an override.
    ns['RESERVE']=0
    fields={'_snapshot_id':'String','name':'String'}
    head={'name':'test','tiles':4,'min_zoom':2,'max_zoom':2,'revision':'test-revision','bounds':[-90,-66,90,66],'ranges':[[2,1,2,1,2]],'layers':[{'id':'roads','fields':fields,'minzoom':2,'maxzoom':2}]}
    rows=[dict(z=2,x=x,y=y,pbf=base64.b64encode(make_mvt([(3600,2000),(4500,2000)] if x==1 else [(-496,2000),(404,2000)],'shared') if y==1 else b'').decode(),counts={'roads':1 if y==1 else 0}) for y in (1,2) for x in (1,2)]
    def write(path,rows):
        old=sys.stdin;sys.stdin=io.StringIO('\n'.join(map(json.dumps,[head,*rows]))+'\n')
        try:ns['write_snapshot'](str(path))
        finally:sys.stdin=old
    path=root/'sealed.mbtiles';write(path,rows)
    db=ns['open_archive'](str(path));meta=ns['metadata'](db,'roads',list(fields))
    assert meta['sealed'] and meta['ranges']==head['ranges']
    a,b=[ns['decode'](db.execute('SELECT tile_data FROM tiles WHERE zoom_level=2 AND tile_column=? AND tile_row=2',(x,)).fetchone()[0],'roads',fields,2,x,1,True)['features'][0] for x in (1,2)]
    assert a['id']==b['id']=='shared' and a['geometry']==b['geometry'],(a,b)
    # Explicit covered empty row vs absent/outside row.
    assert ns['decode'](db.execute('SELECT tile_data FROM tiles WHERE tile_column=1 AND tile_row=1').fetchone()[0],'roads',fields,2,1,2,True)['features']==[]
    db.close()
    partial=root/'partial.mbtiles'
    try:write(partial,rows[:-1]);raise AssertionError('incomplete writer accepted')
    except ValueError:pass
    with sqlite3.connect(partial) as db:assert not db.execute("SELECT value FROM metadata WHERE name='rustmap_snapshot'").fetchall()
    from subprocess import run
    with sqlite3.connect(path) as db:db.execute('DELETE FROM tiles WHERE tile_column=1 AND tile_row=1')
    for x,y in [(1,2),(0,1)]:
        check=run([sys.executable,'-I',str(ROOT/'src/server/api/vector_mbtiles.py'),'tile',str(path),'roads',json.dumps(list(fields)),str(2),str(x),str(y)],capture_output=True)
        assert check.returncode!=0,'missing or uncovered sealed tile masqueraded as empty'
    print('SNAPSHOT WRITER PASS: TMS, explicit empty coverage, stable shared fragment identity and coordinate equality, incomplete/corrupt coverage refused')

def native(binary,root):
    live=root/'live';live.mkdir();snap=root/'snapshots';snap.mkdir()
    style={'point':[1,0,0,1],'radius':8,'generalize':False}
    cfg={'renderer':'cpu','layers':[{'id':'places','title':'Places','kind':'postgis','style':style}],
      'catalog':{'sources':[{'id':'fixture','title':'Fixture','dsn_env':'MAP_TILE_TEST_POSTGIS_DSN','tables':[{'id':'places','schema':'map_tile_test','table':'places','geometry_column':'geom'}]}],
       'trees':[{'source_id':'fixture','table_id':'places','nodes':[{'kind':'layer','layer_id':'places','filter':{'op':'eq','column':'id','value':'A'}}]}]}}
    (live/'config.json').write_text(json.dumps(cfg))
    s=Native(binary,live,root/'live.log',live/'projects',{'MAP_TILE_TEST_POSTGIS_DSN':os.environ['MAP_TILE_TEST_POSTGIS_DSN'],'MAP_VECTOR_SNAPSHOTS_DIR':str(snap)})
    p='/api/projects/live'
    try:
        project=s.json(p,{'title':'Snapshot test','clone_configured':True},'POST')
        req={'revision':project['revision'],'bounds':[37.59,55.69,37.61,55.71],'min_zoom':14,'max_zoom':15,'layer_ids':['places']}
        plan=s.json(p+'/vector-snapshot/plan',req,'POST');assert plan['enabled'] and plan['plan']['tile_count']>1
        invalid={**req,'revision':'0'*32};assert s.call(p+'/vector-snapshot',invalid,'POST')[0]>=400
        job=s.json(p+'/vector-snapshot',req,'POST')
        deadline=time.monotonic()+120
        while time.monotonic()<deadline:
            job=s.json(p+'/vector-snapshot')
            if job['state']!='running':break
            time.sleep(.15)
        assert job['state']=='complete', (job,(root/'live.log').read_text()[-4000:])
        assert job['done']==job['total']==plan['plan']['tile_count']
        assert list(snap.iterdir())==[snap/job['id']]
        folder=snap/job['id'];f=json.loads((folder/'config.json').read_text())
        assert 'catalog' not in f and all(x['kind']=='vector' and 'dsn_env' not in x for x in f['layers'])
        db=sqlite3.connect(folder/'map.mbtiles');assert db.execute('SELECT count(*) FROM tiles').fetchone()[0]==job['total'];db.close()
    finally:s.close()
    off=root/'offline';off.mkdir();(off/'config.json').write_text(json.dumps(f))
    # No live DB alias/config. Give the usual DSN a deliberately unreachable
    # local port; any accidental SQL data fallback would fail.
    s=Native(binary,off,root/'offline.log',off/'projects',{'MAP_TILE_TEST_POSTGIS_DSN':'host=127.0.0.1 port=1 dbname=unavailable connect_timeout=1'})
    try:
        z=14;n=1<<z;x=int((37.6+180)/360*n);y=int((1-math.asinh(math.tan(math.radians(55.7)))/math.pi)/2*n)
        url=xyz(['places'],z,x,y);before=s.get(url)[0]
        a=Image.open(io.BytesIO(before)).convert('RGBA');assert any(r>200 and g<20 and b<20 and alpha for r,g,b,alpha in a.getdata())
        new={**style,'point':[0,0,1,1]}
        code,_,after,_=s.call(f'/composite/{z}/{x}/{y}.png',{'layers':[{'id':'places','style':new}],'renderer':'cpu'},'POST')
        assert code==200 and before!=after
        assert any(b>200 and r<20 and g<20 and alpha for r,g,b,alpha in Image.open(io.BytesIO(after)).convert('RGBA').getdata())
        assert s.json('/healthz')['postgis_query_cache']['queries_started']==0
        assert s.call(f'/tiles/places/{z}/0/0.png')[0]>=400
        pp='/api/projects/offline';draft=s.json(pp,{'title':'Offline','clone_configured':True},'POST')['active']
        draft['nodes'][0]['filter']={'op':'ne','column':'id','value':'A'}
        assert s.call(pp,draft,'PUT')[0]>=400,'frozen source filter edit accepted'
        print('SNAPSHOT NATIVE PASS: real PostgreSQL capture, no DB data alias and unreachable DSN, saved source filter frozen, graphic recolor actual PNG, queries=0')
    finally:s.close()

if __name__=='__main__':
    with tempfile.TemporaryDirectory() as work:
        root=pathlib.Path(work);writer_oracle(root)
        if len(sys.argv)>1:native(pathlib.Path(sys.argv[1]).resolve(),root)
