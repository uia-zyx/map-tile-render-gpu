#!/usr/bin/env python3
"""Build a self-contained, no-database topographic example from the pinned OSM/DSM.

Outputs a new directory atomically; input sources never change. Requires GDAL CLI.
"""
import argparse
import csv
import json
import math
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from materialize_preset import HERE, PRESETS, load, materialize, read

def run(*args):
    subprocess.run([str(x) for x in args], check=True)

def write(path, value):
    path.write_text(json.dumps(value, ensure_ascii=False, separators=(',', ':'), allow_nan=False)+'\n', encoding='utf-8')

def filters(nodes, inherited=()):
    for node in nodes:
        active = inherited + ((node['filter'],) if 'filter' in node else ())
        if node['kind']=='group':
            yield from filters(node['children'], active)
        else:
            yield node['layer_id'], active

def matches(f, props):
    op=f['op']
    if op=='and': return all(matches(child, props) for child in f['children'])
    if op=='or': return any(matches(child, props) for child in f['children'])
    if op in ('eq','ne'):
        value=props[f['column']]
        return value==f['value'] if op=='eq' else value!=f['value']
    raise ValueError(f'Unsupported catalog filter: {op}')

def collection(features):
    return {'type':'FeatureCollection','features':features}

def generate(out, interval, preset="russian-topo"):
    source=HERE/'data'
    base_config=read(HERE/'config.json')
    config=materialize(base_config, load(preset))
    config['builtin_preset']=preset
    data=out/'data';data.mkdir()
    for name in ('monaco-dem.tif','monaco-coastline.geojson','monaco-elevation-points.geojson','paper-background.geojson','ATTRIBUTION.txt'):
        shutil.copyfile(source/name,data/name)
    with tempfile.TemporaryDirectory() as work:
        work=Path(work)
        run(sys.executable,HERE/'prepare_osm.py',source/'monaco-261222.osm.pbf',work)
        csv.field_size_limit(16*1024*1024)
        counts={}
        for tree in config.pop('catalog')['trees']:
            rows=[]
            with (work/(tree['table_id']+'.csv')).open(encoding='utf-8',newline='') as stream:
                for ident,name,kind,category,geom,tags,rank in csv.reader(stream):
                    rows.append({'type':'Feature','properties':{'id':ident,'name':name,'kind':kind,'category':category,'tags':json.loads(tags),'label_priority':int(rank)},'geometry':json.loads(geom)})
            for layer_id,conditions in filters(tree['nodes']):
                selected=[f for f in rows if all(matches(condition,f['properties']) for condition in conditions)]
                write(data/(layer_id+'.geojson'),collection(selected))
                counts[layer_id]=len(selected)
            assigned={f['properties']['id']:0 for f in rows}
            for layer_id,conditions in filters(tree['nodes']):
                # The optional Russian settlement background is a genuine
                # source polygon overlay, not a second partition assignment.
                if layer_id=='rural-settlement':continue
                for f in rows:
                    if all(matches(condition,f['properties']) for condition in conditions):
                        assigned[f['properties']['id']]+=1
            if tree['table_id']=='lines':
                counts['coastline']=sum(f['properties']['kind']=='coastline' for f in rows)
                for f in rows:
                    if f['properties']['kind']=='coastline':assigned[f['properties']['id']]+=1
            if any(n!=1 for n in assigned.values()):
                raise ValueError(f"{tree['table_id']} must assign every source geometry exactly once")
            counts[tree['table_id']+'_source_records']=len(rows)
        # Native metric CRS and approximate native spacing; no invented elevations.
        metric=work/'metric.tif';raw=work/'contours-utm.geojson';geo=work/'contours-wgs84.geojson'
        run('gdalwarp','-q','-t_srs','EPSG:32632','-tr','30','30','-r','bilinear','-dstnodata','-9999',data/'monaco-dem.tif',metric)
        run('gdal_contour','-q','-i',interval,'-a','ELEV','-f','GeoJSON',metric,raw)
        run('ogr2ogr','-f','GeoJSON','-t_srs','EPSG:4326','-lco','RFC7946=YES',geo,raw)
        minor=[];major=[]
        for f in read(geo)['features']:
            elev=f['properties']['ELEV']
            if elev<=0:continue  # no zero-level lines across the sea
            index=math.isclose(elev/(interval*5),round(elev/(interval*5)),abs_tol=1e-8)
            f['properties'].update(ELEV=int(round(elev)),index=index,interval_m=interval)
            (major if index else minor).append(f)
        write(data/'monaco-contours.geojson',collection(minor))
        write(data/'monaco-index-contours.geojson',collection(major))
        counts.update(contours=len(minor),index_contours=len(major))
        palette=work/'palette.txt'
        palette.write_text('-100 174 216 222 255\n0 174 216 222 255\n1 248 245 228 255\n100 241 242 215 255\n300 223 231 195 255\n600 225 214 180 255\n1000 244 230 207 255\nnv 0 0 0 0\n')
        display=work/'display.tif'
        run('gdalwarp','-q','-t_srs','EPSG:32632','-tr','10','10','-r','cubicspline','-dstnodata','-9999',data/'monaco-dem.tif',display)
        run('gdaldem','color-relief','-q','-alpha','-co','COMPRESS=DEFLATE',display,palette,data/'monaco-relief.tif')
    for layer in config['layers']:
        if layer['kind']=='postgis':
            for key in ('dsn_env','table','geometry_column'):layer.pop(key,None)
            layer.update(kind='geojson',path='data/'+layer['id']+'.geojson')
    # Landcover over tinted terrain; shade above both, below hydro/contours/roads.
    layers=config['layers']
    for id in ('hillshade','hillshade-light'):
        shade=layers.pop(next(i for i,l in enumerate(layers) if l['id']==id))
        layers.insert(next(i for i,l in enumerate(layers) if l['id']=='water'),shade)
    config['renderer']='cpu'
    write(out/'config.json',config)
    # The shared gallery seeds all four projects against the original source
    # bounds, rather than inheriting the selected preset's narrowed zooms.
    source_bounds={l['id']:(l.get('min_zoom',0),l.get('max_zoom',22)) for l in base_config['layers']}
    for layer in config['layers']:
        layer['min_zoom'],layer['max_zoom']=source_bounds[layer['id']]
    write(out/'config.seed.json',config)
    write(out/'dem-registry.json',read(HERE/'dem-registry.json'))
    write(out/'manifest.json',{'contour_interval_m':interval,'index_interval_m':interval*5,'counts':counts,'source':'Pinned Monaco OSM PBF and Copernicus GLO30 DSM','note':'Derived DSM elevations, not surveyed or an official Soviet sheet.'})
    print(json.dumps(counts,ensure_ascii=False))

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--out',type=Path,required=True)
    parser.add_argument('--interval',type=int,choices=(10,20,25,50),default=20)
    parser.add_argument('--preset',choices=PRESETS,default='russian-topo')
    a=parser.parse_args();out=a.out.resolve()
    if out.exists():parser.error('choose a new output directory; existing data is not overwritten')
    out.parent.mkdir(parents=True,exist_ok=True)
    with tempfile.TemporaryDirectory(dir=out.parent) as temp:
        stage=Path(temp)/'example';stage.mkdir();generate(stage,a.interval,a.preset);stage.rename(out)
    print(f'MAP_CONFIG={out}/config.json MAP_DEM_CONFIG={out}/dem-registry.json')

if __name__=='__main__':main()
