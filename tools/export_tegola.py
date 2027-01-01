#!/usr/bin/env python3
"""Opt-in export for a single authorized PostGIS source to Tegola + MapLibre.
The descriptor is explicit, never fetched from a remote server or inferred.
Only basic static geometry paint is supported; unsupported keys fail closed.
No database connection, credentials, subprocess or package dependency.
"""
import argparse, hashlib, json, math, pathlib, re
from urllib.parse import urlsplit

IDENT=re.compile(r'^[A-Za-z_][A-Za-z0-9_]{0,62}$')
ID=re.compile(r'^[A-Za-z0-9_-]{1,63}$')
GEOM={'Point','MultiPoint','LineString','MultiLineString','Polygon','MultiPolygon'}
PAINT={'fill','stroke','point','width','radius','generalize'}

def require(ok,msg):
    if not ok: raise ValueError(msg)
def keys(obj,allowed,required,ctx):
    require(isinstance(obj,dict),f'{ctx}: object required')
    require(set(obj)<=set(allowed) and set(required)<=set(obj),f'{ctx}: unsupported or missing keys {sorted(set(obj)-set(allowed))}')
def ident(name):
    require(isinstance(name,str) and IDENT.fullmatch(name),'unsafe SQL identifier')
    return '"'+name+'"'
def integer(v,lo,hi):
    require(type(v) is int and lo<=v<=hi,'integer out of bounds')
    return v
def number(v,lo,hi):
    require(type(v) in (int,float) and math.isfinite(v) and lo<=v<=hi,'invalid numeric paint parameter')
    return v
def scalar(value):
    if type(value) is bool:return 'TRUE' if value else 'FALSE'
    if type(value) is int:return str(integer(value,-(2**53-1),2**53-1))
    require(isinstance(value,str) and len(value.encode('utf8'))<=1024 and '\x00' not in value,'invalid filter value')
    # PostgreSQL UTF-8 literal via hex: no SQL escaping mode or Tegola token injection.
    return "convert_from(decode('"+value.encode('utf8').hex()+"','hex'),'UTF8')"
def predicates(items):
    require(isinstance(items,list) and len(items)<=32,'filter must be bounded equality conditions')
    out=[]
    for f in items:
        keys(f,{'column','op','value'},{'column','op','value'},'filter')
        require(f['op']=='eq','only exact equality filters supported')
        out.append(ident(f['column'])+' = '+scalar(f['value']))
    return out
def rgba(v):
    require(isinstance(v,list) and len(v)==4,'RGBA required')
    v=[number(x,0,1) for x in v]
    return '#'+''.join(f'{round(x*255):02x}' for x in v[:3]),v[3]
def quote(value):
    # JSON double-quoted strings subset of TOML basic strings for these values.
    return json.dumps(value,ensure_ascii=False)
