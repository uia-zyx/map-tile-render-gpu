"""Real filtered PostGIS full-feature archive -> native offline SQLite, XYZ parity."""
import io,json,math,os,pathlib,sqlite3,sys,tempfile,time,subprocess,shlex,statistics,shutil
from PIL import Image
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
def rgba(data):return Image.open(io.BytesIO(data)).convert('RGBA')
def pg(container,sql):
    return subprocess.check_output(['docker','exec',container,'psql','-XAt','-U','postgres','-d','map_test','-c',sql],text=True).strip()
def db_calls(container):
    return int(pg(container,"SELECT COALESCE(sum(calls),0) FROM pg_stat_statements WHERE userid=(SELECT oid FROM pg_roles WHERE rolname='map_reader') AND dbid=(SELECT oid FROM pg_database WHERE datname='map_test')"))
def browser_capture(s,container,root,output,revision):
    coordination=root/'snapshot-browser-coordination';coordination.mkdir()
    node=pathlib.Path(__file__).with_name('full_vector_snapshot_browser_smoke.mjs')
    browser=subprocess.Popen(['node',str(node),s.base,str(output),str(coordination),revision])
    lock=None;pid=None
    def marker(name,seconds=60):
        deadline=time.monotonic()+seconds
        while time.monotonic()<deadline:
            if (coordination/name).exists():return
            assert browser.poll() is None,('browser stopped',browser.returncode,name)
            time.sleep(.15)
        raise AssertionError('browser marker timeout: '+name)
    try:
        marker('plan-ready')
        # Test fixture only: hold the table's real AccessExclusiveLock so the
        # capture cannot complete before the UI's native cancellation request.
        lock=subprocess.Popen(['docker','exec','-e','PGAPPNAME=rustmap_snapshot_browser_lock',container,'psql','-XAt','-U','postgres','-d','map_test','-c','BEGIN; LOCK TABLE map_tile_test.snapshot_areas IN ACCESS EXCLUSIVE MODE; SELECT pg_sleep(60); COMMIT;'],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
        deadline=time.monotonic()+15
        while time.monotonic()<deadline:
            assert lock.poll() is None,'fixture lock process failed'
            raw=pg(container,"SELECT l.pid FROM pg_locks l JOIN pg_stat_activity a ON a.pid=l.pid WHERE l.relation='map_tile_test.snapshot_areas'::regclass AND l.mode='AccessExclusiveLock' AND l.granted AND a.application_name='rustmap_snapshot_browser_lock'")
            if raw:pid=int(raw);break
            time.sleep(.15)
        assert pid,'fixture lock not established';(coordination/'lock-ready').touch()
        marker('cancel-requested',30)
        assert pg(container,f'SELECT pg_terminate_backend({pid})')=='t';pid=None
        lock.wait(timeout=10);lock=None
        assert browser.wait(timeout=150)==0,'actual native snapshot browser failed'
    finally:
        if pid is not None:pg(container,f'SELECT pg_terminate_backend({pid})')
        if lock is not None and lock.poll() is None:lock.terminate();lock.wait(timeout=10)
        if browser.poll() is None:browser.terminate();browser.wait(timeout=10)

def native(binary,container,root,browser_output=None):
    live=root/'live';live.mkdir();snap=root/'snapshots';snap.mkdir()
    point={'point':[1,0,0,1],'radius':8,'generalize':False}
    line={'stroke':[0.9,0.4,0.1,1],'width':4,'dash':[9,5],'generalize':False,
        'label':{'field':'name','size':14,'color':[0.1,0,0.9,1],'halo':[1,1,1,1],'halo_width':1,'placement':'line','repeat_distance':0,'min_zoom':0,'max_zoom':22},
        'feature_zoom':{'field':'tags.category','default_range':[22,22],'categories':{'major':[0,22]}}}
    area={'fill':[0.1,0.8,0.25,1],'stroke':[0.1,0.2,0.1,1],'width':2,'generalize':False}
    tables=[('areas','snapshot_areas',area,{'op':'eq','column':'active','value':True}),('lines','snapshot_lines',line,{'op':'and','children':[{'op':'eq','column':'active','value':True},{'op':'eq','column':'category','value':'major'}]}),('places','places',point,{'op':'eq','column':'id','value':'A'}),('three-d','wkb_z',point,None)]
    cfg={'renderer':'cpu','layers':[{'id':i,'title':i,'kind':'postgis','style':style} for i,_,style,_ in tables],
      'catalog':{'sources':[{'id':'fixture','title':'Fixture','dsn_env':'MAP_TILE_TEST_POSTGIS_DSN','tables':[{'id':i,'schema':'map_tile_test','table':table,'geometry_column':'geom'} for i,table,_,_ in tables]}],
       'trees':[{'source_id':'fixture','table_id':i,'nodes':[{'kind':'layer','layer_id':i,**({'filter':f} if f else {})}]} for i,_,_,f in tables]}}
    (live/'config.json').write_text(json.dumps(cfg));env={'MAP_TILE_TEST_POSTGIS_DSN':os.environ['MAP_TILE_TEST_POSTGIS_DSN'],'MAP_VECTOR_SNAPSHOTS_DIR':str(snap)}
    if browser_output is not None:env['MAP_WEB_DIST']=str(pathlib.Path(__file__).resolve().parents[1]/'web/dist')
    s=Native(binary,live,root/'live.log',live/'projects',env)
    p='/api/projects/live';expected={}
    ids=['areas','lines','places']
    try:
        project=s.json(p,{'title':'Snapshot test','clone_configured':True},'POST')
        req={'revision':project['revision'],'layer_ids':ids,'max_bytes':1024**3}
        plan=s.json(p+'/vector-snapshot/plan',req,'POST')
        assert plan['scope']=='all_available_filtered_source_rows' and plan['whole_earth_claim'] is False and not plan['unsupported_layers']
        invalid=s.json(p+'/vector-snapshot/plan',{**req,'layer_ids':['three-d']},'POST');assert invalid['unsupported_layers']==[{'id':'three-d','reason':'unsupported_dimension'}] and invalid['source_rows_estimate'] is None
        assert s.call(p+'/vector-snapshot',{**req,'revision':'0'*32},'POST')[0]>=400
        for z in [0,14,18,22]:
            x,y=tile(z,37.6,55.7);url=f'/tiles/places/{z}/{x}/{y}.png?renderer=cpu'
            expected[url]=s.get(p+url)[0];assert rgba(expected[url]).getbbox()
        for z in [14,18,22]:
            x,y=tile(z,37.6,55.7)
            for dx in [-1,0,1]:
                for ident in ['areas','lines']:
                    url=f'/tiles/{ident}/{z}/{x+dx}/{y}.png?renderer=cpu';expected[url]=s.get(p+url)[0]
                url=xyz(ids,z,x+dx,y);expected[url]=s.get(p+url)[0]
        assert any(rgba(v).getbbox() for u,v in expected.items() if '/tiles/lines/22/' in u)
        assert any(rgba(v).getbbox() for u,v in expected.items() if '/tiles/areas/22/' in u)
        label_pixels=sum(1 for u,v in expected.items() if '/tiles/lines/' in u for r,g,b,a in rgba(v).getdata() if b>110 and r<100 and g<100 and a>100)
        assert label_pixels>0,'crossing fixture never painted its blue line label'
        hole_mixed=sum(1 for u,v in expected.items() if '/tiles/areas/22/' in u and min(rgba(v).getchannel('A').getextrema())==0 and max(rgba(v).getchannel('A').getextrema())>0)
        assert hole_mixed>0,'z22 fixture never crossed a visible hole boundary'
        print('FIXTURE_LINE_LABEL_PIXELS',label_pixels,'Z22_HOLE_BOUNDARY_TILES',hole_mixed)
        if browser_output is not None:browser_capture(s,container,root,browser_output,project['revision'])
        else:s.json(p+'/vector-snapshot',req,'POST')
        job=wait(s,p)
        assert job['state']=='complete',(job,(root/'live.log').read_text()[-4000:])
        assert job['features']==3 and job['finished_layers']==3
        folder=snap/job['id'];f=json.loads((folder/'config.json').read_text())
        assert 'catalog' not in f and all(x['kind']=='vector' and 'dsn_env' not in x and 'table' not in x for x in f['layers'])
        with sqlite3.connect(folder/'map.rmsvector') as db:
            rows=db.execute('SELECT l.name,f.properties,f.geometry,f.ewkb FROM features f JOIN layers l ON f.layer=l.id ORDER BY l.name').fetchall()
            assert len(rows)==3
            expected_rows={'areas':('snapshot_areas','P'),'lines':('snapshot_lines','L'),'places':('places','A')}
            for name,props,geometry,ewkb in rows:
                table,id=expected_rows[name]
                expected_wkb=pg(container,f"SELECT encode(ST_AsEWKB(geom),'hex') FROM map_tile_test.{table} WHERE id='{id}'")
                props=json.loads(props);geom=json.loads(geometry)
                assert ewkb.hex()==expected_wkb and props['id']==id
                if name=='lines':
                    assert props['height']==12.5 and props['active'] is True and props['tags']['category']=='major'
                    assert len(geom['coordinates'])==4 and geom['coordinates'][0][0]<37.59 and geom['coordinates'][-1][0]>37.61
                elif name=='areas':assert len(geom['coordinates'])==2 and props['height']==5.75
            manifest=json.loads(db.execute("SELECT value FROM metadata WHERE key='manifest'").fetchone()[0]);assert manifest['complete'] and manifest['feature_count']==3 and manifest['archive_id']==job['id']
        assert s.json(p)['revision']==project['revision'],'original project changed'
        s.json(p+'/vector-snapshot',{**req,'layer_ids':['three-d']},'POST')
        rejected=wait(s,p);assert rejected['state']=='failed',rejected
        assert [x for x in snap.iterdir() if x.is_dir()]==[folder],'failed capture published partial archive'
    finally:s.close()
    s=Native(binary,live,root/'restart.log',live/'projects',env)
    try:assert s.json(p+'/vector-snapshot')['id']==job['id']
    finally:s.close()
    before_calls=db_calls(container)
    # Actual offline process traced: no per-tile exec/child helper. No DB aliases.
    trace=root/'offline-exec.trace';wrapper=root/'offline-trace.sh'
    wrapper.write_text('#!/bin/sh\nexec strace -f --kill-on-exit -e trace=execve -o '+shlex.quote(str(trace))+' '+shlex.quote(str(binary))+'\n');wrapper.chmod(0o755)
    s=Native(wrapper,folder,root/'offline.log',root/'offline-projects',{'MAP_TILE_TEST_POSTGIS_DSN':'host=127.0.0.1 port=1 dbname=unavailable connect_timeout=1'})
    durations=[]
    try:
        for url,want in expected.items():
            got,ms=s.get(url);durations.append(ms)
            assert rgba(want).tobytes()==rgba(got).tobytes(),('offline pixel mismatch',url)
        x,y=tile(22,12.4,41.9)
        assert not rgba(s.get(f'/tiles/places/22/{x}/{y}.png?renderer=cpu')[0]).getbbox(),'excluded source feature leaked'
        pp='/api/projects/offline';project=s.json(pp,{'title':'Offline','clone_configured':True},'POST');draft=project['active']
        node=next(n for n in draft['nodes'] if n['id']=='places');node['style']['point']=[0,0,1,1]
        code,updated=put(s,pp,draft,project['revision']);assert code==200,updated
        x,y=tile(22,37.6,55.7)
        after=s.get(pp+f'/tiles/places/22/{x}/{y}.png?renderer=cpu')[0]
        assert any(b>200 and r<20 and a for r,g,b,a in rgba(after).getdata())
        draft=updated['active'];node=next(n for n in draft['nodes'] if n['id']=='places');node['filter']={'op':'ne','column':'id','value':'A'}
        assert put(s,pp,draft,updated['revision'])[0]>=400,'frozen source filter edit accepted'
        health=s.json('/healthz');assert health['postgis_query_cache']['queries_started']==0
        stats=health['full_vector_archive'];assert stats['completed_reads']>=len(expected) and stats['pool_reuses']>0 and stats['opened']<=16,stats
        print('NATIVE_SQLITE_POOL',stats,'fixture HTTP median ms',round(statistics.median(durations),2),'range',round(min(durations),2),round(max(durations),2))
    finally:s.close()
    assert db_calls(container)==before_calls,'PostGIS SQL executed during offline runtime'
    execs=[line for line in trace.read_text().splitlines() if 'execve(' in line]
    assert len(execs)==1 and str(binary) in execs[0],execs
    # A replaced archive with a different manifest identity cannot be opened
    # by the persisted offline config; it must never fall back to SQL.
    corrupt=root/'mismatched-archive';corrupt.mkdir();shutil.copyfile(folder/'config.json',corrupt/'config.json');shutil.copyfile(folder/'map.rmsvector',corrupt/'map.rmsvector')
    with sqlite3.connect(corrupt/'map.rmsvector') as db:
        m=json.loads(db.execute("SELECT value FROM metadata WHERE key='manifest'").fetchone()[0]);m['archive_id']='snapshot-replaced';db.execute("UPDATE metadata SET value=? WHERE key='manifest'",(json.dumps(m),))
    try:
        broken=Native(binary,corrupt,root/'corrupt.log',root/'corrupt-projects');broken.close();raise AssertionError('mismatched sealed archive accepted')
    except RuntimeError:pass
    print('FULL_VECTOR_SNAPSHOT_NATIVE_PASS: original EWKB exact, full crossing line and polygon hole, typed attrs, frozen filter/repaint, adjacent z14/18/22 exact PNG pixels, no PostgreSQL SQL or child process')
if __name__=='__main__':
    with tempfile.TemporaryDirectory() as work:native(pathlib.Path(sys.argv[1]).resolve(),sys.argv[2],pathlib.Path(work),pathlib.Path(sys.argv[3]).resolve() if len(sys.argv)>3 else None)
