#!/usr/bin/env python3
"""Real server WMTS KVP & OGC map tile discovery, native XYZ byte parity."""
import io,json,math,os,pathlib,socket,subprocess,sys,tempfile,time,urllib.request,urllib.error,urllib.parse,xml.etree.ElementTree as ET
from PIL import Image
binary=pathlib.Path(sys.argv[1]).resolve()
O=20037508.342789244
real_db='--postgis' in sys.argv
if real_db:assert os.environ.get('MAP_TILE_TEST_POSTGIS_DSN'),'configured read-only PostGIS fixture required'
expected_layers={'same','scaled'}|({'db-places'} if real_db else set())
ns={'w':'http://www.opengis.net/wmts/1.0','o':'http://www.opengis.net/ows/1.1','x':'http://www.w3.org/1999/xlink'}
with tempfile.TemporaryDirectory() as tmp:
    root=pathlib.Path(tmp)
    (root/'data.geojson').write_text(json.dumps({'type':'FeatureCollection','features':[{'type':'Feature','properties':{},'geometry':{'type':'Polygon','coordinates':[[[10,-30],[30,-30],[30,-10],[10,-10],[10,-30]]]}}]}))
    style={'fill':[0,1,0,1],'stroke':[0,1,0,1],'generalize':False}
    layer={'title':'A & <B>','kind':'geojson','path':'data.geojson','style':style,'min_zoom':1,'max_zoom':2}
    cfg={'renderer':'cpu','layers':[
        {**layer,'id':'same'},
        {**layer,'id':'hidden','visible':False},
        {**layer,'id':'zero','opacity':0},
        {**layer,'id':'scaled','min_zoom':0,'max_zoom':3,'max_scale_denominator':2*O/256/.00028/4,'min_scale_denominator':2*O/256/.00028/8},
        {**layer,'id':'unavailable','max_scale_denominator':1}
    ]}
    if real_db:
        cfg['layers'].append({'id':'db-places','title':'Dynamic places','kind':'postgis','style':{'point':[1,0,0,1],'radius':6,'generalize':False}})
        cfg['catalog']={'sources':[{'id':'wmts-fixture','title':'Read-only fixture','dsn_env':'MAP_TILE_TEST_POSTGIS_DSN','tables':[{'id':'places','schema':'map_tile_test','table':'places','geometry_column':'geom'}]}],'trees':[{'source_id':'wmts-fixture','table_id':'places','nodes':[{'kind':'layer','layer_id':'db-places'}]}]}
    (root/'config.json').write_text(json.dumps(cfg))
    with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
    base=f'http://127.0.0.1:{port}';env={k:v for k,v in os.environ.items() if not k.startswith('MAP_')}
    env.update(MAP_BIND=f'127.0.0.1:{port}',MAP_CONFIG=str(root/'config.json'),MAP_RENDERER='cpu',MAP_PROJECTS_DIR=str(root/'projects'))
    if real_db:env['MAP_TILE_TEST_POSTGIS_DSN']=os.environ['MAP_TILE_TEST_POSTGIS_DSN']
    with (root/'server.log').open('w+') as log:
        proc=subprocess.Popen([str(binary)],cwd=root,env=env,stdout=log,stderr=log)
        def call(path,method='GET',body=None):
            q=urllib.request.Request(base+path,method=method,data=json.dumps(body).encode() if body is not None else None,headers={'Content-Type':'application/json'})
            try:
                with urllib.request.urlopen(q,timeout=60) as res:return res.status,res.headers,res.read()
            except urllib.error.HTTPError as e:return e.code,e.headers,e.read()
        def ok(path,method='GET',body=None):
            status,h,raw=call(path,method,body);assert status==200,(path,status,raw[:200]);return h,raw
        def caps(prefix=''):
            h,raw=ok(prefix+'/wmts?service=WMTS&request=GetCapabilities&acceptversions=1.0.0')
            assert h.get_content_type()=='application/xml' and h['Cache-Control']=='no-store'
            assert b'map_tile_test' not in raw and b'MAP_TILE_TEST_POSTGIS_DSN' not in raw
            doc=ET.fromstring(raw);assert doc.tag=='{'+ns['w']+'}Capabilities' and doc.attrib['version']=='1.0.0'
            ops=doc.findall('.//o:Operation',ns);assert {v.attrib['name'] for v in ops}=={'GetCapabilities','GetTile'}
            for op in ops:assert op.find('.//o:Get',ns).attrib['{'+ns['x']+'}href']==base+prefix+'/wmts?'
            matrix=doc.find('w:Contents/w:TileMatrixSet',ns)
            assert matrix.findtext('o:Identifier',namespaces=ns)=='WebMercatorQuad'
            assert matrix.findtext('o:SupportedCRS',namespaces=ns)=='urn:ogc:def:crs:EPSG::3857'
            bbox=matrix.find('o:BoundingBox',ns);assert list(map(float,bbox.findtext('o:LowerCorner',namespaces=ns).split()))==[-O,-O]
            matrices=matrix.findall('w:TileMatrix',ns);assert len(matrices)==23
            for z,m in enumerate(matrices):
                assert m.findtext('o:Identifier',namespaces=ns)==str(z)
                assert [int(m.findtext('w:'+k,namespaces=ns)) for k in ('TileWidth','TileHeight','MatrixWidth','MatrixHeight')]==[256,256,2**z,2**z]
                assert list(map(float,m.findtext('w:TopLeftCorner',namespaces=ns).split()))==[-O,O]
                assert math.isclose(float(m.findtext('w:ScaleDenominator',namespaces=ns)),2*O/256/.00028/(2**z),rel_tol=1e-14)
            return {l.findtext('o:Identifier',namespaces=ns):l for l in doc.findall('w:Contents/w:Layer',ns)}
        def wmts(prefix='',**changes):
            p=dict(SERVICE='WMTS',REQUEST='GetTile',VERSION='1.0.0',LAYER='same',STYLE='default',FORMAT='image/png',TILEMATRIXSET='WebMercatorQuad',TILEMATRIX='2',TILEROW='2',TILECOL='2')
            p.update(changes);return prefix+'/wmts?'+urllib.parse.urlencode(p)
        def error(url,expected,locator=None):
            code,h,raw=call(url);assert code==400,(code,raw[:200])
            doc=ET.fromstring(raw);e=doc.find('o:Exception',ns);assert e.attrib['exceptionCode']==expected,(url,e.attrib)
            if locator:assert e.attrib['locator']==locator
        try:
            for _ in range(120):
                try:
                    if call('/healthz')[0]==200:break
                except OSError:pass
                time.sleep(.2)
            else:raise AssertionError('renderer readiness timeout')
            layers=caps();assert set(layers)==expected_layers
            h,raw=ok('/wmts?SERVICE=WMTS&REQUEST=GetCapabilities&ACCEPTFORMATS=text/xml');assert h.get_content_type()=='text/xml' and ET.fromstring(raw).tag=='{'+ns['w']+'}Capabilities'
            error('/wmts?SERVICE=WMTS&REQUEST=GetCapabilities&ACCEPTFORMATS=application/json','InvalidParameterValue','ACCEPTFORMATS')
            assert layers['same'].findtext('o:Title',namespaces=ns)=='A & <B>'
            def matrix_limits(l):return [int(v.findtext('w:TileMatrix',namespaces=ns)) for v in l.findall('.//w:TileMatrixLimits',ns)]
            assert matrix_limits(layers['same'])==[1,2] and matrix_limits(layers['scaled'])==[2]
            expected=ok('/tiles/same/2/2/2.png')[1];assert Image.open(io.BytesIO(expected)).getchannel('A').getbbox()
            h,got=ok(wmts());assert h.get_content_type()=='image/png' and got==expected
            for change,loc in [({'LAYER':'hidden'},'LAYER'),({'LAYER':'zero'},'LAYER'),({'LAYER':'unknown'},'LAYER'),({'LAYER':'unavailable'},'LAYER'),({'STYLE':'arbitrary'},'STYLE'),({'FORMAT':'image/jpeg'},'FORMAT'),({'TILEMATRIXSET':'EPSG4326'},'TILEMATRIXSET'),({'TILEMATRIX':'23'},'TILEMATRIX'),({'TILEMATRIX':'0'},'TILEMATRIX'),({'LAYER':'scaled','TILEMATRIX':'1'},'TILEMATRIX')]:
                error(wmts(**change),'InvalidParameterValue',loc)
            error(wmts(TILEROW='4'),'TileOutOfRange','TILEROW');error(wmts(TILECOL='4'),'TileOutOfRange','TILECOL')
            error(wmts()+'&layer=same','InvalidParameterValue','REQUEST')
            error(wmts()+'&LAYER=same','InvalidParameterValue','REQUEST')
            error('/wmts?SERVICE=WMTS&REQUEST=GetTile','MissingParameterValue','VERSION')
            error('/wmts?SERVICE=WMTS&REQUEST=GetFeatureInfo','OperationNotSupported','REQUEST')
            def api(prefix=''):
                landing=json.loads(ok(prefix+'/ogc')[1]);assert landing['links'][1]['href']==base+prefix+'/ogc/collections'
                cols=json.loads(ok(prefix+'/ogc/collections')[1]);assert set(c['id'] for c in cols['collections'])==expected_layers
                path=prefix+'/ogc/collections/same/map/tiles'
                ts=json.loads(ok(path)[1])['tilesets'][0];assert ts['dataType']=='map'
                assert [m['tileMatrix'] for m in ts['tileMatrixSetLimits']]==['1','2']
                assert json.loads(ok(path+'/WebMercatorQuad')[1])==ts
                tms=json.loads(ok(prefix+'/ogc/tileMatrixSets/WebMercatorQuad')[1]);assert len(tms['tileMatrices'])==23
                assert tms['tileMatrices'][2]['matrixWidth']==4
                return ok(path+'/WebMercatorQuad/2/2/2')[1]
            assert api()==expected
            def dynamic(prefix=''):
                # Actual indexed fixture A at Moscow coordinate 37.6/55.7.
                native=ok(prefix+'/tiles/db-places/4/9/5.png')[1]
                assert Image.open(io.BytesIO(native)).getchannel('A').getbbox()
                assert ok(wmts(prefix,LAYER='db-places',TILEMATRIX='4',TILEROW='5',TILECOL='9'))[1]==native
                assert ok(prefix+'/ogc/collections/db-places/map/tiles/WebMercatorQuad/4/5/9')[1]==native
                return native
            if real_db:dynamic_png=dynamic()
            assert call('/ogc/collections/hidden/map/tiles')[0]==404
            assert call('/ogc/collections/same/map/tiles/WebMercatorQuad/2/4/2')[0]==404
            assert call('/ogc/collections/same/map/tiles/WebMercatorQuad/2/2/2?style=evil')[0]==400
            for slug,color in [('alpha',[1,0,0,1]),('beta',[0,0,1,1])]:
                pref='/api/projects/'+slug
                draft=json.loads(ok(pref,'POST',{'title':slug})[1])['active']
                node=next(n for n in draft['nodes'] if n['id']=='same');node['style']['fill']=color
                ok(pref,'PUT',draft);assert set(caps(pref))==expected_layers
                h,actual=ok(wmts(pref));assert h['Cache-Control']=='no-store'
                assert actual==ok(pref+'/tiles/same/2/2/2.png')[1]==api(pref)
                assert actual!=expected
                if real_db:assert dynamic(pref)==dynamic_png
            assert ok(wmts('/api/projects/alpha'))[1]!=ok(wmts('/api/projects/beta'))[1]
            assert ok(wmts())[1]==expected
            code,h,raw=call(wmts('/api/projects/absent'));assert code==404 and h.get_content_type()=='application/xml'
            assert ET.fromstring(raw).find('o:Exception',ns).attrib['locator']=='PROJECT'
            code,h,raw=call('/api/projects/absent/ogc');assert code==404 and json.loads(raw)['code']==404
            # Actual GDAL WMTS client: discovery and native RGBA map retrieval.
            # GDAL does not automatically infer max zoom from TileMatrixSetLimits;
            # select the explicitly advertised native matrix 2.
            # No QGIS GUI claimed.
            url=base+'/wmts?SERVICE=WMTS&REQUEST=GetCapabilities'
            ds=f'WMTS:{url},layer=same,tilematrixset=WebMercatorQuad,tilematrix=2'
            info=subprocess.run(['gdalinfo','-json',ds],capture_output=True,text=True,timeout=60)
            assert info.returncode==0,info.stderr
            i=json.loads(info.stdout);assert i['driverShortName']=='WMTS' and i['size']==[1024,1024],i
            out=root/'gdal.png'
            trans=subprocess.run(['gdal_translate','-of','PNG','-srcwin','512','512','256','256',ds,str(out)],capture_output=True,text=True,timeout=60)
            assert trans.returncode==0,trans.stderr
            a=Image.open(out).convert('RGBA');b=Image.open(io.BytesIO(expected)).convert('RGBA')
            assert a.tobytes()==b.tobytes(), 'GDAL native WMTS PNG pixels differ from XYZ'
            print('PASS: WMTS XML matrix/scale/limits, strict OWS invalid requests, actual GDAL WMTS discovery+RGBA, OGC map discovery/tiles, exact XYZ PNG bytes, scoped saved styles and isolation'+('; actual indexed PostGIS z4 nonempty exact native tile in root/2 scopes' if real_db else ''))
        except Exception:
            log.seek(0);print(log.read()[-5000:]);raise
        finally:
            proc.terminate();proc.wait(timeout=10)
