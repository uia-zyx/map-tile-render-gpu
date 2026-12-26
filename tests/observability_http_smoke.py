#!/usr/bin/env python3
"""Real CPU renderer + indexed disposable PostGIS + GDAL log/overhead oracle.
Never prints fixtures' credential strings or raw unvalidated log contents.
"""
import json
import math
import os
import pathlib
import re
import socket
import statistics
import subprocess
import sys
import tempfile
import time
from urllib import request, error, parse

binary=pathlib.Path(sys.argv[1]).resolve()
dsn=os.environ["MAP_TILE_TEST_POSTGIS_DSN"]
secret=re.search(r"\bpassword=(\S+)",dsn)
assert secret
secret=secret.group(1)
canary="REDACTION_CANARY_QUERY_BODY_PATH"
def port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1",0))
        return sock.getsockname()[1]
def tile(lon,lat,z):
    n=2**z
    return int((lon+180)/360*n),int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)*n/2)
z=14;x,y=tile(37.6,55.7,z)
point={"point":[1,0,0,1],"radius":6,"generalize":False}
def pg(id,table):
    return {"id":id,"title":id,"kind":"postgis","dsn_env":"MAP_TILE_TEST_POSTGIS_DSN","table":"map_tile_test."+table,"geometry_column":"geom","style":point}

