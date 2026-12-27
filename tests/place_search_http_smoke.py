"""Native Studio search + explicit loopback Nominatim-compatible mock. No external API."""
import contextlib,http.server,json,os,socket,subprocess,sys,tempfile,threading,time,urllib.parse
from pathlib import Path
from style_expressions_http_smoke import ok,request
from symbol_passes_http_smoke import fixture
ROOT=Path(__file__).resolve().parents[1]
BIN=Path(sys.argv[1]).resolve();OUT=Path(sys.argv[2]).resolve()
calls=[]
class Mock(http.server.BaseHTTPRequestHandler):
    def log_message(self,*args):pass
    def do_GET(self):
        path=urllib.parse.urlparse(self.path);q=urllib.parse.parse_qs(path.query)
        calls.append(q)
        assert path.path=="/search" and q["format"]==["jsonv2"] and q["limit"]==["8"]
        assert "RustMap-Studio" in self.headers["User-Agent"]
        label="Тула, Россия" if q["accept-language"]==["ru"] else "Tula, Russia"
        data=json.dumps([dict(display_name=label,lat="54.193",lon="37.617",boundingbox=["54.15","54.23","37.56","37.67"])],ensure_ascii=False).encode()
        self.send_response(200);self.send_header("Content-Type","application/json");self.send_header("Content-Length",str(len(data)));self.end_headers();self.wfile.write(data)
@contextlib.contextmanager
def renderer(root,endpoint,public=False):
    with socket.socket() as sock:sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
    url=f"http://127.0.0.1:{port}";env={k:v for k,v in os.environ.items() if not k.startswith("MAP_")}
    env.update(MAP_CONFIG=str(root/"config.json"),MAP_RENDERER="cpu",MAP_BIND=f"127.0.0.1:{port}",MAP_PROJECTS_DIR=str(root/"projects"),MAP_WEB_DIST=str(ROOT/"web/dist"),MAP_NOMINATIM_ENDPOINT=endpoint,MAP_NOMINATIM_PUBLIC="1" if public else "0",MAP_AI_ENABLE="0")
    # Even explicitly requested dependency tracing must not log geocoder URLs.
    if endpoint:env["RUST_LOG"]="trace"
    else:env.pop("RUST_LOG",None)
    log=root/"server.log"
    with log.open("wb") as stream:
        proc=subprocess.Popen([str(BIN)],cwd=root,env=env,stdout=stream,stderr=subprocess.STDOUT)
        try:
            for _ in range(150):
                assert proc.poll() is None,"server exited"
                try:
                    if request(url,"/healthz")[0]==200:break
                except OSError:pass
                time.sleep(.1)
            else:raise AssertionError("renderer readiness")
            yield url
        except BaseException:
            stream.flush();print(log.read_text(errors="replace")[-6000:],file=sys.stderr);raise
        finally:
            proc.terminate()
            try:proc.wait(timeout=10)
            except subprocess.TimeoutExpired:proc.kill();proc.wait()
def main(root):
    fixture(root)
    with http.server.ThreadingHTTPServer(("127.0.0.1",0),Mock) as mock:
        worker=threading.Thread(target=mock.serve_forever,daemon=True);worker.start()
        try:
            with renderer(root,f"http://127.0.0.1:{mock.server_port}/search") as base:
                assert json.loads(ok(base,"/search/places/status"))["enabled"]
                ok(base,"/api/projects/searchfixture","POST",dict(title="Place search fixture",clone_configured=True))
                OUT.mkdir(parents=True,exist_ok=True)
                subprocess.run(["node",str(ROOT/"tests/place_search_browser_smoke.mjs"),base,str(OUT)],check=True,timeout=140)
                # Exercise the public-specific UI notice/layout using a mocked
                # status only. All actual search POSTs still go to this native
                # loopback provider, and repeated queries hit its cache.
                subprocess.run(["node",str(ROOT/"tests/place_search_browser_smoke.mjs"),base,str(OUT),"public-ui"],check=True,timeout=140)
                assert [c["q"] for c in calls]==[["Тула"],["Tula"]],calls
                assert [c["accept-language"] for c in calls]==[["ru"],["en"]],calls
                status,body=request(base,"/search/places","POST",dict(query="Тула",language="ru"))
                assert status==200 and len(calls)==2
                assert request(base,"/search/places","POST",dict(query="x",language="ru"))[0]==400
            log=(root/"server.log").read_text(errors="replace")
            assert "place_search" in log and all(term not in log for term in ("Тула","Tula",urllib.parse.quote("Тула"))),"search terms must not be logged even with dependency trace"
            with renderer(root,"") as base:
                assert not json.loads(ok(base,"/search/places/status"))["enabled"]
                assert request(base,"/search/places","POST",dict(query="Тула",language="ru"))[0]==503
                subprocess.run(["node",str(ROOT/"tests/place_search_browser_smoke.mjs"),base,str(OUT),"disabled"],check=True,timeout=140)
                assert len(calls)==2, "disabled search must not call the provider"
            # Native second-renderer exclusion. Holding the lease guarantees
            # the explicit public-mode startup fails before DNS/HTTP. No live
            # public service is contacted by this test.
            if sys.platform.startswith("linux"):
                import fcntl
                lock=root/"projects"/".nominatim-public.lock"
                with lock.open("a+b") as owner:
                    fcntl.flock(owner,fcntl.LOCK_EX|fcntl.LOCK_NB)
                    with renderer(root,"",public=True) as base:
                        state=json.loads(ok(base,"/search/places/status"))
                        assert state=={"enabled":False,"mode":"disabled","reason":"public_lock"},state
                        assert request(base,"/search/places","POST",dict(query="Тула",language="ru"))[0]==503
                    fcntl.flock(owner,fcntl.LOCK_UN)
                assert len(calls)==2

        finally:mock.shutdown();worker.join(timeout=3)
    print("PLACE SEARCH HTTP PASS: intentional submission only, pinned loopback mock, language, cache and no query log.")
if __name__=="__main__":
    with tempfile.TemporaryDirectory(prefix="place-search-") as directory:main(Path(directory))
