#!/usr/bin/env python3
"""Actual managed PostGIS → verified Tegola → native MaskAtlas, independent original GeoJSON PNG oracle.

Run in disposable compiler CI fixture (never against a user database).
The two adjacent z14 physical tiles and z18 descendants use precisely aligned
geometry. Include/exclude and hidden catalog source memberships are deliberate.
"""
import contextlib, io, json, math, os, pathlib, re, subprocess, sys, tempfile
from urllib.parse import urlencode
from PIL import Image
from tegola_compiler_server_live import ROOT,SERVER,GO,CONTAINER,OUT,port,call,js,process
ORIGIN=20037508.342789244
Z=14; X=5010; Y=5000; N=2**Z; WORLD=2*ORIGIN/N/256
def merc(px,py):return (-ORIGIN+(X*256+px)*WORLD, ORIGIN-(Y*256+py)*WORLD)
def lonlat(px,py):
    mx,my=merc(px,py)
    return [mx/ORIGIN*180.,math.degrees(math.atan(math.sinh(my/6378137.)))]
def box(a,b,c,d):return [(a,b),(c,b),(c,d),(a,d),(a,b)]
def geom(typ,coords,convert):
    return {'type':typ,'coordinates':[[convert(*p) for p in ring] for ring in coords] if typ=='Polygon' else [convert(*p) for p in coords]}
def wkt(typ,coords):
    ring=lambda rr:','.join(f'{x:.12f} {y:.12f}' for x,y in map(lambda p:merc(*p),rr))
    return 'POLYGON('+','.join('('+ring(rr)+')' for rr in coords)+')' if typ=='Polygon' else 'LINESTRING('+ring(coords)+')'
def sql(s):
    return subprocess.check_output(['docker','exec','-i',CONTAINER,'psql','-XAt','-v','ON_ERROR_STOP=1','-U','postgres','-d','map_test'],input=s,text=True).strip()
def q(value):return "'"+value.replace("'","''")+"'"
def counts():
    return tuple(map(int,sql("""SELECT coalesce(sum(calls) FILTER (WHERE query ILIKE '%ST_AsMVT(%'),0),coalesce(sum(calls) FILTER (WHERE query ~ 'WITH search AS (NOT )?MATERIALIZED' AND query NOT ILIKE '%ST_AsMVT%'),0) FROM pg_stat_statements WHERE userid=(SELECT oid FROM pg_roles WHERE rolname='map_reader') AND query NOT ILIKE '%pg_stat_statements%';""").split('|')))
def picture(raw):return Image.open(io.BytesIO(raw)).convert('RGBA')
def mosaic(a,b):
    img=Image.new('RGBA',(512,256));img.paste(picture(a),(0,0));img.paste(picture(b),(256,0));return img
