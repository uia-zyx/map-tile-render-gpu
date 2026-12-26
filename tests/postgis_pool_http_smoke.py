"""Actual two disposable databases through independent loopback transports.
Verify fresh queries reuse sockets (not cached data), outage isolates a source,
and reconnect/restart preserve exact PNG. No fixture/production data writes.
"""
import json,os,pathlib,re,select,socket,socketserver,subprocess,sys,tempfile,threading,time,urllib.error,urllib.request
binary=pathlib.Path(sys.argv[1]).resolve();repo=pathlib.Path(__file__).resolve().parents[1]
dsn_a=os.environ['MAP_TILE_TEST_POSTGIS_DSN'];dsn_b=os.environ['MAP_TILE_TEST_DIAGNOSTICS_SECOND_DSN']
assert dsn_a!=dsn_b and all('host=127.0.0.1' in x for x in (dsn_a,dsn_b))
def upstream(dsn):return int(re.search(r'\bport=(\d+)\b',dsn).group(1))
class Proxy(socketserver.ThreadingTCPServer):
    daemon_threads=True;allow_reuse_address=True
    def __init__(self,dsn):
        super().__init__(('127.0.0.1',0),Handler)
        self.lock=threading.Lock();self.count=0;self.down=False;self.connections=set();self.upstream=upstream(dsn)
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
        def boot(log):
            proc=subprocess.Popen([str(binary)],cwd=repo,env=env,stdout=log,stderr=subprocess.STDOUT)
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
finally:
    for proxy in (a,b):proxy.outage(True);proxy.shutdown();proxy.server_close()