with tempfile.TemporaryDirectory() as work:
    root=pathlib.Path(work)
    # Small real GDAL dataset. Name includes a canary, requesting a valid
    # configured raster cannot disclose the path through logs.
    (root/"elev.asc").write_text("ncols 3\nnrows 3\nxllcorner 37\nyllcorner 55\ncellsize 0.5\nNODATA_value -9999\n1 2 3\n2 5 7\n4 9 10\n")
    raster=root/(canary+".tif")
    subprocess.run(["gdal_translate","-a_srs","EPSG:4326","-of","GTiff",str(root/"elev.asc"),str(raster)],check=True,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    config={"renderer":"cpu","layers":[pg("places","places"),pg("missing","nonexistent_"+canary.lower()),{"id":"dem","title":"DEM","kind":"hillshade","path":str(raster)}]}
    cfg=root/"cfg.json";cfg.write_text(json.dumps(config))
    def run(level,fmt,count):
        p=port();base=f"http://127.0.0.1:{p}"
        env={**os.environ,"MAP_CONFIG":str(cfg),"MAP_RENDERER":"cpu","MAP_BIND":f"127.0.0.1:{p}","MAP_LOG_LEVEL":level,"MAP_LOG_FORMAT":fmt,"MAP_POSTGIS_QUERY_CACHE_TTL_SECS":"30","MAP_POSTGIS_POOL":"1"}
        env.pop("RUST_LOG",None)
        log=root/f"{level}-{fmt}.log"
        with log.open("wb") as stream:
            proc=subprocess.Popen([str(binary)],cwd=root,env=env,stdout=stream,stderr=subprocess.STDOUT)
            def call(path,body=None):
                req=request.Request(base+path,data=None if body is None else json.dumps(body).encode(),headers={"Content-Type":"application/json","X-Map-Request-Id":canary,"Authorization":"Bearer "+canary})
                start=time.perf_counter()
                try:
                    with request.urlopen(req,timeout=60) as r:status,headers,data=r.status,r.headers,r.read()
                except error.HTTPError as e:status,headers,data=e.code,e.headers,e.read()
                rid=int(headers["X-Map-Request-Id"])
                return status,rid,data,(time.perf_counter()-start)*1000
            try:
                for _ in range(120):
                    try:
                        if call("/healthz")[0]==200:break
                    except OSError:time.sleep(.15)
                    if proc.poll() is not None:raise AssertionError("renderer exited")
                else:raise AssertionError("renderer did not become ready")
                path=f"/composite/{z}/{x}/{y}.png?layers=places,dem&renderer=cpu"
                cold=call(path);assert cold[0]==200 and cold[2].startswith(b"\x89PNG")
                warm=call(path);assert warm[0]==200 and warm[2]==cold[2]
                fresh=call(f"/composite/{z}/{x}/{y}.png",{"layers":[{"id":"places"}],"renderer":"cpu","recover_sources":True,"fresh":True})
                assert fresh[0]==200 and fresh[2].startswith(b"\x89PNG")
                draft=call(f"/composite/{z}/{x}/{y}.png",{"layers":[{"id":"places","style":point}],"renderer":"cpu","recover_sources":True})
                assert draft[0]==200
                partial=call(f"/composite/{z}/{x}/{y}.png",{"layers":[{"id":"places"},{"id":"missing"}],"renderer":"cpu","recover_sources":True})
                assert partial[0]==200
                # Distinct ordinary layer route exercises blocking geometry,
                # labels/raster/PNG stages and cache hit.
                individual=call(f"/tiles/places/{z}/{x}/{y}.png?renderer=cpu")
                assert individual[0]==200
                failed=call(f"/tiles/missing/{z}/{x}/{y}.png?renderer=cpu")
                assert failed[0]==500
                invalid=call(f"/composite/{z}/{x}/{y}.png",{"layers":[{"id":canary}],"renderer":"cpu"})
                assert invalid[0]>=400
                # Valid WMS with worker tasks. The nested source/cache stages
                # must have the same ID as this outer HTTP request.
                half=20037508.342789244;span=2*half/(2**z)
                bbox=[-half+x*span,half-(y+1)*span,-half+(x+1)*span,half-y*span]
                q=parse.urlencode(dict(SERVICE="WMS",VERSION="1.1.1",REQUEST="GetMap",SRS="EPSG:3857",BBOX=",".join(map(str,bbox)),WIDTH=256,HEIGHT=256,LAYERS="places",STYLES="",FORMAT="image/png",renderer="cpu"))
                wms=call("/wms?"+q);assert wms[0]==200 and wms[2].startswith(b"\x89PNG")
                assert call("/"+canary+"?secret="+canary)[0]==404
                samples=[call(path)[3] for _ in range(count)]
                health=json.loads(call("/healthz")[2])["observability"]
                assert health["requests_completed"]>=count+6 and health["server_errors"]>=1 and health["client_errors"]>=1
                ids={"cold":cold[1],"warm":warm[1],"fresh":fresh[1],"individual":individual[1],"failed":failed[1],"wms":wms[1],"draft":draft[1],"partial":partial[1]}
                assert len(set(ids.values()))==len(ids)
            finally:proc.terminate();proc.wait(timeout=10)
        raw=log.read_text()
        assert all(v not in raw for v in (secret,canary,canary.lower(),"password=","SELECT ","dbname=")), "log contains private fixture values"
        if fmt=="json" and level=="debug":
            rows=[json.loads(line) for line in raw.splitlines() if line.strip()]
            fields=[r["fields"] for r in rows if r.get("target")=="map_observability"]
            def records(rid):return [r for r in fields if r.get("request_id")==rid]
            def stages(rid):return {r.get("stage") for r in records(rid)}
            assert {"postgis_connect","postgis_metadata","postgis_query","postgis_decode","postgis_source","vector_source","scene_decode","hillshade_source","composite_png","composite_queue"}<=stages(ids["cold"]),stages(ids["cold"])
            assert {"postgis_pool_wait","postgis_pool_reset"}<=stages(ids["cold"]),stages(ids["cold"])
            assert any(r.get("stage")=="postgis_connect" and r.get("outcome")=="reused" for r in records(ids["fresh"]))
            assert any(r.get("stage")=="postgis_pool_reset" and r.get("outcome")=="ok" for r in records(ids["fresh"]))
            assert {"geometry","rasterize","labels_symbols","png_encode"}<=stages(ids["individual"]),stages(ids["individual"])
            assert any(r.get("cache")=="hit" and r.get("status")==200 for r in records(ids["warm"]))
            assert any(r.get("error_class")=="missing_relation" and r.get("layer")=="missing" for r in records(ids["failed"]))
            assert any(r.get("operation")=="wms" and r.get("status")==200 for r in records(ids["wms"]))
            assert "wms_tiles" in stages(ids["wms"]) and "tile_cache" in stages(ids["wms"]),stages(ids["wms"])
            assert any(r.get("message")=="composite_stages" and r.get("backend")=="cpu" for r in records(ids["cold"]))
            def complete(rid):return next(r for r in records(rid) if r.get("message")=="request_complete")
            c=complete(ids["cold"]);assert (c["tile_z"],c["tile_x"],c["tile_y"],c["backend"])==(z,x,y,"cpu"),c
            assert c["postgis_queries"]>=1 and c["postgis_rows"]>0 and c["postgis_bytes"]>0 and c["geometry_ms"]>=0 and c["queue_wait_ms"]>=0,c
            assert any(r.get("message")=="render_unit" and "bbox_min_x_m" in r for r in records(ids["cold"]))
            assert any(r.get("message")=="postgis_result" and r.get("query_mode")=="direct_tile" and r["selected_features"]>0 and r["bytes_measured"] for r in records(ids["cold"]))
            assert any(r.get("message")=="source_query_bounds" and r.get("layer")=="places" for r in records(ids["cold"]))
            assert complete(ids["warm"])["png_cache"]=="hit"
            d=complete(ids["draft"]);assert d["png_cache"]=="bypass" and d["png_bypass_reason"]=="draft_override" and d["draft_overrides"]==1,d
            p=complete(ids["partial"]);assert p["outcome"]=="partial" and p["layers_omitted"]==1 and p["error_class"]=="missing_relation",p
            assert complete(ids["failed"])["error_class"]=="missing_relation"
            assert any(r.get("message")=="geometry_work" and r.get("vertices",0)>0 for r in records(ids["individual"]))

            assert all(isinstance(r["duration_ms"],(float,int)) and r["duration_ms"]>=0 for r in fields if "duration_ms" in r)
            # Sanitized representative records are usable evidence, rather
            # than dumping all logs. No query/credentials/coordinates.
            evidence=[r for r in records(ids["cold"]) if "stage" in r or r.get("message") in ("composite_stages","request_complete")]
            print("OBSERVABILITY_RECORDS",json.dumps(evidence),flush=True)
        if level=="off":assert "request_complete" not in raw
        if fmt=="text" and level=="info":assert "request_complete" in raw and "composite_stages" not in raw
        p95=sorted(samples)[min(len(samples)-1,int(len(samples)*.95))]
        return {"p50_ms":round(statistics.median(samples),3),"p95_ms":round(p95,3),"samples":count}
    result={f"{level}/{fmt}":run(level,fmt,50) for level,fmt in [("off","text"),("info","text"),("debug","json")]}
    print("OBSERVABILITY_WARM_HTTP_TIMINGS",json.dumps(result),flush=True)
    print("OBSERVABILITY PASS: actual PostGIS, CPU geometry, GDAL hillshade, cache, WMS task correlation, typed failure, redaction and health counters",flush=True)
