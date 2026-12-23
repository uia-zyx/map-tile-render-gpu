"""Actual HTTP perimeter regression against local renderer; no state changes.
Usage: python3 tests/request_guard_http_smoke.py http://localhost:8080
The hostile Host is only a header on a connection to the stated local server;
no DNS rebinding or external host requests are made.
"""
import http.client
import sys
from urllib.parse import urlsplit

base=urlsplit(sys.argv[1])
assert base.scheme=='http' and base.hostname in ('localhost','127.0.0.1','::1')
port=base.port or 80
valid=base.netloc
origin=f'http://{valid}'

def check(method,path,host=valid,extra=None,status=200):
    conn=http.client.HTTPConnection(base.hostname,port,timeout=10)
    headers={'Host':host,**(extra or {})}
    body=b'{}' if method not in ('GET','HEAD') else None
    if body is not None: headers['Content-Type']='application/json'
    try:
        conn.request(method,path,body=body,headers=headers)
        response=conn.getresponse();data=response.read()
        assert response.status==status,(method,path,response.status,data[:200])
        if status>=400 and path!="/not-a-real-route": assert response.getheader("Cache-Control")=="no-store"
    finally: conn.close()

check('GET','/healthz')
check('GET','/layers',extra={'Origin':'https://external.invalid','Sec-Fetch-Site':'cross-site'})
for path in ('/healthz','/layers','/docs','/wms','/api/projects','/ai/settings'):
    check('GET',path,host=f'evil.invalid:{port}',extra={'Origin':f'http://evil.invalid:{port}','Sec-Fetch-Site':'same-origin'},status=403)
for path in ('/api/projects/guard-test','/ai/chat','/ai/settings','/ai/reference/pdf','/terrain/derive','/exports/xyz/download','/patterns'):
    check('POST',path,extra={'Origin':'https://external.invalid','Sec-Fetch-Site':'cross-site'},status=403)
    check('POST',path,extra={'Origin':'null'},status=403)
    check('POST',path,extra={'Origin':origin,'Sec-Fetch-Site':'same-site'},status=403)
check('GET','/healthz',host='user@localhost',status=400)
# A missing resource is still normally handled by Axum, not blocked as an
# origin violation when same-origin or a native CLI sends an allowed Host.
check('POST','/not-a-real-route',extra={'Origin':origin,'Sec-Fetch-Site':'same-origin'},status=404)
check('POST','/not-a-real-route',status=404)
print('Actual HTTP guard: hostile/rebound Host, cross-site mutations, malformed Host rejected; local CLI and WMS/GET clients preserved')
