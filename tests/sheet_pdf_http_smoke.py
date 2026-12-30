"""Real server hybrid PDF route; run with BASE_URL, optional scoped prefix."""
import json,os,urllib.request,urllib.error,re,tempfile,subprocess,time,secrets,concurrent.futures
from pathlib import Path
base=os.environ.get("BASE_URL","http://127.0.0.1:8080")
prefix=os.environ.get("SHEET_PROJECT_PREFIX","")
def call(path,body=None):
    r=urllib.request.Request(base+prefix+path,data=None if body is None else json.dumps(body).encode(),headers={"Content-Type":"application/json"})
    return urllib.request.urlopen(r,timeout=1900)
def obj(path,body=None):
    with call(path,body) as r:return json.load(r)
caps=obj("/exports/sheets/capabilities")
assert caps["available"] and caps["format"]=="png" and "pdf" in caps["formats"]
layers=[l["id"] for l in obj("/layers") if l["visible"]]
request=dict(template="soviet",center=json.loads(os.getenv("SHEET_CENTER","[37.6405,54.1994]")),pixels=2000,scale=25000,dpi=300,series="custom",renderer="cpu",layers=layers,title="Печатный лист PDF",format="pdf",legend_page=True)
p=obj("/exports/sheets/plan",request);assert p["output_format"]=="pdf" and p["legend_page"] is True
with tempfile.TemporaryDirectory() as tmp:
    path=Path(tmp)/"sheet.pdf"
    with call("/exports/sheets",request) as r:
        assert r.headers["Content-Type"]=="application/pdf" and r.headers["Content-Disposition"].endswith('.pdf"')
        path.write_bytes(r.read())
    assert path.read_bytes().startswith(b"%PDF-")
    text=subprocess.check_output(["pdftotext","-layout",str(path),"-"],text=True)
    assert "Печатный лист PDF" in text and p["crs"] in text
    info=subprocess.check_output(["pdfinfo",str(path)],text=True)
    assert re.search(r"Pages:\s+2\b",info)
    d=re.search(r"Page size:\s+([0-9.]+) x ([0-9.]+) pts",info)
    assert d and all(abs(float(x)-p["pixels"]*72/p["dpi"])<.1 for x in d.groups())
for invalid in [dict(request,format="zip"),dict(request,format="png",legend_page=True),dict(request,pixels=10001)]:
    try:obj("/exports/sheets/plan",invalid)
    except urllib.error.HTTPError as e:assert e.code==400
    else:raise AssertionError("invalid PDF plan accepted")
if caps.get("job_progress"):
    # The long export request and its progress/cancel requests must really
    # run concurrently. A token for another job cannot cancel this job.
    cancel_id=secrets.token_hex(16)
    cancel_req=dict(request,pixels=4000,job_id=cancel_id)
    def submit_cancelled():
        try:
            with call("/exports/sheets",cancel_req) as r:
                return r.status
        except urllib.error.HTTPError as e:return e.code
    with concurrent.futures.ThreadPoolExecutor(max_workers=1) as pool:
        future=pool.submit(submit_cancelled)
        progress=None
        deadline=time.monotonic()+15
        while time.monotonic()<deadline and not future.done():
            try:progress=obj("/exports/sheets/progress?id="+cancel_id)
            except urllib.error.HTTPError as e:assert e.code==404
            if progress is not None:break
            time.sleep(.05)
        assert progress is not None, "sheet job never exposed progress"
        assert progress["stage"] in ("preparing","native","layout") and 0<=progress["completed"]<=progress["total"]
        try:obj("/exports/sheets/cancel",{"id":secrets.token_hex(16)})
        except urllib.error.HTTPError as e:assert e.code==404
        else:raise AssertionError("incorrect token could cancel the export")
        cancelled=obj("/exports/sheets/cancel",{"id":cancel_id})
        assert cancelled["cancelled"]
        assert future.result(timeout=15)==408
    try:obj("/exports/sheets/progress?id="+cancel_id)
    except urllib.error.HTTPError as e:assert e.code==404
    else:raise AssertionError("cancelled sheet continued occupying active-job state")
    print("PASS real concurrent sheet progress, token fencing and cancellation",flush=True)
print("PASS server PDF plan, downloaded exact physical PDF; invalid requests rejected")
