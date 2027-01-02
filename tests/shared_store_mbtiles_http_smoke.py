"""Actual shared MBTiles native rendering, not GDAL or mocked images.
Two independent projects link exactly the same raw archives; no copies.
"""
import hashlib,io,json,os,pathlib,sqlite3,sys,tempfile
from urllib.parse import urlencode
from PIL import Image
from metatile_http_smoke import Native,xyz,wms,meta
from mounted_raster_mbtiles_http_smoke import archive,rgba,close_pixels,reduced,encode,source_image,B,Z,X,Y
from vector_mbtiles_http_smoke import make_archive,helper


def run(binary,work):
    store=work/'store'
    for name in ('data','raster','vector'):(store/name).mkdir(parents=True,exist_ok=True)
    files=store/'raster';cases=[('flat-png','PNG',256,False,'tms'),('normalized-jpeg','JPEG',256,True,'tms'),('normalized-webp','WEBP',512,True,'xyz')]
    source={name:archive(files/(name+'.mbtiles'),fmt,size,norm,scheme) for name,fmt,size,norm,scheme in cases}
    original={p.name:hashlib.sha256(p.read_bytes()).hexdigest() for p in files.glob('*.mbtiles')}
    invalid=files/'bad.mbtiles';invalid.write_bytes(b'not SQLite')
    vector=files/'vector.mbtiles';make_archive(vector);vector_sha=hashlib.sha256(vector.read_bytes()).hexdigest()
    view=files/'view.mbtiles'
    with sqlite3.connect(view) as db:db.executescript("CREATE TABLE metadata(name TEXT PRIMARY KEY,value TEXT);CREATE TABLE storage(zoom_level,tile_column,tile_row,tile_data);CREATE VIEW tiles AS SELECT * FROM storage;INSERT INTO metadata VALUES('format','png');")
    (work/'config.json').write_text(json.dumps({'renderer':'cpu','layers':[]}));projects=work/'projects'
    env={'MAP_SHARED_STORE_ROOT':str(store),'MAP_PROJECT_EDITABLE_SOURCE_ZOOM':'1','MAP_DISK_TILE_CACHE_MODE':'off'}
    if os.environ.get('RUSTMAP_BROWSE_BROWSER_DIST'):env['MAP_WEB_DIST']=os.environ['RUSTMAP_BROWSE_BROWSER_DIST']
    def launch(label):return Native(binary,work,work/(label+'.log'),projects,env)
    s=launch('shared-archives');metrics={};draft={'title':'Shared MBTiles','sources':[],'nodes':[]}
    try:
        listing=s.json('/api/store/browse?folder=raster')['entries'];by_name={r['file']['name']:r['file'] for r in listing}
        assert by_name['bad.mbtiles']['ready'] is False
        for name,fmt,size,norm,scheme in cases:
            path='store:raster/'+name+'.mbtiles';assert by_name[name+'.mbtiles']['ready'] and not by_name[name+'.mbtiles']['import_required']
            draft['sources'].append({'kind':'asset','id':name,'path':path})
            draft['nodes'].append({'kind':'layer','id':name,'source_id':name,'title':name,'style':{},'visible':True,'opacity':1.,'min_zoom':0,'max_zoom':22})
        for name in ('a','b'):
            p='/api/projects/'+name;s.json(p,{'title':name,'clone_configured':False},'POST');s.json(p,draft,'PUT');assert s.json(p)['active']['sources']==draft['sources']
            assert s.json(p+'/assets')['assets']==[]
        assert not list(projects.rglob('*.mbtiles'))
        for name,fmt,size,norm,scheme in cases:
            def paths(p):return (p+f'/raster-mbtiles/{name}/{Z}/{X}/{Y}.png',p+f'/tiles/{name}/{Z}/{X}/{Y}.png',p+xyz([name],Z,X,Y))
            pa,pb=paths('/api/projects/a'),paths('/api/projects/b')
            tj=s.json('/api/projects/a/raster-mbtiles-tilejson/'+name);assert tj['tileSize']==size and tj['minzoom']==tj['maxzoom']==Z and tj['bounds']==list(B)
            raw=s.get(pa[0])[0];assert raw==s.get(pb[0])[0];close_pixels(rgba(raw),source[name],2 if fmt=='JPEG' else 0)
            expected=reduced(source[name]);a=s.get(pa[1])[0];assert a==s.get(pb[1])[0];close_pixels(rgba(a),expected,2 if fmt=='JPEG' else 0)
            c=s.get(pa[2],'MISS')[0];assert s.get(pa[2],'HIT')[0]==c and s.get(pb[2])[0]==c
            close_pixels(rgba(s.get('/api/projects/a'+wms([name],Z,X,Y))[0]),expected,2 if fmt=='JPEG' else 0)
            expanded=rgba(s.get('/api/projects/a'+meta([name],Z,0,0))[0]);close_pixels(expanded.crop((256,256,512,512)),expected,2 if fmt=='JPEG' else 0)
            for xx,yy,expected_coverage in [(2,1,'stored' if fmt=='JPEG' else 'stored-transparent'),(1,2,'missing'),(3,3,'uncovered')]:
                code,h,body,_=s.call(f'/api/projects/a/raster-mbtiles/{name}/{Z}/{xx}/{yy}.png');assert h['x-map-source-coverage']==expected_coverage,(code,h)
            assert s.call(f'/api/projects/a/raster-mbtiles/{name}/3/2/2.png')[0]==404
            assert s.call(f'/api/projects/a/raster-mbtiles/{name}/{Z}/2/2.png')[0]>=400
            metrics[name]={'native_size':size,'sha256':hashlib.sha256(c).hexdigest(),'identical_projects':True}
        if os.environ.get('RUSTMAP_BROWSE_BROWSER_DIST'):
            from playwright.sync_api import sync_playwright,expect
            s.json('/api/projects/browser',{'title':'Shared archive UI','clone_configured':False},'POST')
            with sync_playwright() as pw:
                browser=pw.chromium.launch(executable_path=os.environ.get('CHROME_PATH','/usr/bin/chromium'),args=['--no-sandbox','--disable-dev-shm-usage','--disable-webgl','--disable-webgl2'])
                page=browser.new_page(viewport={'width':390,'height':844},color_scheme='dark');errors=[];page.on('pageerror',lambda error:errors.append(str(error)))
                page.goto(s.base+'/studio?project=browser&lang=ru&workspace=data');e=page.get_by_role('region',name='Хранилище файлов')
                e.get_by_role('button',name='raster',exact=False).click();e.get_by_role('button',name='flat-png.mbtiles',exact=False).click()
                expect(e.get_by_text('Растровый архив проверен',exact=False)).to_be_visible();page.screenshot(path=str(work/'shared-mbtiles-390-selected.png'))
                e.get_by_role('button',name='Добавить в проект').click();page.wait_for_function("()=>document.body.textContent.includes('Изменения сохранены.')")
                active=s.json('/api/projects/browser')['active'];assert len(active['sources'])==1 and active['sources'][0]['path']=='store:raster/flat-png.mbtiles';layer=active['nodes'][0]['id']
                rendered=s.get('/api/projects/browser'+xyz([layer],Z,X,Y))[0];assert hashlib.sha256(rendered).hexdigest()==metrics['flat-png']['sha256']
                expect(e.get_by_role('button',name='flat-png.mbtiles',exact=False)).to_have_attribute('aria-pressed','true');expect(e.get_by_role('navigation',name='Путь к папке')).to_contain_text('raster');expect(e.locator('.store-selection')).to_contain_text('Подключён к проекту')
                page.screenshot(path=str(work/'shared-mbtiles-390-linked.png'))
                # Choose a second archive on the same Data screen without
                # returning to the root, and preserve the search after save.
                e.get_by_role('textbox',name='Поиск файлов').fill('normalized-webp');e.get_by_role('button',name='normalized-webp.mbtiles',exact=False).click()
                expect(e.get_by_role('button',name='Добавить в проект')).to_be_enabled();e.get_by_role('button',name='Добавить в проект').click();page.wait_for_function("()=>document.body.textContent.includes('Изменения сохранены.')")
                expect(e.get_by_role('textbox',name='Поиск файлов')).to_have_value('normalized-webp');expect(e.get_by_role('button',name='normalized-webp.mbtiles',exact=False)).to_have_attribute('aria-pressed','true');expect(e.locator('.store-selection')).to_contain_text('Подключён к проекту')
                active=s.json('/api/projects/browser')['active'];assert len(active['sources'])==2 and active['sources'][1]['path']=='store:raster/normalized-webp.mbtiles';layer2=active['nodes'][1]['id'];rendered2=s.get('/api/projects/browser'+xyz([layer2],Z,X,Y))[0];assert hashlib.sha256(rendered2).hexdigest()==metrics['normalized-webp']['sha256']
                assert s.json('/api/projects/browser/assets')['assets']==[];page.screenshot(path=str(work/'shared-mbtiles-390-second-linked.png'));assert page.evaluate('document.documentElement.scrollWidth <= innerWidth+1') and not errors,errors
                metrics['actual_mobile_browser']={'layers':[layer,layer2],'same_native_sha256':True,'folder_and_search_preserved':True};browser.close()
        # The same explicitly selected vector sublayers are independently
        # reusable; not raster, not promoted to full source geometry.
        inspect=lambda path:'/api/store/mbtiles/inspect?'+urlencode({'path':path})
        vector_path='store:raster/vector.mbtiles'
        info=s.json(inspect(vector_path))
        assert info['kind']=='vector' and [l['id'] for l in info['layers']]==['selected','ignored'],info
        assert info['layers'][0]['fields']=={'kind':'String','rank':'Number','secret':'String'} and info['layers'][0]['min_zoom']==info['layers'][0]['max_zoom']==2
        assert s.json(inspect('store:raster/flat-png.mbtiles'))['kind']=='raster'
        from urllib.request import Request,urlopen
        from urllib.error import HTTPError
        def forbidden_probe(method,headers,expected):
            try:
                with urlopen(Request(s.base+inspect(vector_path),method=method,headers=headers),timeout=10) as r:
                    raise AssertionError(('unexpected probe success',r.status))
            except HTTPError as e:assert e.code==expected,(e.code,expected)
        forbidden_probe('HEAD',{},405)
        forbidden_probe('GET',{'Origin':'https://example.invalid'},403)
        linked=files/'symlink.mbtiles';linked.symlink_to(vector)
        assert s.call(inspect('store:raster/symlink.mbtiles'))[0]>=400;linked.unlink()
        for path in ('store:raster/bad.mbtiles','store:raster/view.mbtiles','store:raster/../vector/invalid.mbtiles','/etc/passwd'):
            assert s.call(inspect(path))[0]>=400,path
        style={'fill':[0,1,0,1],'stroke':[0,0,1,1],'width':3,'point':[1,0,0,1],'radius':6,'generalize':False}
        vdraft={'title':'Shared vector sublayers','sources':[],'nodes':[]}
        for layer in ('selected','ignored'):
            vdraft['sources'].append({'kind':'asset','id':layer,'path':vector_path,'vector_layer':layer})
            vdraft['nodes'].append({'kind':'layer','id':layer,'source_id':layer,'title':layer,'style':style,'visible':True,'opacity':1.,'min_zoom':0,'max_zoom':22})
        vdraft['nodes'][0]['filter']={'op':'eq','column':'kind','value':'keep'}
        for name in ('v1','v2'):
            p='/api/projects/'+name;s.json(p,{'title':name,'clone_configured':False},'POST');s.json(p,vdraft,'PUT')
            m={l['id']:l for l in s.json(p+'/layers')}
            assert m['selected']['vector_tile_native_zoom']==[2,2] and m['selected']['min_zoom']==m['selected']['max_zoom']==2
            assert m['selected']['vector_tile_fields']==info['layers'][0]['fields'] and m['ignored']['vector_tile_layer']=='ignored'
            assert s.json(p+'/assets')['assets']==[]
        rendered={}
        for layer in ('selected','ignored'):
            path=xyz([layer],2,1,1)
            raw=s.get('/api/projects/v1'+path)[0]
            assert raw==s.get('/api/projects/v2'+path)[0] and rgba(raw).getbbox() is not None
            rendered[layer]=raw
        assert rendered['selected']!=rendered['ignored']
        # Independent previous decoder produces plain geometries, not the
        # shared archive's native-reader implementation; both must rasterize
        # exactly the same selected features and polygon hole.
        decoded=helper(vector,'tile',2,1,1);assert decoded.returncode==0,decoded.stderr
        oracle=json.loads(decoded.stdout);oracle['features']=[f for f in oracle['features'] if f['properties'].get('kind')=='keep']
        (store/'vector'/'oracle.geojson').write_text(json.dumps(oracle))
        odraft={'title':'Independent MVT decode oracle','sources':[{'kind':'asset','id':'oracle','path':'store:vector/oracle.geojson'}],
                'nodes':[{'kind':'layer','id':'oracle','source_id':'oracle','title':'Oracle','style':style,'visible':True,'opacity':1.,'min_zoom':2,'max_zoom':2}]}
        s.json('/api/projects/oracle',{'title':'Oracle','clone_configured':False},'POST');s.json('/api/projects/oracle',odraft,'PUT')
        assert rgba(s.get('/api/projects/oracle'+xyz(['oracle'],2,1,1))[0]).tobytes()==rgba(rendered['selected']).tobytes()

        # Change only a typed filter; other sublayer and other project retain
        # original bytes. An unknown sublayer or wrong field type is rejected.
        changed=json.loads(json.dumps(vdraft));changed['nodes'][0]['filter']={'op':'eq','column':'rank','value':1}
        s.json('/api/projects/v1',changed,'PUT')
        assert s.get('/api/projects/v1'+xyz(['selected'],2,1,1))[0]!=rendered['selected']
        assert s.get('/api/projects/v1'+xyz(['ignored'],2,1,1))[0]==rendered['ignored']
        assert s.get('/api/projects/v2'+xyz(['selected'],2,1,1))[0]==rendered['selected']
        for field,value in [('vector_layer','absent'),('path','store:raster/flat-png.mbtiles')]:
            invalid_draft=json.loads(json.dumps(vdraft));invalid_draft['sources'][0][field]=value
            assert s.call('/api/projects/v1',invalid_draft,'PUT')[0]>=400
        invalid_draft=json.loads(json.dumps(vdraft));invalid_draft['nodes'][0]['filter']={'op':'eq','column':'rank','value':'wrong type'}
        assert s.call('/api/projects/v1',invalid_draft,'PUT')[0]>=400
        assert s.json('/api/projects/v1')['active']['sources']==vdraft['sources']
        assert not list(projects.rglob('*.mbtiles'))
        metrics['vector_layers']={'native_zoom':[2,2],'two_projects':True,'sha256':{k:hashlib.sha256(v).hexdigest() for k,v in rendered.items()},'typed_filter_isolated':True,'independent_decoder_pixels_exact':True}
        if os.environ.get('RUSTMAP_BROWSE_BROWSER_DIST'):
            from playwright.sync_api import sync_playwright,expect
            s.json('/api/projects/vector-browser',{'title':'Vector archive UI','clone_configured':False},'POST')
            with sync_playwright() as pw:
                browser=pw.chromium.launch(executable_path=os.environ.get('CHROME_PATH','/usr/bin/chromium'),args=['--no-sandbox','--disable-dev-shm-usage','--disable-webgl','--disable-webgl2'])
                page=browser.new_page(viewport={'width':390,'height':844},color_scheme='dark');errors=[];page.on('pageerror',lambda error:errors.append(str(error)))
                page.goto(s.base+'/studio?project=vector-browser&lang=ru&workspace=data');e=page.get_by_role('region',name='Хранилище файлов')
                e.get_by_role('textbox',name='Поиск файлов').fill('vector.mbtiles');e.get_by_role('button',name='vector.mbtiles',exact=False).click()
                selector=e.get_by_label('Векторный слой архива');expect(selector).to_be_visible();selector.select_option('selected')
                page.screenshot(path=str(work/'shared-vector-390-selected.png'))
                e.get_by_role('button',name='Добавить в проект').click();page.wait_for_function("()=>document.body.textContent.includes('Изменения сохранены.')")
                expect(selector).to_be_visible();selector.select_option('ignored');expect(e.get_by_role('button',name='Добавить в проект')).to_be_enabled()
                e.get_by_role('button',name='Добавить в проект').click();page.wait_for_function("()=>document.body.textContent.includes('Изменения сохранены.')")
                expect(selector).to_be_visible();expect(e.get_by_role('button',name='Добавить в проект')).to_be_disabled()
                active=s.json('/api/projects/vector-browser')['active']
                assert [l['vector_layer'] for l in active['sources']]==['selected','ignored'] and all(l['path']==vector_path for l in active['sources'])
                assert all(n['min_zoom']==n['max_zoom']==2 for n in active['nodes']) and not errors
                assert page.evaluate('document.documentElement.scrollWidth <= innerWidth+1')
                page.screenshot(path=str(work/'shared-vector-390-linked.png'));browser.close()
        # Unsafe or vector SQLite archives never fall through to GDAL, and
        # project activation failure leaves the existing good revision active.
        for file in ('bad.mbtiles','vector.mbtiles','view.mbtiles'):
            bad=json.loads(json.dumps(draft));bad['sources'][0]['path']='store:raster/'+file
            assert s.call('/api/projects/a',bad,'PUT')[0]>=400,file
        assert s.json('/api/projects/a')['active']['sources']==draft['sources']
        # Upload the physical archive intact to the shared inbox and use it in
        # another project. The streamed original is content-addressed, not
        # rewritten to a smaller image archive.
        raw=(files/'normalized-webp.mbtiles').read_bytes();url='/api/store/files?'+urlencode({'name':'uploaded.mbtiles'})
        up=s.json(url,method='POST',raw=raw,content_type='application/octet-stream');assert up['kind']=='mbtiles' and up['ready'] and up['sha256']==hashlib.sha256(raw).hexdigest()
        assert s.json(url,method='POST',raw=raw,content_type='application/octet-stream')['created'] is False
        assert s.call(url,method='POST',raw=b'invalid SQLite',content_type='application/octet-stream')[0]==422
        assert (store/up['path'][6:]).read_bytes()==raw
        d=json.loads(json.dumps(draft));d['sources'][-1]['path']=up['path'];s.json('/api/projects/c',{'title':'Uploaded','clone_configured':False},'POST');s.json('/api/projects/c',d,'PUT')
        cmp=s.get('/api/projects/c'+xyz(['normalized-webp'],Z,X,Y))[0];assert hashlib.sha256(cmp).hexdigest()==metrics['normalized-webp']['sha256']
        # Physically sparse archive proves the Store path does not reject by
        # nominal total file bytes (the actual tiles are still a tiny fixture).
        big=files/'sparse.mbtiles';big.write_bytes((files/'flat-png.mbtiles').read_bytes())
        with big.open('r+b') as out:out.truncate(8*1024**3+4096)
        assert big.stat().st_size>8*1024**3
        d=json.loads(json.dumps(draft));d['sources'][0]['path']='store:raster/sparse.mbtiles';s.json('/api/projects/d',{'title':'Large logical archive','clone_configured':False},'POST');s.json('/api/projects/d',d,'PUT')
        sparse=s.get('/api/projects/d'+xyz(['flat-png'],Z,X,Y))[0];assert hashlib.sha256(sparse).hexdigest()==metrics['flat-png']['sha256']
        metrics['sparse_probe']={'logical_bytes':big.stat().st_size,'physical_bytes':big.stat().st_blocks*512,'read_subset_only':True};big.unlink()
        # Use a valid replacement with restored mtime to exercise ctime and
        # identity invalidation, including cached SQLite page reuse.
        path=files/'flat-png.mbtiles';before=path.stat();first=s.get('/api/projects/a'+xyz(['flat-png'],Z,X,Y))[0]
        with sqlite3.connect(path) as db:
            img=Image.new('RGBA',(256,256),(13,42,99,255));db.execute('UPDATE tiles SET tile_data=? WHERE zoom_level=2 AND tile_column=1 AND tile_row=2',(encode(img,'PNG'),))
        os.utime(path,ns=(before.st_atime_ns,before.st_mtime_ns))
        second=s.get('/api/projects/a'+xyz(['flat-png'],Z,X,Y))[0];assert second!=first and s.get('/api/projects/b'+xyz(['flat-png'],Z,X,Y))[0]==second
        assert rgba(second).getpixel((0,0))==(13,42,99,255)
        metrics['replacement_sha256']=hashlib.sha256(second).hexdigest()
        # Writer sidecar, even dangling, prevents rendering via any warmed cache.
        side=path.with_name(path.name+'-wal');side.symlink_to(files/'absent')
        assert s.call('/api/projects/a'+xyz(['flat-png'],Z,X,Y))[0]>=400
        side.unlink();assert s.get('/api/projects/a'+xyz(['flat-png'],Z,X,Y))[0]==second
        assert not list(projects.rglob('*.mbtiles')) and hashlib.sha256(vector.read_bytes()).hexdigest()==vector_sha
        for file in ('normalized-jpeg.mbtiles','normalized-webp.mbtiles'):
            assert hashlib.sha256((files/file).read_bytes()).hexdigest()==original[file]
    finally:s.close()
    s=launch('shared-archives-restart')
    try:
        assert s.get('/api/projects/a'+xyz(['flat-png'],Z,X,Y))[0]==second
        assert s.get('/api/projects/v2'+xyz(['selected'],2,1,1))[0]==rendered['selected']
        assert s.get('/api/projects/v2'+xyz(['ignored'],2,1,1))[0]==rendered['ignored']
    finally:s.close()
    print(json.dumps(metrics,indent=2));(work/'metrics.json').write_text(json.dumps(metrics,indent=2))

if __name__=='__main__':
    if len(sys.argv)>2:
        work=pathlib.Path(sys.argv[2]).resolve();work.mkdir(parents=True,exist_ok=True);run(pathlib.Path(sys.argv[1]).resolve(),work)
    else:
        with tempfile.TemporaryDirectory() as work:run(pathlib.Path(sys.argv[1]).resolve(),pathlib.Path(work))