def export(spec,base_url,cache_cap=14,port=8080):
    keys(spec,{'project','source_id','data_revision','layers'},{'project','source_id','data_revision','layers'},'manifest')
    for k in ('project','source_id','data_revision'):
        require(isinstance(spec[k],str) and ID.fullmatch(spec[k]),f'invalid {k}')
    cap=integer(cache_cap,0,22); port=integer(port,1024,65535)
    u=urlsplit(base_url); require(u.scheme in ('http','https') and u.hostname and not u.username and not u.password and not u.query and not u.fragment,'base URL must be an explicit trusted HTTP(S) endpoint without credentials or query')
    require(not any(c in base_url for c in ('{','}','\\','\r','\n')),'invalid URL')
    layers=spec['layers'];require(isinstance(layers,list) and 1<=len(layers)<=24,'1–24 explicit layers required')
    normalized=[]; paint=[]
    allowed={'id','schema','table','geometry','geometry_type','srid','filters','fields','style','min_zoom','max_zoom','visible','opacity'}
    required={'id','schema','table','geometry','geometry_type','srid','style'}
    seen=set()
    for l in layers:
        keys(l,allowed,required,'layer')
        lid=l['id'];require(isinstance(lid,str) and ID.fullmatch(lid) and lid not in seen,'invalid or duplicate layer ID');seen.add(lid)
        for k in ('schema','table','geometry'):ident(l[k])
        require(l['srid']==3857 and type(l['srid']) is int and l['geometry_type'] in GEOM,'only explicit 2D EPSG:3857 geometry types supported')
        pred=predicates(l.get('filters',[]))
        source_name='l_'+lid.encode('utf8').hex()
        fields=l.get('fields',{});require(isinstance(fields,dict) and len(fields)<=32,'explicit field contract must be a bounded object')
        for field,typ in fields.items():
            ident(field);require(field not in (l['geometry'],'geom') and typ in ('String','Number','Boolean'),'unsupported or reserved MVT attribute')
        fields=dict(sorted(fields.items()))
        # One explicit data layer per frozen SQL selection. Only explicitly declared fields are selected; no feature ID.
        g=ident(l['geometry']); table=ident(l['schema'])+'.'+ident(l['table'])
        sql='SELECT ST_AsMVTGeom('+g+',ST_TileEnvelope(!Z!,!X!,!Y!),4096,1024,true) AS geom'+''.join(', '+ident(f) for f in fields)+' FROM '+table+' WHERE '+g+' && ST_Expand(!BBOX!,!PIXEL_WIDTH!*64)'
        if pred:sql+=' AND '+' AND '.join(pred)
        normalized.append({'id':lid,'name':source_name,'sql':sql,'geometry_type':l['geometry_type'],'fields':fields,'filters':l.get('filters',[])})
        st=l['style'];keys(st,PAINT,{'fill','stroke','point','width','radius'},'basic style')
        require(not st.get('generalize',False),'native generalization is not represented by this Tegola export')
        lo=integer(l.get('min_zoom',0),0,22);hi=integer(l.get('max_zoom',22),lo,22)
        visible=l.get('visible',True);require(type(visible) is bool,'visibility must be boolean')
        opacity=number(l.get('opacity',1),0,1)
        fill,fa=rgba(st['fill']);line,la=rgba(st['stroke']);point,pa=rgba(st['point'])
        width=number(st['width'],0,128);radius=number(st['radius'],0,64)
        common={'source':'map-data','source-layer':source_name,'minzoom':lo,'maxzoom':hi+1,'layout':{'visibility':'visible' if visible else 'none'}}
        if fa and l['geometry_type'].endswith('Polygon'):paint.append(dict(common,id=lid+':fill',type='fill',paint={'fill-color':fill,'fill-opacity':fa*opacity}))
        if width and la and l['geometry_type'].endswith(('LineString','Polygon')):
            paint.append(dict(common,id=lid+':line',type='line',layout={**common['layout'],'line-cap':'round','line-join':'round'},paint={'line-color':line,'line-width':width,'line-opacity':la*opacity}))
        if radius and pa and l['geometry_type'].endswith('Point'):paint.append(dict(common,id=lid+':circle',type='circle',paint={'circle-color':point,'circle-radius':radius,'circle-opacity':pa*opacity}))
    require(paint,'no renderable basic paint')
    # Match the current Rust/Go wire profile; keep native decoded budgets separate.
    limits={'compressed_bytes':16*1024*1024,'expanded_bytes':32*1024*1024,'features':100000,'vertices_per_layer':250000,'command_varints':3000000,'tags':2000000,'decoded_layer_bytes':8*1024*1024,'decoded_project_bytes':32*1024*1024}
    identity={'project':spec['project'],'source_id':spec['source_id'],'data_revision':spec['data_revision'],'cap':cap,'layers':normalized,'validation_profile':'rust-native-mvt-v1','consumer_limits':limits,'anchor_policy':{'logical_region_zoom':14,'physical_maxzoom':cap,'addressing':'sparse_actual_xyz'}}
    if cap<14:identity.pop('anchor_policy') # legacy overview-only exports
    canonical=json.dumps(identity,sort_keys=True,separators=(',',':'),ensure_ascii=False).replace('\u2028','\\u2028').replace('\u2029','\\u2029')
    digest=hashlib.sha256(canonical.encode()).hexdigest()[:24]
    map_name='rms_'+digest
    toml=['tile_buffer = 64','[webserver]','port = '+quote('127.0.0.1:'+str(port)),'[cache]','type = "file"','basepath = "${TEGOLA_CACHE_PATH}"','max_zoom = '+str(cap),'[[providers]]','name = "rms"','type = "mvt_postgis"','uri = "${TEGOLA_PG_URI}"','srid = 3857']
    for n in normalized:
        toml+=['[[providers.layers]]','name = '+quote(n['name']),'geometry_type = '+quote(n['geometry_type']),'geometry_fieldname = "geom"','id_fieldname = ""','sql = '+quote(n['sql'])]
    toml+=['[[maps]]','name = '+quote(map_name)]
    for n in normalized:
        # Keep all frozen primitive geometry at anchor level; visibility belongs to JSON paint.
        toml+=['[[maps.layers]]','name = '+quote(n['name']),'provider_layer = '+quote('rms.'+n['name']),'min_zoom = 0','max_zoom = '+str(cap)]
    tiles=base_url.rstrip('/')+'/maps/'+map_name+'/{z}/{x}/{y}.pbf'
    style={'version':8,'name':'RustMap Tegola export','metadata':{'rustmap:profile':'quantized MVT preview; not lossless native rendering','rustmap:anchor-maxzoom':cap,'rustmap:logical-region-zoom':14,'rustmap:physical-maxzoom':cap,'rustmap:data-revision':spec['data_revision']},'sources':{'map-data':{'type':'vector','tiles':[tiles],'minzoom':0,'maxzoom':cap,'scheme':'xyz'}},'layers':[{'id':'background','type':'background','paint':{'background-color':'#e5e9e9'}}]+paint}
    if cap<14:style['metadata'].pop('rustmap:logical-region-zoom',None)
    return '\n'.join(toml)+'\n',style,{'format':'rms-tegola-cache-v2','map':map_name,'cache_maxzoom':cap,'source_manifest':identity,'native_lossless':False}
def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('manifest',type=pathlib.Path);p.add_argument('output',type=pathlib.Path);p.add_argument('--base-url',required=True);p.add_argument('--cache-maxzoom',type=int,default=14);p.add_argument('--port',type=int,default=8080);a=p.parse_args()
    require(a.manifest.stat().st_size<=256*1024,'manifest exceeds 256 KiB')
    config,style,manifest=export(json.loads(a.manifest.read_text()),a.base_url,a.cache_maxzoom,a.port)
    a.output.mkdir(parents=True,exist_ok=False)
    for name,value in [('tegola.toml',config),('style.json',json.dumps(style,indent=2,ensure_ascii=False)+'\n'),('export.json',json.dumps(manifest,indent=2,ensure_ascii=False)+'\n')]:
        (a.output/name).write_text(value)
if __name__=='__main__':main()
