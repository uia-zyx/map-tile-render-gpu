#!/usr/bin/env python3
"""Actual official Tegola cache seed, no HTTP server. Independent encoded SQL oracle."""
import hashlib,json,math,os,pathlib,subprocess,sys
tegola,container,root=pathlib.Path(sys.argv[1]),sys.argv[2],pathlib.Path(sys.argv[3])
root.mkdir(parents=True,exist_ok=True)
Z,X,Y=14,5000,5000
def sql(query):
    return subprocess.check_output(['docker','exec',container,'psql','-XAt','-v','ON_ERROR_STOP=1','-U','postgres','-d','map_test','-c',query],text=True).strip()
def q(s):return json.dumps(s)
layers=[('l_7061726b','parks','Polygon'),('l_6c696e65','lines','LineString'),('l_706f69','points','Point')]
toml=['tile_buffer = 64','[cache]','type = "file"','basepath = "${TEGOLA_CACHE_PATH}"','max_zoom = 14','[[providers]]','name = "rms"','type = "mvt_postgis"','uri = "${TEGOLA_PG_URI}"','srid = 3857']
for name,table,geom in layers:
    statement='SELECT ST_AsMVTGeom(geom,ST_TileEnvelope(!Z!,!X!,!Y!),4096,1024,true) AS geom,kind,rank,name,open FROM map_tile_test.'+table+' WHERE geom && ST_Expand(!BBOX!,!PIXEL_WIDTH!*64) AND active'
    toml+=['[[providers.layers]]','name = '+q(name),'geometry_type = '+q(geom),'geometry_fieldname = "geom"','id_fieldname = ""','sql = '+q(statement)]
toml+=['[[maps]]','name = "rms_native_fixture"']
for name,_,_ in layers:
    toml+=['[[maps.layers]]','name = '+q(name),'provider_layer = '+q('rms.'+name),'min_zoom = 0','max_zoom = 14']
config=root/'tegola.toml';config.write_text('\n'.join(toml)+'\n')
env={**os.environ,'TEGOLA_CACHE_PATH':str(root),'TEGOLA_PG_URI':os.environ['TEGOLA_TEST_PG_URI']}
for tile in ('14/5000/5000','14/6000/6000'):
    subprocess.run([str(tegola),'cache','seed','--config',str(config),'--map','rms_native_fixture','--concurrency','1','tile-name','--min-zoom','14','--max-zoom','14',tile],env=env,check=True)
    file=root/'rms_native_fixture'/tile
    assert file.is_file() and file.read_bytes().startswith(b'\x1f\x8b'),file
oracle={}
def transform(value):
    if isinstance(value[0],(int,float)):
        nx=(X+value[0]/4096)/(2**Z);ny=(Y+value[1]/4096)/(2**Z)
        return [nx*360-180,math.degrees(math.atan(math.sinh(math.pi*(1-2*ny))))]
    return [transform(v) for v in value]
for name,table,_ in layers:
    rows=json.loads(sql(f"SELECT json_agg(json_build_object('type','Feature','geometry',ST_AsGeoJSON(ST_AsMVTGeom(geom,ST_TileEnvelope({Z},{X},{Y}),4096,1024,true))::json,'properties',json_build_object('kind',kind,'rank',rank,'name',name,'open',open))) FROM map_tile_test.{table} WHERE active"))
    assert len(rows)==1
    for f in rows:f['geometry']['coordinates']=transform(f['geometry']['coordinates'])
    oracle[name]={'type':'FeatureCollection','features':rows}
(root/'oracle.json').write_text(json.dumps(oracle))
source=root/'rms_native_fixture/14/5000/5000'
print('TEGOLA_SEED_FIXTURE',source.stat().st_size,hashlib.sha256(source.read_bytes()).hexdigest())
