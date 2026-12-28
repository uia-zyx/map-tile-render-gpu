"""Optional native official Caddy binary TLS smoke. No renderer or OS trust modification."""
import os, ssl, pathlib, tempfile, subprocess, threading, time, socket, http.client, http.server, json, hashlib, sys
ROOT=pathlib.Path(__file__).resolve().parents[1]
CADDY=pathlib.Path(sys.argv[1]).resolve()
def freeport():
    with socket.socket() as s:s.bind(('127.0.0.1',0));return s.getsockname()[1]
class Backend(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        data=json.dumps(dict(host=self.headers.get('Host'),proto=self.headers.get('X-Forwarded-Proto'),xfhost=self.headers.get('X-Forwarded-Host'),forwarded=self.headers.get('Forwarded'),xreal=self.headers.get('X-Real-IP'),path=self.path)).encode()
        self.send_response(200);self.send_header('Content-Length',str(len(data)));self.end_headers();self.wfile.write(data)
    def log_message(self,*a):pass
backend=http.server.ThreadingHTTPServer(('127.0.0.1',0),Backend)
threading.Thread(target=backend.serve_forever,daemon=True).start()
def run(host="localhost"):
    with tempfile.TemporaryDirectory(prefix='rustmap-caddy-test-') as td:
        d=pathlib.Path(td).resolve();port=freeport();cfg=d/'Caddyfile'
        text=(ROOT/'docker/Caddyfile.local').read_text().replace('https://{$MAP_HTTPS_HOST:localhost} {',f'https://{host}:{port} {{\n\tbind 127.0.0.1').replace('{$MAP_HTTPS_UPSTREAM:renderer}:8080',f'127.0.0.1:{backend.server_port}').replace('https://:443 {',f'https://:{port} {{\n\tbind 127.0.0.1')
        cfg.write_text(text)
        env=dict(os.environ,MAP_HTTPS_HOST=host,XDG_DATA_HOME=str(d/'data'),XDG_CONFIG_HOME=str(d/'config'))
        log=d/'log'
        with log.open('wb') as fp:
            proc=subprocess.Popen([str(CADDY),'run','--config',str(cfg),'--adapter','caddyfile'],env=env,stdout=fp,stderr=fp)
            try:
                ca=d/'data/caddy/pki/authorities/local/root.crt'
                for _ in range(100):
                    if ca.is_file():
                        try:
                            ctx=ssl.create_default_context(cafile=str(ca))
                            conn=http.client.HTTPSConnection(host,port,context=ctx,timeout=1)
                            conn.request('GET','/healthz',headers={'X-Forwarded-Proto':'http','X-Forwarded-Host':'evil.invalid','Forwarded':'host=evil.invalid','X-Real-IP':'8.8.8.8'})
                            r=conn.getresponse();data=json.loads(r.read());conn.close();break
                        except (OSError,http.client.HTTPException):pass
                    if proc.poll() is not None:raise AssertionError(log.read_text())
                    time.sleep(.1)
                else: raise AssertionError(log.read_text())
                assert data==dict(host=f'{host}:{port}',proto='https',xfhost=f'{host}:{port}',forwarded=None,xreal=None,path='/healthz'),data
                for wrong_host,context in [(host,ssl.create_default_context()),('127.0.0.1' if host=='localhost' else 'localhost',ctx)]:
                    try:
                        c=http.client.HTTPSConnection(wrong_host,port,context=context,timeout=2);c.request('GET','/healthz');r=c.getresponse();raise AssertionError('unexpected TLS acceptance')
                    except ssl.SSLError:pass
                wrong=http.client.HTTPSConnection(host,port,context=ctx,timeout=2)
                wrong.request("GET","/healthz",headers={"Host":"evil.invalid"})
                response=wrong.getresponse();assert response.status in (400,403,404,421),response.status
                response.read();wrong.close()
                fp.flush()
                return hashlib.sha256(ca.read_bytes()).hexdigest()
            finally:proc.terminate();proc.wait(timeout=10)
a=run();b=run();c=run('127.0.0.1');assert len({a,b,c})==3
print("Official Caddy native TLS: three unique private PKIs (DNS and IP SAN), verified hostname/chain, untrusted/wrong-host rejection, sanitized proxy headers, no host trust changed, loopback test mock only.")
