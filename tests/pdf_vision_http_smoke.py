"""Full HTTP smoke with a generated benign PDF and local mock Chat Completions.
Usage: python3 tests/pdf_vision_http_smoke.py path/to/map-tile-render-gpu
Requires build --features ai-provider and local poppler-utils. No real API key,
external requests, private documents, model training, or mutable project data.
"""
import base64
import contextlib
import copy
import http.server
import json
import os
import pathlib
import socket
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request

BINARY = pathlib.Path(sys.argv[1]).resolve()
OPENER = urllib.request.build_opener(urllib.request.ProxyHandler({}))
SEEN = []
SECRET = "fictional-http-only-fixture-key"


def generated_pdf():
    stream = b"0.18 0.4 0.12 rg 25 25 130 40 re f\nBT /F1 14 Tf 50 100 Td (Benign forest reference) Tj ET\n"
    objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 240 180] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>",
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
        b"<< /Length %d >>\nstream\n" % len(stream) + stream + b"endstream",
    ]
    pdf = b"%PDF-1.4\n"
    offsets = []
    for i, obj in enumerate(objects, 1):
        offsets.append(len(pdf))
        pdf += b"%d 0 obj\n" % i + obj + b"\nendobj\n"
    xref = len(pdf)
    pdf += b"xref\n0 6\n0000000000 65535 f \n" + b"".join(b"%010d 00000 n \n" % o for o in offsets)
    pdf += b"trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % xref
    return pdf


class Provider(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_POST(self):
        assert self.path == "/v1/chat/completions"
        assert self.headers["Authorization"] == "Bearer " + SECRET
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        SEEN.append(body)
        content = body["messages"][1]["content"]
        data = json.loads(content if isinstance(content, str) else content[0]["text"])
        if data["message"] == "simulate unsupported vision":
            self.send_response(400)
            self.end_headers()
            self.wfile.write(b"mock unsupported image input")
            return
        payload = {
            "reply": "Review the olive forest.",
            "proposals": [{"layer":"L1","style":{"fill":[0.18,0.4,0.12,1],"stroke":[0,0,0,1],"point":[0,0,0,1],"width":2,"radius":3,"generalize":True},"visible":True,"opacity":0.8}],
            "groups": [],
        }
        raw = json.dumps({"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":json.dumps(payload)}}]}).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(raw)))
        self.end_headers()
        self.wfile.write(raw)


def call(base, path, body=None, raw=None, headers=None):
    headers = dict(headers or {})
    if body is not None:
        raw = json.dumps(body).encode()
        headers["Content-Type"] = "application/json"
    req = urllib.request.Request(base + path, data=raw, headers=headers)
    try:
        with OPENER.open(req, timeout=30) as f:
            return f.status, f.read()
    except urllib.error.HTTPError as e:
        return e.code, e.read()


def expect(base, path, status, **kwargs):
    code, raw = call(base, path, **kwargs)
    assert code == status, (path, code, raw[:200])
    return json.loads(raw) if status == 200 else raw


