import json
import threading
import unittest
from http.server import BaseHTTPRequestHandler,ThreadingHTTPServer
from urllib.parse import urlsplit, parse_qs

from rustmap_studio import StudioClient, Tile, ApiError, TransportError

REV="1-"+"a"*64
NEXT="2-"+"b"*64
PNG=b"\x89PNG\r\n\x1a\nfixture"
ACTIVE={"title":"Test","nodes":[{"kind":"group","id":"g","children":[{"kind":"layer","id":"a","style":{"radius":3},"source_id":"src"}]}],"sources":[{"kind":"configured","id":"src","layer_id":"a"}]}
class Handler(BaseHTTPRequestHandler):
    events=[]
    def log_message(self,*args): pass
    def reply(self,status,data,mime="application/json",headers=None):
        self.send_response(status)
        self.send_header("Content-Type",mime)
        self.send_header("Content-Length",str(len(data)))
        self.send_header("X-Map-Request-Id","123")
        for k,v in (headers or {}).items(): self.send_header(k,v)
        self.end_headers(); self.wfile.write(data)
    def dispatch(self):
        path=urlsplit(self.path)
        data=self.rfile.read(int(self.headers.get("Content-Length","0")))
        body=json.loads(data) if self.headers.get("Content-Type")=="application/json" else data
        self.events.append((self.command,path.path,parse_qs(path.query),body,self.headers.get("If-Match"),self.headers.get("Authorization")))
        if path.path=="/redirect":
            return self.reply(302,b"",headers={"Location":"/healthz"})
        if path.path=="/healthz": return self.reply(200,b'{"ok":true}')
        if path.path=="/api/projects": return self.reply(200,b'{"projects":[]}')
        if path.path=="/api/projects/p":
            if self.command=="PUT":
                if self.headers.get("If-Match")!='"'+REV+'"':
                    return self.reply(409,b'{"code":"revision_conflict"}')
                return self.reply(200,json.dumps({"id":"p","revision":NEXT,"active":body}).encode())
            return self.reply(200,json.dumps({"id":"p","revision":REV,"active":ACTIVE}).encode())
        if path.path.endswith("/assets/import"): return self.reply(200,b'{"path":"assets/a.geojson"}')
        if path.path.endswith("/query-preview"): return self.reply(200,b'{"sql":"SELECT example"}')
        if "/diagnostics/" in path.path: return self.reply(200,b'{"omitted_sources":["a"]}')
        if "/composite/" in path.path:
            if body.get("renderer")=="gpu": return self.reply(422,b'{"code":"overlay_budget","stage":"candidate_collect","layer_id":"a","retryable":false}')
            return self.reply(200,PNG,"image/png",{"X-Map-Cache":"MISS","X-Map-Partial":"true","X-Map-Diagnostic":"receipt"})
        if "/tiles/" in path.path:
            return self.reply(200,PNG,"image/png",{"X-Map-Cache":"HIT"})
        return self.reply(200,b'[]')
    do_GET=do_POST=do_PUT=dispatch

class SDKTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.server=ThreadingHTTPServer(("127.0.0.1",0),Handler)
        cls.thread=threading.Thread(target=cls.server.serve_forever,daemon=True);cls.thread.start()
        cls.base=f"http://127.0.0.1:{cls.server.server_port}"
    @classmethod
    def tearDownClass(cls):
        cls.server.shutdown();cls.thread.join();cls.server.server_close()
    def setUp(self):
        Handler.events.clear()
        self.c=StudioClient(self.base,authorization="Bearer local-test")
    def test_project_style_preserves_tree_and_revision(self):
        p=self.c.set_layer_style("p","a",{"radius":7})
        self.assertEqual(p.revision,NEXT)
        self.assertEqual(p.active["nodes"][0]["children"][0]["style"],{"radius":7})
        self.assertEqual(p.active["sources"],ACTIVE["sources"])
        self.assertEqual(Handler.events[-1][4],'"'+REV+'"')
        with self.assertRaises(ApiError) as cm:
            self.c.save_project("p",ACTIVE,expected_revision=NEXT)
        self.assertEqual(cm.exception.status,409)
    def test_render_contract(self):
        tile=Tile(1,1,1)
        result=self.c.tile("a",tile,project="p",renderer="cpu")
        self.assertEqual((result.cache,result.partial,result.data),("HIT",False,PNG))
        preview=self.c.composite(tile,["a"],project="p",recover_sources=True)
        self.assertTrue(preview.partial)
        self.assertEqual(preview.diagnostic_id,"receipt")
        self.c.composite(tile,[{"id":"a","blend_mode":"luminosity"}],project="p")
        self.assertEqual(Handler.events[-1][3]["layers"],[{"id":"a","blend_mode":"luminosity"}])
        old_events=len(Handler.events)
        with self.assertRaises(ValueError): self.c.composite(tile,[{"id":"a","blend_mode":"unsupported"}])
        self.assertEqual(len(Handler.events),old_events)
        self.assertEqual(self.c.diagnostics("receipt",project="p")["omitted_sources"],["a"])
        with self.assertRaises(ApiError) as cm: self.c.composite(tile,["a"],renderer="gpu")
        self.assertEqual((cm.exception.code,cm.exception.stage,cm.exception.request_id),("overlay_budget","candidate_collect","123"))
        self.assertFalse(cm.exception.retryable)
    def test_source_asset_and_filter(self):
        self.c.query_preview("p","a",filter={"op":"eq"},columns=["name"])
        self.assertEqual(Handler.events[-1][3]["columns"],["name"])
        self.c.upload_asset("p","a.geojson",b"fixture")
        self.assertEqual(Handler.events[-1][2],{"name":["a.geojson"]})
        self.assertEqual(Handler.events[-1][3],b"fixture")
    def test_transport_limits_and_validation(self):
        self.assertTrue(self.c.health()["ok"])
        self.assertEqual(Handler.events[-1][-1],"Bearer local-test")
        with self.assertRaises(ApiError): self.c._json("GET","/redirect")
        self.assertEqual(Handler.events[-1][1],"/redirect")  # no redirect
        with self.assertRaises(TransportError): StudioClient(self.base,max_response_bytes=2).health()
        with self.assertRaises(ValueError): Tile(1,2,0)
        with self.assertRaises(ValueError): self.c.tile("../escape",Tile(0,0,0))
        with self.assertRaises(ValueError): self.c.project("a/b")
        with self.assertRaises(ValueError): self.c.composite(Tile(0,0,0),["a","a"])
        with self.assertRaises(ValueError): StudioClient("http://user:pass@localhost")
        with self.assertRaises(ValueError): StudioClient(self.base,authorization="X\r\nInvalid")
if __name__=="__main__": unittest.main()