def run():
    generation=os.environ['MAP_POSTGIS_FINAL_STATIC_GENERATION']
    assert re.fullmatch('[0-9a-f]{16}',generation)
    schema='map_region_'+generation
    # (id, catalog kind, category, geometry, coordinates, nested typed tags)
    rows=[
      ('r1','mask-road','primary','LineString',[(20,128),(490,128)],{}),
      ('r2','mask-road','secondary','LineString',[(350,40),(350,220)],{}),
      ('urban','mask-include','residential','Polygon',[box(220,60,410,200),box(320,110,340,145)[::-1]],{'map:quarter_class':'noncombustible'}),
      ('urban2','mask-include','residential','Polygon',[box(360,70,445,190)],{'map:quarter_class':'urban_type'}),
      ('combustible','mask-include','residential','Polygon',[box(40,100,95,160)],{'map:quarter_class':'combustible'}),
      ('wrongscope','mask-other','residential','Polygon',[box(110,100,160,160)],{'map:quarter_class':'urban_type'}),
      ('missing','mask-include','residential','Polygon',[box(175,100,195,160)],{}),
      ('village','mask-exclude','residential','Polygon',[box(280,110,300,145)],{'place':'village'}),
      ('hamlet','mask-exclude','residential','Polygon',[box(380,110,395,145)],{'place':'hamlet'}),
      ('city','mask-exclude','residential','Polygon',[box(240,110,248,145)],{'place':'city'}),
      ('missingplace','mask-exclude','residential','Polygon',[box(405,110,415,145)],{}),
      ('wrongexclude','mask-other','residential','Polygon',[box(250,110,258,145)],{'place':'village'}),
    ]
    inserts=[]
    for id,kind,category,typ,coords,tags in rows:
        table='planet_osm_line' if typ=='LineString' else 'planet_osm_polygon'
        inserts.append(f"INSERT INTO {schema}.{table}(id,name,kind,category,tags,label_priority,overview,way) VALUES ({q('mask-oracle-'+id)},{q(id)},{q(kind)},{q(category)},{q(json.dumps(tags))}::jsonb,0,'no',ST_Multi(ST_GeomFromText({q(wkt(typ,coords))},3857)));")
    cleanup=f"DELETE FROM {schema}.planet_osm_line WHERE id LIKE 'mask-oracle-%'; DELETE FROM {schema}.planet_osm_polygon WHERE id LIKE 'mask-oracle-%';"
    sql(cleanup+''.join(inserts))
    try:
      with tempfile.TemporaryDirectory() as td:
        root=pathlib.Path(td)
        for k in ('projects','export','cache','ipc'):(root/k).mkdir(mode=0o700)
        conf=root/'config.json'
        conf.write_text(json.dumps({'renderer':'cpu','layers':[{'id':'local-template','title':'Local road','kind':'geojson','path':str(root/'local-road.geojson'),'style':{'generalize':False,'stroke':[1,.5,0,1],'width':7}}],
           'catalog':{'sources':[{'id':'regional','title':'Managed fixture','dsn_env':'MAP_REGION_DSN','tables':[
             {'id':'roads','schema':schema,'table':'planet_osm_line','geometry_column':'way'},
             {'id':'areas','schema':schema,'table':'planet_osm_polygon','geometry_column':'way'}]}]}}))
        mask={'sources':[{'layer_id':'landuse','filter':{'field':'tags.map:quarter_class','op':'in','values':['noncombustible','urban_type']},'min_zoom':10,'max_zoom':22},
                         {'layer_id':'rural-settlement','operation':'exclude','filter':{'field':'tags.place','op':'in','values':['village','hamlet']},'min_zoom':10,'max_zoom':22}],
              'inside_stroke':[1,1,1,1]}
        empty={'generalize':False,'fill':[0,0,0,0],'stroke':[0,0,0,0],'point':[0,0,0,0],'width':0,'radius':0}
        paint={**empty,'stroke':[1,.5,0,1],'width':7,'casing':{'width':11,'color':[0,0,0,1]},'spatial_mask':mask}
        eq=lambda field,value:{'op':'eq','column':field,'value':value}
        pred=lambda category:{'op':'and','children':[eq('kind','mask-road'),eq('category',category)]}
        filters={'landuse':eq('kind','mask-include'),'rural-settlement':eq('kind','mask-exclude'),'road1':pred('primary'),'road2':pred('secondary')}
        leaves=[]
        for id,alias,style in [('landuse','areas',empty),('rural-settlement','areas',empty),('road1','roads',paint),('road2','roads',paint)]:
            leaf={'kind':'layer','id':id,'title':id,'source_id':alias,'filter':filters[id],'style':style,'min_zoom':0,'max_zoom':22}
            if alias=='areas':leaf.update(visible=False,min_zoom=20)
            leaves.append(leaf)
        leaves.append({'kind':'layer','id':'local-road','title':'local-road','source_id':'local-template','style':paint,'min_zoom':0,'max_zoom':22})
        draft={'title':'Actual managed cached masks','sources':[{'kind':'catalog','id':'areas','source_id':'regional','table_id':'areas'},{'kind':'catalog','id':'roads','source_id':'regional','table_id':'roads'},{'kind':'configured','id':'local-template','layer_id':'local-template'}],'nodes':leaves}
        # Independent source file oracle contains the original complete
        # features, preselected only by the authored catalog base predicate.
        # Literal nested tag filters, include/exclude and source visibility
        # are still evaluated by the same established native MaskAtlas.
        oracle=[]
        for leaf in leaves:
            id=leaf['id']
            selected=[r for r in rows if (id=='landuse' and r[1]=='mask-include') or (id=='rural-settlement' and r[1]=='mask-exclude') or (id in ('road1','local-road') and r[1:3]==('mask-road','primary')) or (id=='road2' and r[1:3]==('mask-road','secondary'))]
            path=root/f'{id}.geojson'
            path.write_text(json.dumps({'type':'FeatureCollection','features':[{'type':'Feature','properties':{'tags':r[5]},'geometry':geom(r[3],r[4],lonlat)} for r in selected]}))
            cfg={'id':id,'title':id,'kind':'geojson','path':str(path),'style':leaf['style'],'min_zoom':leaf['min_zoom'],'max_zoom':22,'visible':leaf.get('visible',True)}
            oracle.append(cfg)
        original=root/'original.json';original.write_text(json.dumps({'renderer':'cpu','layers':oracle}))
        p=port();base=f'http://127.0.0.1:{p}';pp='/api/projects/tegola-mask-atlas'
        qport=port();other=f'http://127.0.0.1:{qport}'
        pointer=root/'managed-active';pointer.write_text(generation)
        env=os.environ.copy();env.update(MAP_POSTGIS_FINAL_STATIC_POINTER=str(pointer),MAP_CONFIG=str(conf),MAP_BIND=f'127.0.0.1:{p}',MAP_PROJECTS_DIR=str(root/'projects'),MAP_TEGOLA_PROJECT_EXPORT_ROOT=str(root/'export'),MAP_TEGOLA_CACHE_ROOT=str(root/'cache'),MAP_TEGOLA_IPC_ROOT=str(root/'ipc'),MAP_TEGOLA_IPC_BINARY=str(GO),MAP_TEGOLA_ACTIVATION='1',MAP_MVT_ENABLE='1',MAP_DISK_TILE_CACHE_MODE='off',MAP_TEGOLA_SPLIT_OVERLAY_PREVIEW='1',MAP_TEGOLA_GROUP_CACHE='1',MAP_TEGOLA_MASK_PREVIEW='1')
        oracle_env={k:v for k,v in os.environ.items() if not k.startswith('MAP_')};oracle_env.update(MAP_CONFIG=str(original),MAP_BIND=f'127.0.0.1:{qport}',MAP_RENDERER='cpu',MAP_DISK_TILE_CACHE_MODE='off')
        def render(host,prefix,z,x,y,ids):
            path=prefix+f'/composite/{z}/{x}/{y}.png?'+urlencode({'layers':','.join(ids),'renderer':'cpu','priorities':','.join(map(str,range(len(ids))))})
            status,data=call(host,'GET',path);assert status==200,(path,status,data[:500]);return data
        def compare(z,x,y,ids):
            native=render(base,pp,z,x,y,ids);legacy=render(other,'',z,x,y,ids)
            a,b=picture(native),picture(legacy)
            assert a.tobytes()==b.tobytes(),(z,x,y,ids,sum(v!=w for v,w in zip(a.tobytes(),b.tobytes())))
            return native
        with process(SERVER,[],oracle_env,root/'mask-original.log','mask-original',health=other+'/healthz'):
          with process(SERVER,[],env,root/'mask-cold.log','mask-cold',health=base+'/healthz'):
            js(base,'POST',pp,{'title':draft['title'],'clone_configured':False})
            saved=js(base,'PUT',pp,draft);rev=saved['revision']
            plan=js(base,'POST',pp+'/tegola/plan',{'revision':rev,'cache_maxzoom':14})
            (OUT/'mask-plan.json').write_text(json.dumps(plan,indent=2))
            assert plan['compile_ready'] and not plan['maplibre_style_compatible'],plan
            before=counts()
            act=js(base,'POST',pp+'/tegola/activate',{'revision':rev,'cache_maxzoom':14,'probe':[Z,X,Y],'allow_quantized_preview':True})
            assert act['active'];assert counts()[1]==before[1]
            first=compare(Z,X,Y,['road1','road2']);second=compare(Z,X+1,Y,['road1','road2'])
            im=mosaic(first,second);orange=(255,128,0,255);white=(255,255,255,255)
            for px in (225,244,255,256,270,350,410,430):
                assert im.getpixel((px,128))==white,(px,im.getpixel((px,128)))
            for px in (50,120,185,290,330,388,460):
                assert im.getpixel((px,128))==orange,(px,im.getpixel((px,128)))
            assert im.getpixel((350,90))==white and im.getpixel((300,123))[:3]==(0,0,0)
            im.save(OUT/'tegola-mask-seam.png')
            # Same native cache, two adjacent overzoom children, exact native
            # raster parity to independent complete geometry (grid aligned).
            tiles=[(18,X*16+15,Y*16+8),(18,(X+1)*16,Y*16+8)]
            for z,x,y in tiles:compare(z,x,y,['road1','road2'])
            warmed=counts();assert warmed[1]==before[1],(before,warmed)
            for x in (X,X+1):
                expected=compare(Z,x,Y,['road1'])
                status,data=call(base,'GET',pp+f'/tiles/road1/{Z}/{x}/{Y}.png?renderer=cpu')
                assert status==200 and picture(data).tobytes()==picture(expected).tobytes()
                compare(Z,x,Y,['road1','road2'])
            # Static GeoJSON target with a dynamic managed mask must use
            # the same verified source and must never retain unversioned PNG.
            local=compare(Z,X,Y,['local-road'])
            for _ in range(2):
                status,data=call(base,'GET',pp+f'/tiles/local-road/{Z}/{X}/{Y}.png?renderer=cpu')
                assert status==200 and picture(data).tobytes()==picture(local).tobytes()
            assert counts()==warmed,'warm mask generated new SQL instead of verified source'
            pointer.write_text('0000000000000000')
            try:
                status,raw=call(base,'GET',pp+f'/tiles/local-road/{Z}/{X}/{Y}.png?renderer=cpu')
                assert status==503,(status,raw[:200])
                assert counts()==warmed,'stale generation must not query or return old local target PNG'
            finally:pointer.write_text(generation)
            # Unsupported positive buffer must fail closed (this initial
            # profile covers only the stock zero-buffer mask). No direct SQL.
            changed=json.loads(json.dumps(paint));changed['spatial_mask']['sources'][0]['buffer_m']=10
            status,raw=call(base,'GET',pp+f'/tiles/road1/{Z}/{X}/{Y}.png?'+urlencode({'renderer':'cpu','style':json.dumps(changed)}))
            assert status in (400,409,422), (status,raw[:500]);assert counts()==warmed
            assert js(base,'GET',pp)['revision']==rev and js(base,'GET',pp)['active']==saved['active']
          with process(SERVER,[],env,root/'mask-warm.log','mask-warm',health=base+'/healthz'):
            for z,x,y in [(Z,X,Y),(Z,X+1,Y),*tiles]:compare(z,x,y,['road1','road2'])
            assert counts()==warmed,'restart repeated source SQL'
            print('TEGOLA_MASK_ATLAS_ACTUAL_PASS exact independent complete GeoJSON RGBA, include/exclude/nested filter/catalog membership, hidden sources, adjacent native+overzoom, casing, warm+restart SQL0, invalid buffer and stale managed source for local target fail-closed',flush=True)
    finally:sql(cleanup)
if __name__=='__main__':run()
