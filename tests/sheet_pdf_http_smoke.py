"""Real server hybrid PDF route; run with BASE_URL, optional scoped prefix."""
import json,os,urllib.request,urllib.error,re,tempfile,subprocess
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
print("PASS server PDF plan, downloaded exact physical PDF; invalid requests rejected")
