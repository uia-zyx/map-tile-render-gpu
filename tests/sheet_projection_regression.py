"""Offline PROJ-backed regression for global sheet style and valid zones."""
import sys
from pathlib import Path
sys.path.insert(0,str(Path(__file__).resolve().parents[1]/"src"))
import sheet_layout as s

def reject(fn):
    try:fn()
    except (ValueError,RuntimeError):return
    raise AssertionError("Invalid zone accepted")

def req(lon,lat,**extra):
    return dict(template="soviet",center=[lon,lat],pixels=1000,dpi=96,scale=25000,**extra)

r=s.registry()["projections"]
utm={p["crs"]:p for p in r if p["family"]=="utm_wgs84"}
assert len(utm)==120
for z in range(1,61):
    west=6*z-186
    for base,lat in ((32600,20),(32700,-20)):
        record=utm[f"EPSG:{base+z}"]
        assert record["central_meridian"]==west+3 and record["zone"]==z
        assert record["area"]["west"]<=west+1e-8 and record["area"]["east"]>=west+6-1e-8
        assert s.choose_family("utm_wgs84",west+3,lat)==base+z
        assert s.choose_family("utm_wgs84",west+3,lat,z)==base+z
    reject(lambda:s.choose_family("utm_wgs84",west+3,20,0))
for lon,code in ((-180,32601),(180,32660),(-174,32602),(174,32660)):
    assert s.choose_family("utm_wgs84",lon,20)==code
for lon,lat,crs in ((-179.9,20,"EPSG:32601"),(179.9,20,"EPSG:32660"),(-179.9,-20,"EPSG:32701"),(179.9,-20,"EPSG:32760")):
    p=s.plan(req(lon,lat,family="utm_wgs84"))
    assert p["crs"]==crs and p["series"]=="custom_metric" and p["sheet_index"] is None
for lon in (-180,180,-174,174):
    reject(lambda:s.plan(req(lon,20,family="utm_wgs84")))
for lon,lat,crs in ((7.4234712,43.7383034,"EPSG:32632"),(7.4234712,-43.7383034,"EPSG:32732")):
    p=s.plan(req(lon,lat));assert p["crs"]==crs and p["series"]=="custom_metric"
    assert p["sheet_index"] is None and p["geographic_bounds"] is None and "adapted" in p["warning"]
    assert s.plan(req(lon,lat,crs=crs))["crs"]==crs
reject(lambda:s.plan(req(7.4234712,43.7383034,crs="EPSG:32732")))
reject(lambda:s.plan(req(7.4234712,43.7383034,crs="EPSG:32631")))
reject(lambda:s.plan(req(7.4234712,43.7383034,family="sk42")))
assert s.plan(dict(req(37.6408828308,54.1982493992),pixels=2000,dpi=300))["series"]=="sk42_indexed"
assert s.plan(dict(req(37.6408828308,54.1982493992,family="gsk2011"),pixels=2000,dpi=300))["series"]=="gsk2011_indexed"
print("GLOBAL SHEET PROJECTION PASS: 120 installed EPSG UTM zones, both hemispheres, nominal boundaries and antimeridian, Monaco auto+manual UTM32N, strict explicit invalid CRS, Russian indexed series preserved")
