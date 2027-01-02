"""Actual project-scoped DEM import, derived assets, live native render and restart.

Run with a built renderer and installed GDAL/Pillow:
  python tests/project_dem_http_smoke.py target/debug/map-tile-render-gpu
The 41x41 local metre-grid elevation test is synthetic, intentionally not
external geographic data. It has known peaks, a dip and one NoData cell.
"""
import contextlib
import io
import json
import math
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request

from PIL import Image
from terrain_smoke import fixtures

BINARY = Path(sys.argv[1]).resolve()
O = 20037508.342789244


def call(base, path, method="GET", body=None, raw=None):
    data = raw if raw is not None else json.dumps(body).encode() if body is not None else None
    headers = {"Content-Type": "application/octet-stream" if raw is not None else "application/json"}
    req = urllib.request.Request(base + path, data=data, method=method, headers=headers)
    try:
        with urllib.request.urlopen(req, timeout=100) as response:
            return response.status, response.read()
    except urllib.error.HTTPError as error:
        return error.code, error.read()


def ok(base, path, method="GET", body=None, raw=None):
    status, data = call(base, path, method, body, raw)
    assert status == 200, (path, status, data[:500])
    return data


def upload(base, project, name, data, units="metres"):
    return call(
        base, f"/api/projects/{project}/terrain/dem/import?" +
        urllib.parse.urlencode({"name": name, "units": units}), "POST", raw=data,
    )


def derive(base, project, path, tool, **kwargs):
    return call(base, f"/api/projects/{project}/terrain/derive", "POST",
                {"asset_path": path, "tool": tool, **kwargs})


@contextlib.contextmanager
def renderer(root):
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    url = f"http://127.0.0.1:{port}"
    env = {k: v for k, v in os.environ.items() if not k.startswith("MAP_") and "OPENAI" not in k}
    env.update(MAP_BIND=f"127.0.0.1:{port}", MAP_CONFIG=str(root / "config.json"),
               MAP_RENDERER="cpu", MAP_AI_ENABLE="0", MAP_PROJECTS_DIR=str(root / "projects"))
    logfile = root / "renderer.log"
    with logfile.open("wb") as log:
        proc = subprocess.Popen([str(BINARY)], cwd=root, env=env, stdout=log, stderr=log)
        try:
            for _ in range(150):
                if proc.poll() is not None:
                    raise AssertionError("renderer exited")
                try:
                    if call(url, "/healthz")[0] == 200:
                        break
                except OSError:
                    pass
                time.sleep(.1)
            else:
                raise AssertionError("renderer readiness")
            yield url
        except BaseException:
            log.flush()
            print(logfile.read_text(errors="replace")[-8000:], file=sys.stderr)
            raise
        finally:
            proc.terminate()
            try:
                proc.wait(timeout=10)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()


def create_tiff(path, dtype="Float32", bands=1, burn=100, size=(8,8), crs=True, nodata=None):
    cmd = ["gdal_create", "-of", "GTiff", "-ot", dtype, "-outsize", str(size[0]), str(size[1]),
           "-bands", str(bands), "-burn", str(burn)]
    if crs:
        cmd += ["-a_srs", "EPSG:32632", "-a_ullr", "370000", "4840080", "370080", "4840000"]
    if nodata is not None:
        cmd += ["-a_nodata", str(nodata)]
    subprocess.run(cmd + [str(path)], check=True)
    return path


def native_rgba(png):
    img = Image.open(io.BytesIO(png)).convert("RGBA")
    assert img.size == (256, 256)
    assert any(px[3] for px in img.getdata()), "renderer returned a blank tile"
    return img


def tile_for_bounds(bounds, z=17):
    lon = (bounds[0] + bounds[2]) / 2
    lat = (bounds[1] + bounds[3]) / 2
    mx = lon * O / 180
    my = math.asinh(math.tan(math.radians(lat))) / math.pi * O
    span = 2 * O / (2 ** z)
    x = math.floor((mx + O) / span)
    y = math.floor((O - my) / span)
    bbox = [-O + x * span, O - (y + 1) * span, -O + (x + 1) * span, O - y * span]
    return z, x, y, bbox


