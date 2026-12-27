"""Actual two disposable databases through independent loopback transports.
Verify fresh queries reuse sockets (not cached data), outage isolates a source,
and reconnect/restart preserve exact PNG. No fixture/production data writes.
"""
import concurrent.futures,json,os,pathlib,re,select,shutil,socket,socketserver,statistics,subprocess,sys,tempfile,threading,time,urllib.error,urllib.parse,urllib.request
binary=pathlib.Path(sys.argv[1]).resolve();repo=pathlib.Path(__file__).resolve().parents[1]
dsn_a=os.environ['MAP_TILE_TEST_POSTGIS_DSN'];dsn_b=os.environ['MAP_TILE_TEST_DIAGNOSTICS_SECOND_DSN']
assert dsn_a!=dsn_b and all('host=127.0.0.1' in x for x in (dsn_a,dsn_b))
def upstream(dsn):return int(re.search(r'\bport=(\d+)\b',dsn).group(1))
class Proxy(socketserver.ThreadingTCPServer):
    daemon_threads=True;allow_reuse_address=True
    def __init__(self,dsn):
        super().__init__(('127.0.0.1',0),Handler)
        self.lock=threading.Lock();self.count=0;self.down=False;self.connections=set();self.upstream=upstream(dsn);self.delay=0.0
    def route(self,dsn):return re.sub(r'\bport=\d+\b',f'port={self.server_address[1]}',dsn)
    def outage(self,down):
        with self.lock:
            self.down=down
            if down:
                for conn in list(self.connections):
                    try:conn.shutdown(socket.SHUT_RDWR)
                    except OSError:pass
class Handler(socketserver.BaseRequestHandler):
    def handle(self):
        srv=self.server
        with srv.lock:
            srv.count+=1
            if srv.down:return
            srv.connections.add(self.request)
        try:
            with socket.create_connection(('127.0.0.1',srv.upstream),timeout=10) as dst:
                self.request.settimeout(10);dst.settimeout(10)
                while True:
                    ready,_,_=select.select([self.request,dst],[],[],25)
                    if not ready:return
                    for src in ready:
                        data=src.recv(65536)
                        if not data:return
                        if src is dst and srv.delay:time.sleep(srv.delay)
                        (dst if src is self.request else self.request).sendall(data)
        except OSError:return
        finally:
            with srv.lock:srv.connections.discard(self.request)

def call(base,path,method='GET',body=None):
    req=urllib.request.Request(base+path,method=method,data=json.dumps(body).encode() if body is not None else None,headers={'Content-Type':'application/json'})
    try:
        with urllib.request.urlopen(req,timeout=65) as r:return r.status,r.headers,r.read()
    except urllib.error.HTTPError as e:return e.code,e.headers,e.read()