@contextlib.contextmanager
def renderer(root, provider_port, vision):
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    base = f"http://127.0.0.1:{port}"
    env = {k:v for k,v in os.environ.items() if not k.startswith("MAP_AI_") and k not in {"MAP_PATTERNS_DIR", "MAP_WEB_DIST", "MAP_DEM_CONFIG"}}
    env.update(MAP_BIND=f"127.0.0.1:{port}", MAP_CONFIG=str(root/"config.json"), MAP_RENDERER="cpu", MAP_PROJECTS_DIR=str(root/"projects"), MAP_AI_ENABLE="1", MAP_AI_ALLOW_HTTP="1", MAP_AI_BASE_URL=f"http://127.0.0.1:{provider_port}/v1", MAP_AI_MODEL="fixture-vision", MAP_AI_API_KEY=SECRET, MAP_AI_REQUESTS_PER_MINUTE="20", MAP_AI_PDF_VISION=vision)
    proc = subprocess.Popen([str(BINARY)], cwd=root, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        for _ in range(150):
            try:
                if call(base, "/healthz")[0] == 200:
                    break
            except OSError:
                pass
            time.sleep(.1)
        else:
            raise AssertionError("renderer readiness timeout")
        yield base
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()


with tempfile.TemporaryDirectory() as d:
    root = pathlib.Path(d)
    (root/"data.geojson").write_text(json.dumps({"type":"FeatureCollection","features":[{"type":"Feature","properties":{},"geometry":{"type":"Point","coordinates":[0,0]}}]}))
    (root/"config.json").write_text(json.dumps({"renderer":"cpu","layers":[{"id":"fixture_private_layer_id","title":"Private display title","kind":"geojson","path":"data.geojson"}]}))
    mock = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Provider)
    threading.Thread(target=mock.serve_forever, daemon=True).start()
    pdf = generated_pdf()
    chat = {"message":"colors","layers":[{"layer_id":"fixture_private_layer_id","current_style":None,"visible":True,"opacity":1}],"history":[],"reference":None}
    try:
        with renderer(root, mock.server_port, "0") as base:
            status = expect(base, "/ai/settings", 200)
            assert status["enabled"] and not status["pdf_vision"] and SECRET not in json.dumps(status)
            preview = expect(base, "/ai/reference/pdf", 200, raw=pdf, headers={"Content-Type":"application/pdf"})
            assert preview["local_only"] and not preview["sent_to_model"] and not preview["vision_supported"] and len(preview["images"]) == 1
            assert not SEEN
            visual = {"consent":True,"expected_router":"server_configured","expected_model":"fixture-vision","pages":[{"page":1,"data_url":preview["images"][0]["data_url"]}]}
            expect(base,"/ai/chat",403,body={**chat,"visual_reference":visual})
            expect(base,"/ai/chat",413,body={**chat,"message":"x"*(100*1024)})
            assert not SEEN
        with renderer(root, mock.server_port, "1") as base:
            assert expect(base,"/ai/settings",200)["pdf_vision"]
            preview = expect(base,"/ai/reference/pdf",200,raw=pdf,headers={"Content-Type":"application/pdf"})
            assert preview["vision_supported"] and preview["local_only"] and not preview["sent_to_model"] and "Benign forest reference" in preview["text"]
            assert not SEEN
            visual["pages"][0]["data_url"] = preview["images"][0]["data_url"]
            expect(base,"/ai/chat",400,body={**chat,"visual_reference":{**visual,"consent":False}})
            expect(base,"/ai/chat",409,body={**chat,"visual_reference":{**visual,"expected_model":"changed"}})
            expect(base,"/ai/chat",403,body={**chat,"visual_reference":visual},headers={"Origin":"https://outside.invalid"})
            for url in ["https://outside.invalid/x.png", "file:///x.png", "data:image/svg+xml;base64,AAAA", "data:image/png;base64,not!base64"]:
                bad = copy.deepcopy(visual)
                bad["pages"][0]["data_url"] = url
                expect(base,"/ai/chat",400,body={**chat,"visual_reference":bad})
            assert not SEEN
            expect(base,"/ai/chat",200,body={**chat,"reference":{"text":"consented text only","consent":True}})
            text = SEEN[-1]["messages"][1]["content"]
            assert isinstance(text,str) and json.loads(text)["reference_text"] == "consented text only"
            assert "image_url" not in json.dumps(SEEN[-1])
            response=expect(base,"/ai/chat",200,body={**chat,"visual_reference":visual})
            assert response["preview_only"] and response["proposals"][0]["layer_id"] == "fixture_private_layer_id"
            request=SEEN[-1]; parts=request["messages"][1]["content"]
            assert [p["type"] for p in parts] == ["text","image_url"]
            data=json.loads(parts[0]["text"])
            assert data["reference_text"] is None and data["reference_image_pages"]==[1] and data["layers"][0]["alias"]=="L1"
            assert base64.b64decode(parts[1]["image_url"]["url"].split(",",1)[1]).startswith(b"\x89PNG\r\n\x1a\n")
            assert not any(token in json.dumps(request) for token in [SECRET,"Benign forest reference","fixture_private_layer_id","Private display title","%PDF-1.4"])
            assert "tools" not in request and request["store"] is False
            before=len(SEEN)
            expect(base,"/ai/chat",502,body={**chat,"message":"simulate unsupported vision","visual_reference":visual})
            assert len(SEEN)==before+1,"no automatic fallback sending any data again"
            expect(base,"/api/projects/vision-project",200,body={"title":"Vision project"})
            response=expect(base,"/api/projects/vision-project/ai/chat",200,body={**chat,"visual_reference":visual})
            assert response["preview_only"] and response["proposals"][0]["layer_id"]=="fixture_private_layer_id"
            assert isinstance(SEEN[-1]["messages"][1]["content"],list)
    finally:
        mock.shutdown()
        mock.server_close()
print("Actual PDF vision HTTP with local mock: disabled/consent/reference-target/URL checks, local preview, separate text/image, aliases, scoped proposals, no fallback")