def render_paths(tile):
    z, x, y, bbox = tile
    prefix = "/api/projects/a"
    layer_ids = "color,shade,contours"
    shared = {"layers": layer_ids, "priorities": "0,0,0", "buffer": 4, "renderer": "cpu"}
    comp = f"{prefix}/composite/{z}/{x}/{y}.png?" + urllib.parse.urlencode(shared)
    wms = prefix + "/wms?" + urllib.parse.urlencode(dict(
        SERVICE="WMS", VERSION="1.1.1", REQUEST="GetMap", SRS="EPSG:3857",
        BBOX=",".join(map(str, bbox)), WIDTH=256, HEIGHT=256, LAYERS=layer_ids,
        STYLES="", FORMAT="image/png", TRANSPARENT="TRUE", DECLUTTER="shared",
        BUFFER=4, PRIORITIES="0,0,0", renderer="cpu"))
    layers = [f"{prefix}/tiles/{layer}/{z}/{x}/{y}.png?renderer=cpu"
              for layer in ("color", "shade", "contours")]
    return comp, wms, layers


def same_pixels(a, b):
    assert a.size == b.size
    assert all(x == y or (not x[3] and not y[3]) for x,y in zip(a.getdata(),b.getdata())), "native PNG mismatch"


def main(root):
    fixture = root / "fixture"
    fixtures(fixture)
    raw = (fixture / "fixture.tif").read_bytes()
    (root / "reference.geojson").write_text(json.dumps({
        "type":"FeatureCollection", "features":[{"type":"Feature", "properties":{},
        "geometry":{"type":"Point","coordinates":[8,44]}}]}))
    (root / "config.json").write_text(json.dumps({"renderer":"cpu", "layers":[
        {"id":"base","title":"Synthetic fixture reference","kind":"geojson","path":"reference.geojson"}]}))
    invalid = {
        "ordinary-gray.tif": create_tiff(root/"gray.tif",dtype="Byte"),
        "rgb.tif": create_tiff(root/"rgb.tif",bands=3),
        "no-crs.tif":create_tiff(root/"no-crs.tif",crs=False),
        "all-nodata.tif":create_tiff(root/"nodata.tif",burn=-9999,nodata=-9999),
        "invalid-elevation.tif":create_tiff(root/"high.tif",burn=20000),
        "too-many-cells.tif":create_tiff(root/"large.tif",size=(1001,1000)),
        "scaled.tif": create_tiff(root/"scaled.tif"),
        "offset.tif": create_tiff(root/"offset.tif"),
        "feet.tif": create_tiff(root/"feet.tif"),
    }
    for key, args in [("scaled.tif", ["-scale","2"]), ("offset.tif",["-offset","10"]), ("feet.tif",["-units","ft"])]:
        subprocess.run(["gdal_edit.py", *args, str(invalid[key])], check=True)

    with renderer(root) as base:
        for project in ("a", "b"):
            ok(base, f"/api/projects/{project}", "POST", {"title":project,"clone_configured":False})
        assert upload(base,"missing","test.tif",raw)[0] == 404
        assert upload(base,"a","../bad.tif",raw)[0] == 422
        assert upload(base,"a","file.tif",raw,"feet")[0] == 422
        assert upload(base,"a","fake.tif",b"<VRTDataset/>")[0] == 422
        assert upload(base,"a","oversized.tif",b"x"*(32*1024*1024+1))[0] == 413
        for name,path in invalid.items():
            status, data = upload(base,"a",name,path.read_bytes())
            assert status == 422, (name,status,data[:500])
        assert json.loads(ok(base,"/api/projects/a/assets"))["assets"] == []

        # The generic image upload intentionally does NOT accept float elevations.
        status, diagnostic=call(base,"/api/projects/a/assets/import?name=elevation.tif","POST",raw=raw)
        assert status == 400 and json.loads(diagnostic)["error"] == "single numeric elevation band: use explicit DEM import and confirm metres", (status,diagnostic)
        # A plain numeric band is not automatically reclassified; the user
        # must declare metres using the dedicated import path.
        ok(base,"/api/projects/diagnostic-probe","POST",{"title":"Diagnostic probe","clone_configured":False})
        for dtype in ("Int16","Float32"):
            test_dem=create_tiff(root/f"valid-{dtype}.tif", dtype=dtype,nodata=-9999)
            status, diagnostic=call(base,f"/api/projects/diagnostic-probe/assets/import?name={dtype}.tif","POST",raw=test_dem.read_bytes())
            assert status==400 and "explicit DEM import" in json.loads(diagnostic)["error"]
            status, uploaded=upload(base,"diagnostic-probe",f"{dtype}.tif",test_dem.read_bytes())
            assert status==200 and json.loads(uploaded)["metadata"]["min_elevation"]==100,(status,uploaded)
        for name, message in [("no-crs.tif","GeoTIFF has no embedded coordinate reference system")]:
            status,diagnostic=call(base,f"/api/projects/diagnostic-probe/assets/import?name={name}","POST",raw=invalid[name].read_bytes())
            assert status==400 and json.loads(diagnostic)["error"]==message,(status,diagnostic)
        status,data=upload(base,"a","elevation.tif",raw)
        assert status == 200, (status,data[:500])
        dem=json.loads(data)
        assert dem["created"] and dem["path"].startswith("images/dem/")
        meta=dem["metadata"]
        assert meta["kind"]=="dem" and meta["units"]=="metres" and meta["target_epsg"]==32632
        assert meta["width"]==41 and meta["height"]==41 and meta["bands"]==1
        assert 67 < meta["min_elevation"] < 69 and 150 < meta["max_elevation"] < 165, meta
        repeat=json.loads(upload(base,"a","elevation.tif",raw)[1])
        assert not repeat["created"] and repeat["path"]==dem["path"]

        # An asset is not an implicit project activation.
        assert json.loads(ok(base,"/api/projects/a"))["active"]["sources"]==[]
        assert derive(base,"b",dem["path"],"color_relief")[0]==404
        assert derive(base,"a","images/dem/../../stolen.tif","color_relief")[0]==422
        assert derive(base,"a",dem["path"],"slope")[0]==422
        assert derive(base,"a",dem["path"],"contours",interval_m=0)[0]==422
        assert derive(base,"a",dem["path"],"color_relief",interval_m=10)[0]==422

        status,data=derive(base,"a",dem["path"],"color_relief")
        assert status==200,(status,data[:500])
        color=json.loads(data);assert color["created"] and color["metadata"]["kind"]=="raster" and color["metadata"]["bands"]==4
        status,data=derive(base,"a",dem["path"],"contours",interval_m=10,offset_m=5,index_every=5)
        assert status==200,(status,data[:500])
        contour=json.loads(data);assert contour["created"] and contour["metadata"]["kind"]=="vector"
        actual=root/"projects/a/assets"/contour["path"]
        features=json.loads(actual.read_text())["features"]
        assert features and {75.0,135.0} <= {feature["properties"]["ELEV"] for feature in features}
        assert all(abs((f["properties"]["ELEV"]-5)%10)<1e-6 and f["properties"]["interval_m"]==10 for f in features)
        assert any(f["properties"]["index"] for f in features)
        assert json.loads(ok(base,"/api/projects/a"))["active"]["sources"]==[]
        assert {a["path"] for a in json.loads(ok(base,"/api/projects/a/assets"))["assets"]}=={dem["path"],color["path"],contour["path"]}
        assert json.loads(ok(base,"/api/projects/b/assets"))["assets"]==[]

        shade={"mode":"regular","algorithm":"horn","blend":"overlay","azimuth":315,
               "altitude":45,"z_factor":2,"scale":1,"compute_edges":True}
        draft={"title":"Derived DEM map","sources":[
            {"kind":"asset","id":"dem-data","path":dem["path"]},
            {"kind":"asset","id":"relief-data","path":color["path"]},
            {"kind":"asset","id":"contour-data","path":contour["path"]}],
            "nodes":[
                {"kind":"layer","id":"color","title":"Color relief","source_id":"relief-data","style":{}},
                {"kind":"layer","id":"shade","title":"Hillshade","source_id":"dem-data","style":{},"opacity":.7,"hillshade":shade},
                {"kind":"layer","id":"contours","title":"Contours","source_id":"contour-data",
                 "style":{"stroke":[1,0,1,1],"width":2,"generalize":False}}]}
        assert call(base,"/api/projects/b","PUT",draft)[0]==400
        ok(base,"/api/projects/a","PUT",draft)
        layers={item["id"]:item for item in json.loads(ok(base,"/api/projects/a/layers"))}
        assert layers["color"]["kind"]=="raster" and layers["shade"]["kind"]=="hillshade"
        assert layers["shade"]["hillshade"]["azimuth"]==315 and layers["shade"]["hillshade"]["blend"]=="overlay"
        assert layers["contours"]["kind"]=="geojson" and layers["contours"]["feature_count"]>0

        comp,wms,individual=render_paths(tile_for_bounds(meta["bounds_wgs84"]))
        color_img,shade_img,line_img=[native_rgba(ok(base,p)) for p in individual]
        assert any(px[3] and len(set(px[:3]))>1 for px in color_img.getdata()), "no actual color relief"
        assert any(px[3] and px[:3]==(0,0,0) for px in shade_img.getdata()), "no actual hillshade shadow"
        assert any(px[3] and px[0]>180 and px[2]>180 and px[1]<50 for px in line_img.getdata()), "no contour stroke"
        before=ok(base,comp)
        same_pixels(native_rgba(before),native_rgba(ok(base,wms)))
        # Editing the raw source's actual live hillshade changes PNG pixels.
        draft["nodes"][1]["hillshade"]["azimuth"]=135
        ok(base,"/api/projects/a","PUT",draft)
        after=ok(base,comp)
        assert native_rgba(before).tobytes()!=native_rgba(after).tobytes()
        same_pixels(native_rgba(after),native_rgba(ok(base,wms)))

        # Cross-project symlink attempts are rejected even under the same root.
        other=root/"projects/b/assets/images"
        other.mkdir(parents=True,exist_ok=True)
        (other/"dem").symlink_to(root/"projects/a/assets/images/dem",target_is_directory=True)
        assert derive(base,"b",dem["path"],"color_relief")[0]==404
        assert upload(base,"b","forged.tif",raw)[0]==409
        (other/"dem").unlink()

        # Raw DEM and derived files share ordinary project upload quota.
        ok(base,"/api/projects/quota","POST",{"title":"Quota","clone_configured":False})
        for i in range(63):
            ok(base,f"/api/projects/quota/assets/import?name=point-{i}.geojson","POST",
               raw=b'{"type":"Point","coordinates":[0,0]}')
        status,data=upload(base,"quota","elevation.tif",raw)
        assert status==200,(status,data[:500])
        quota_dem=json.loads(data)
        assert len(json.loads(ok(base,"/api/projects/quota/assets"))["assets"])==64
        assert derive(base,"quota",quota_dem["path"],"color_relief")[0]==409

    with renderer(root) as base:
        assert ok(base,comp)==after
        same_pixels(native_rgba(ok(base,wms)),native_rgba(after))
        assert len(json.loads(ok(base,"/api/projects/a/assets"))["assets"])==3
        assert json.loads(ok(base,"/api/projects/b/assets"))["assets"]==[]
        assert json.loads(ok(base,"/api/projects/a"))["active"]["nodes"][1]["hillshade"]["azimuth"]==135
    print("PROJECT DEM HTTP PASS: strict numeric/noData/CRS/units/range validation, shared upload quota, isolated immutable raw DEM, real color relief + contour assets, live editable hillshade, native XYZ/WMS pixel parity and restart.")


if __name__=="__main__":
    with tempfile.TemporaryDirectory(prefix="project-dem-smoke-") as directory:
        main(Path(directory))
