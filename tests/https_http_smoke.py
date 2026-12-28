"""Actual TLS edge oracle against disposable Docker renderer and trusted local root."""
import http.client,json,ssl,sys,urllib.request,urllib.error,math
from pathlib import Path
from urllib.parse import urlsplit,urlencode
url,ca=sys.argv[1:]; u=urlsplit(url)
assert u.scheme=="https" and u.hostname=="localhost"
context=ssl.create_default_context(cafile=ca)
assert context.check_hostname and context.verify_mode==ssl.CERT_REQUIRED
origin=f"https://{u.netloc}"
def req(method,path,headers=None,body=None,expected=200,ctx=context):
    c=http.client.HTTPSConnection(u.hostname,u.port,context=ctx,timeout=60)
    try:
        c.request(method,path,body=body,headers=headers or {})
        r=c.getresponse();data=r.read()
        if expected is not None:assert r.status==expected,(path,r.status,data[:200])
        return r.status,data
    finally:c.close()
try:req("GET","/healthz",ctx=ssl.create_default_context());raise AssertionError("untrusted CA unexpectedly accepted")
except ssl.SSLCertVerificationError:pass
_,raw=req("GET","/healthz");h=json.loads(raw);assert h["status"]=="ok" and h["backend"]=="cpu"
assert b'id="root"' in req("GET","/")[1]
assert json.loads(req("GET","/tilejson/buildings")[1])["tiles"][0].startswith(origin+"/")
z=14;n=2**z;x=int((37.6+180)/360*n);y=int((1-math.asinh(math.tan(math.radians(55.75)))/math.pi)/2*n)
assert req("GET",f"/tiles/buildings/{z}/{x}/{y}.png")[1].startswith(b"\x89PNG\r\n\x1a\n")
assert b"GetMap" in req("GET","/wms?SERVICE=WMS&VERSION=1.1.1&REQUEST=GetCapabilities")[1]
req("POST","/not-a-real-route",{"Origin":origin,"Sec-Fetch-Site":"same-origin"},b"{}",404)
for h in ({"Origin":"https://external.invalid","Sec-Fetch-Site":"cross-site"},
          {"Origin":origin.replace("https:","http:"),"Sec-Fetch-Site":"same-origin"},
          {"Origin":origin,"Sec-Fetch-Site":"same-site"}):
    req("POST","/not-a-real-route",h,b"{}",403)
assert req("GET","/healthz",{"Host":"evil.invalid"},expected=None)[0] in (400,403,404,421)
print("Actual HTTPS: verified unique root chain, untrusted rejection, CPU PNG/UI/WMS/TileJSON, same-origin and hostile write/Host guard")