a,b=Proxy(dsn_a),Proxy(dsn_b)
for proxy in (a,b):threading.Thread(target=proxy.serve_forever,daemon=True).start()
try:
    with tempfile.TemporaryDirectory() as work:
        root=pathlib.Path(work)
        def layer(id,env,point,r):
            return {'id':id,'title':id,'kind':'postgis','dsn_env':env,'table':'map_tile_test.places',
                    'geometry_column':'geom','style':{'point':point,'radius':r}}
        cfg={'renderer':'cpu','layers':[layer('a','PG_POOL_DSN_A',[0,0,1,1],8),layer('b','PG_POOL_DSN_B',[1,0,0,1],3)]}
        (root/'config.json').write_text(json.dumps(cfg))
        with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
        base=f'http://127.0.0.1:{port}';p='/composite/0/0/0.png'
        env={k:v for k,v in os.environ.items() if not k.startswith('MAP_')}
        env.update(MAP_CONFIG=str(root/'config.json'),MAP_RENDERER='cpu',MAP_BIND=f'127.0.0.1:{port}',
                   MAP_PROJECTS_DIR=str(root/'projects'),MAP_PATTERNS_DIR=str(root/'patterns'),
                   MAP_POSTGIS_QUERY_CACHE_TTL_SECS='0',MAP_POSTGIS_POOL='1',
                   PG_POOL_DSN_A=a.route(dsn_a),PG_POOL_DSN_B=b.route(dsn_b))
        def boot(log,cores=None):
            command=[str(binary)]
            if cores is not None:command=['taskset','-c',','.join(map(str,cores)),*command]
            proc=subprocess.Popen(command,cwd=repo,env=env,stdout=log,stderr=subprocess.STDOUT)
            for _ in range(150):
                try:
                    if call(base,'/healthz')[0]==200:return proc
                except OSError:pass
                if proc.poll() is not None:break
                time.sleep(.1)
            proc.terminate();proc.wait();raise AssertionError('renderer readiness')
        def fresh(ids):return call(base,p,'POST',dict(layers=[{'id':i} for i in ids],renderer='cpu',recover_sources=True,fresh=True))
        def good(ids):
            status,h,raw=fresh(ids);assert status==200 and h.get('X-Map-Partial')!='true'
            return raw
        with (root/'server.log').open('wb') as log:
            proc=boot(log)
            try:
                before=(a.count,b.count);original=good(['a','b'])
                assert (a.count,b.count)==(before[0]+1,before[1]+1),(a.count,b.count)
                before=json.loads(call(base,'/healthz')[2])['postgis_query_cache']['queries_started']
                for _ in range(3):assert good(['a','b'])==original
                after=json.loads(call(base,'/healthz')[2])['postgis_query_cache']['queries_started']
                assert after-before==6,(before,after)
                assert a.count==1 and b.count==1,(a.count,b.count)
                healthy=good(['a']);assert healthy!=original
                b.outage(True);time.sleep(.15)
                status,h,raw=fresh(['a','b'])
                assert status==200 and h.get('X-Map-Partial')=='true' and raw==healthy
                receipt=json.loads(call(base,'/diagnostics/'+h['X-Map-Diagnostic'])[2])
                assert [(v['layer_id'],v['code']) for v in receipt['issues']]==[('b','connection_unavailable')]
                assert a.count==1 and 2<=b.count<=4,(a.count,b.count)
                assert call(base,p+'?layers=a,b&renderer=cpu')[0]>=400
                b.outage(False);failed=b.count
                assert good(['a','b'])==original and a.count==1 and b.count==failed+1
                assert good(['a','b'])==original and b.count==failed+1
                proc.terminate();proc.wait(10);counts=(a.count,b.count)
                proc=boot(log)
                assert good(['a','b'])==original
                assert (a.count,b.count)==(counts[0]+1,counts[1]+1),(a.count,b.count)
                print('POSTGIS POOL PASS: two databases; 8 fresh reads via 2 sockets, failed source isolated, exact PNG restored, process restart opens new sockets')
            finally:
                if proc.poll() is None:proc.terminate();proc.wait(10)
        # Native socket-retention comparison. A small identical loopback
        # transport delay makes the four real PostgreSQL reads overlap, not
        # a fabricated query result. Both variants render the same bytes and
        # issue the same fresh spatial queries. Only retained sockets change.
        cfg['layers']=[layer(f'a{i}','PG_POOL_DSN_A',[i/4,0,1,1],3+i) for i in range(4)]+[layer('b0','PG_POOL_DSN_B',[1,0,0,1],3)]
        (root/'config.json').write_text(json.dumps(cfg))
        env.update(MAP_POSTGIS_AUTO_BATCH='0',MAP_RENDER_MAX_ACTIVE='2',MAP_RENDER_SOURCE_FANOUT='2',MAP_RENDER_QUEUE_WAIT_MS='30000')
        a.delay=.006;b.delay=.006
        def pool_bench(policy):
            env['MAP_POSTGIS_POOL_IDLE_PER_DSN']=policy
            with (root/f'pool-{policy}.log').open('wb') as log:
                proc=boot(log)
                try:
                    start=a.count;images=[];times=[]
                    for _ in range(4):
                        barrier=threading.Barrier(2)
                        def draw(ids):
                            barrier.wait();return good(ids)
                        t=time.perf_counter()
                        with concurrent.futures.ThreadPoolExecutor(max_workers=2) as workers:
                            pair=list(workers.map(draw,[['a0','a1'],['a2','a3']]))
                        images.append(pair);times.append(1000*(time.perf_counter()-t))
                    health=json.loads(call(base,'/healthz')[2]);pool=health['postgis_pool']
                    assert health['postgis_query_cache']['queries_started']==16
                    assert pool['max_active']==8 and pool['max_idle']==8 and pool['idle']<=pool['idle_per_dsn_ceiling']
                    assert pool['connected']==a.count-start
                    return images,pool,statistics.median(times)
                finally:proc.terminate();proc.wait(10)
        before,p2,t2=pool_bench('2');after,pa,ta=pool_bench('auto')
        assert before==after and all(v==before[0] for v in before)
        assert p2['connected']>pa['connected'] and pa['connected']==4,(p2,pa)
        print('NATIVE ADAPTIVE POOL: equal PNGs, 16 fresh SQL each, actual connected fixed2/auto',p2['connected'],pa['connected'],'median paired ms',round(t2,2),round(ta,2),flush=True)
        a.delay=0;b.delay=0
        # Actual CPU affinity, not simulated hardware. Use the runner's
        # observed small subset and full available cores where supported.
        affinity=sorted(os.sched_getaffinity(0)) if hasattr(os,'sched_getaffinity') else []
        profiles=[('observed',None)]
        if len(affinity)>2 and shutil.which('taskset'):
            profiles=[('two',affinity[:2]),('observed',affinity)]
        def wms(width=256):
            O=20037508.342789244
            # One ordinary and one actual >2048 bulk WMS at native z4.
            if width>2048:
                span=2*O/16;box=[-O+4*span,O-8*span,-O+13*span,O-7*span]
            else:box=[-O,-O,O,O]
            q=dict(SERVICE='WMS',VERSION='1.3.0',REQUEST='GetMap',FORMAT='image/png',CRS='EPSG:3857',
                   BBOX=','.join(map(str,box)),WIDTH=width,HEIGHT=256,LAYERS='a0,b0',STYLES='',TRANSPARENT='TRUE',renderer='cpu')
            return '/wms?'+urllib.parse.urlencode(q)
        requests=[('bulk',wms(2304))]+[(f'composite-{i}',None) for i in range(8)]+[(f'xyz-{i}','/tiles/a0/0/0/0.png?renderer=cpu') for i in range(4)]+[(f'wms-{i}',wms()) for i in range(3)]
        def mixed(policy,cores):
            env.update(MAP_RENDER_MAX_ACTIVE=policy,MAP_POSTGIS_POOL_IDLE_PER_DSN='2',MAP_WMS_TILE_WORKERS='2')
            with (root/f'mixed-{policy}-{len(cores or [])}.log').open('wb') as log:
                proc=boot(log,cores)
                try:
                    init=json.loads(call(base,'/healthz')[2])['render_admission']
                    def draw(item):
                        name,path=item;t=time.perf_counter()
                        if path is None:status,h,data=fresh(['a0','b0'])
                        else:status,h,data=call(base,path)
                        assert status==200 and h.get('X-Map-Partial')!='true',(name,status,data[:160])
                        return name,data,1000*(time.perf_counter()-t)
                    start=time.perf_counter()
                    with concurrent.futures.ThreadPoolExecutor(max_workers=8) as workers:
                        result=list(workers.map(draw,requests))
                    elapsed=1000*(time.perf_counter()-start)
                    final=json.loads(call(base,'/healthz')[2]);admit=final['render_admission'];pool=final['postgis_pool']
                    assert admit['rejected']==0 and admit['timed_out']==0 and admit['max_active']<=4
                    assert pool['max_active']==8 and pool['max_idle']==8 and pool['idle_per_dsn_ceiling']==2
                    assert admit['active_limit_now']<=admit['max_active']
                    assert init['adaptive']==(policy=='auto')
                    return [(name,data) for name,data,_ in result],dict(
                        total_ms=round(elapsed,2),median_ms=round(statistics.median(t for _,_,t in result),2),
                        p90_ms=round(sorted(t for _,_,t in result)[int(.9*(len(result)-1))],2),
                        ceiling=admit['max_active'],raised=admit['adaptive_raised'],lowered=admit['adaptive_lowered'],
                        cpu=init['effective_cpu_count'],memory_mib=init['effective_memory_mib'],pool_wait_ewma_us=pool['wait_ewma_us'])
                finally:proc.terminate();proc.wait(10)
        for label,cores in profiles:
            baseline,stats2=mixed('2',cores);adaptive,stats_auto=mixed('auto',cores)
            assert baseline==adaptive
            print('NATIVE MIXED SCHEDULER',label,'actual affinity',len(cores or affinity),'exact bulk-WMS/XYZ/composite PNGs','fixed2',json.dumps(stats2),'auto',json.dumps(stats_auto),flush=True)
finally:
    for proxy in (a,b):proxy.outage(True);proxy.shutdown();proxy.server_close()
