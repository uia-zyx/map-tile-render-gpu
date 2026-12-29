"""Actual native ready raster MBTiles: flat and normalized read-only physical
schemas, exact source XYZ/TMS bytes, independent Pillow decode, compositing,
native-size metadata, 512 reduction, coverage, revision and no source mutation.
No PostgreSQL, GDAL, or network source is configured."""
import hashlib,io,json,os,pathlib,sqlite3,sys,tempfile
from PIL import Image,ImageChops
from metatile_http_smoke import Native,xyz,wms,meta
Z,X,Y=2,1,1
B=(-90,-66.5,90,66.5)

def encode(im,fmt):
 b=io.BytesIO()
 kwargs={'lossless':True,'exact':True} if fmt=='WEBP' else {}
 if fmt=='JPEG':im=im.convert('RGB');kwargs={'quality':95,'subsampling':0}
 im.save(b,format=fmt,**kwargs)
 return b.getvalue()

def source_image(size,fmt,empty=False):
 im=Image.new('RGBA',(size,size),(0,0,0,0) if empty else (40,80,120,255))
 if not empty:
  im.paste((180,100,20,255 if fmt=='JPEG' else 128),(size//2,0,size,size//2))
  im.paste((10,20,30,255) if fmt=='JPEG' else (0,0,0,0),(0,size//2,size//2,size))
  im.paste((220,35,90,255),(size//2,size//2,size,size))
 return im

def archive(path,fmt,size,normalized,scheme):
 with sqlite3.connect(path) as db:
  db.execute('CREATE TABLE metadata(name TEXT PRIMARY KEY,value TEXT)')
  if normalized:
   db.executescript('CREATE TABLE map(zoom_level INTEGER,tile_column INTEGER,tile_row INTEGER,tile_id TEXT,PRIMARY KEY(zoom_level,tile_column,tile_row));CREATE TABLE images(tile_id TEXT PRIMARY KEY,tile_data BLOB);CREATE VIEW tiles AS SELECT 99 zoom_level,99 tile_column,99 tile_row,x\'00\' tile_data;')
  else:db.execute('CREATE TABLE tiles(zoom_level INTEGER,tile_column INTEGER,tile_row INTEGER,tile_data BLOB,PRIMARY KEY(zoom_level,tile_column,tile_row))')
  db.executemany('INSERT INTO metadata VALUES(?,?)',[('name',path.stem),('format',fmt.lower() if fmt!='JPEG' else 'jpg'),('scheme',scheme),('bounds',','.join(map(str,B))),('tile_size',str(size))])
  first=encode(source_image(size,fmt),fmt);empty=encode(source_image(size,fmt,True),fmt)
  bad=encode(source_image(256 if size==512 else 512,fmt),fmt)
  def add(x,y,data):
   row=y if scheme=='xyz' else (1<<Z)-1-y
   if normalized:
    ident=hashlib.sha256(data).hexdigest();db.execute('INSERT OR IGNORE INTO images VALUES(?,?)',(ident,data));db.execute('INSERT INTO map VALUES(?,?,?,?)',(Z,x,row,ident))
   else:db.execute('INSERT INTO tiles VALUES(?,?,?,?)',(Z,x,row,data))
  add(1,1,first);add(2,1,empty);add(2,2,bad)
 return Image.open(io.BytesIO(first)).convert('RGBA')

def rgba(data):return Image.open(io.BytesIO(data)).convert('RGBA')
def close_pixels(actual,want,tol=0):
 assert actual.size==want.size,(actual.size,want.size)
 # The fixture uses zero RGB behind transparent pixels, which makes the
 # native source and independently composited RGBA comparisons exact.
 assert actual.getchannel('A').tobytes()==want.getchannel('A').tobytes()
 dif=ImageChops.difference(actual,want)
 extrema=dif.getextrema()
 if tol==0:assert max(x[1] for x in extrema)<=0,extrema
 else:assert max(x[1] for x in extrema)<=tol,extrema

def reduced(im):
 if im.width==256:return im
 out=Image.new('RGBA',(256,256))
 for y in range(256):
  for x in range(256):
   pixels=[im.getpixel((x*2+i,y*2+j)) for j in (0,1) for i in (0,1)];a=sum(p[3] for p in pixels)
   out.putpixel((x,y),tuple((sum(p[k]*p[3] for p in pixels)+a//2)//a if a else 0 for k in range(3))+((a+2)//4,))
 return out

def run(binary,work):
 d=work/'external';d.mkdir()
 fixtures=[('flat-png','PNG',256,False,'tms'),('normalized-jpeg','JPEG',256,True,'tms'),('normalized-webp','WEBP',512,True,'xyz')]
 source={name:archive(d/(name+'.mbtiles'),fmt,size,norm,scheme) for name,fmt,size,norm,scheme in fixtures}
 original={p:hashlib.sha256(p.read_bytes()).digest() for p in d.glob('*.mbtiles')}
 # invalid candidate and symlinked external archive must not become aliases.
 (d/'bad.mbtiles').write_bytes(b'bad')
 archive(d/'oversize-png.mbtiles','PNG',1024,False,'tms')
 animated=d/'animated-webp.mbtiles';archive(animated,'WEBP',256,False,'tms')
 b=io.BytesIO();source_image(256,'WEBP').save(b,format='WEBP',save_all=True,append_images=[source_image(256,'WEBP',True)],duration=100,loop=0,lossless=True)
 with sqlite3.connect(animated) as db:db.execute('UPDATE tiles SET tile_data=? WHERE tile_column=1 AND tile_row=2',(b.getvalue(),))
 (work/'config.json').write_text(json.dumps({'renderer':'cpu','layers':[]}))
 env={'MAP_EXTERNAL_MBTILES_DIR':str(d),'MAP_PROJECT_EDITABLE_SOURCE_ZOOM':'1','MAP_MVT_ENABLE':'1'}
 traces=[]
 def launch(name):
  exe=binary
  if os.getenv('RUSTMAP_MBTILES_TRACE')=='1':
   from aggregate_mvt_http_smoke import trace_wrapper
   exe,trace=trace_wrapper(binary,work,name);traces.append(trace)
  return Native(exe,work,work/(name+'.log'),work/'projects',env)
 def catalogue(server):
  root=server.json('/layers');assert len(root)==3,root
  assert all(l['external_mbtiles'] and l['kind']=='raster' and not l['visible'] and not l['aggregate_mvt_eligible'] for l in root),root
  return {l['title']:l for l in root}
 s=launch('mounted-raster')
 p='/api/projects/ready-raster';native=[];draft=None
 try:
  aliases=catalogue(s);s.json(p,{'title':'Ready raster','clone_configured':True},'POST')
  assert s.json(p)['active']['nodes']==[]
  draft={'title':'Ready raster','sources':[],'nodes':[]}
  for name,fmt,size,norm,scheme in fixtures:
   l=aliases[name];assert l['raster_tile_native_size']==size and l['raster_tile_native_zoom']==[2,2] and l['raster_tile_bounds']==list(B)
   draft['sources'].append({'kind':'configured','id':name,'layer_id':l['id']})
   draft['nodes'].append({'kind':'layer','id':name,'title':name,'source_id':name,'visible':True,'opacity':1,'min_zoom':2,'max_zoom':2,'style':{}})
  s.json(p,draft,'PUT')
  for name,fmt,size,norm,scheme in fixtures:
   rawpath=p+f'/raster-mbtiles/{name}/{Z}/{X}/{Y}.png'
   tilepath=p+f'/tiles/{name}/{Z}/{X}/{Y}.png'
   composite=p+xyz([name],Z,X,Y)
   tj=s.json(p+'/raster-mbtiles-tilejson/'+name)
   assert tj['tileSize']==size and tj['format']=='png' and tj['scheme']=='xyz' and tj['minzoom']==tj['maxzoom']==2 and tj['bounds']==list(B)
   assert tj['tiles']==[s.base+p+f'/raster-mbtiles/{name}/{{z}}/{{x}}/{{y}}.png']
   code,h,body,_=s.call(rawpath);assert code==200 and h['x-map-source-coverage']=='stored'
   close_pixels(rgba(body),source[name],2 if fmt=='JPEG' else 0)
   expected=reduced(source[name]);rendered=rgba(s.get(tilepath)[0]);close_pixels(rendered,expected,2 if fmt=='JPEG' else 0)
   png=s.get(composite,'MISS')[0];assert s.get(composite,'HIT')[0]==png
   close_pixels(rgba(png),expected,2 if fmt=='JPEG' else 0)
   # Real expanded viewport copies the exact native tile into its proper
   # corner, not a resampled GDAL view. Adjacent missing tiles transparent.
   expanded=rgba(s.get(p+meta([name],Z,0,0))[0]);assert expanded.size==(512,512)
   close_pixels(expanded.crop((256,256,512,512)),expected,2 if fmt=='JPEG' else 0)
   assert expanded.crop((0,0,256,256)).getchannel('A').getextrema()==(0,0)
   close_pixels(rgba(s.get(p+wms([name],Z,X,Y))[0]),expected,2 if fmt=='JPEG' else 0)
   for xx,yy,expected_coverage in [(2,1,'stored' if fmt=='JPEG' else 'stored-transparent'),(1,2,'missing'),(3,3,'uncovered')]:
    code,h,body,_=s.call(p+f'/raster-mbtiles/{name}/{Z}/{xx}/{yy}.png');assert h['x-map-source-coverage']==expected_coverage,(name,code,h)
    assert code==(200 if expected_coverage.startswith('stored') else 404)
    if expected_coverage=='stored-transparent':assert rgba(body).getchannel('A').getextrema()==(0,0)
   assert s.call(p+f'/raster-mbtiles/{name}/3/2/2.png')[0]==404
   assert s.call(p+f'/raster-mbtiles/{name}/{Z}/2/2.png')[0]>=400,'mismatched image dimensions must fail'
   native.append((name,png,rawpath,tilepath,composite))
   print('MOUNTED_RASTER_FORMAT_PASS',name,fmt,size,scheme,'normalized' if norm else 'flat',flush=True)
  # Project-level RGB reorder and opacity apply without source conversion.
  draft['nodes'][0]['raster_display']={'bands':[3,2,1],'black':0,'white':255,'gamma':1}
  draft['nodes'][0]['opacity']=.5;s.json(p,draft,'PUT')
  code,h,body,_=s.call(native[0][2]);assert code==200 and rgba(body).getpixel((10,10))==(120,80,40,255)
  px=rgba(s.get(native[0][4])[0]).getpixel((10,10));assert abs(px[3]-128)<=1 and px[:3]==(120,80,40),px
  draft['nodes'][0]['raster_display']={'bands':[4,2,1]};assert s.call(p,draft,'PUT')[0]>=400
  del draft['nodes'][0]['raster_display'];draft['nodes'][0]['opacity']=1;s.json(p,draft,'PUT')
  # A warmed native source cannot return old data after file revision changes.
  for name,png,rawpath,tilepath,composite in native:
   assert s.get(composite,'MISS')[0]==png and s.get(composite,'HIT')[0]==png
   assert s.get(tilepath)[0]
   path=d/(name+'.mbtiles');stat=path.stat();os.utime(path,ns=(stat.st_atime_ns,stat.st_mtime_ns+2_000_000_000))
   for endpoint in [rawpath,tilepath,composite,p+'/raster-mbtiles-tilejson/'+name]:
    assert s.call(endpoint)[0]>=400,endpoint
 finally:s.close()
 s=launch('mounted-raster-restart')
 try:
  assert {k:v['id'] for k,v in catalogue(s).items()}=={k:v['id'] for k,v in aliases.items()}
  for name,png,*_,composite in native:assert s.get(composite)[0]==png
 finally:s.close()
 for path,digest in original.items():
  assert hashlib.sha256(path.read_bytes()).digest()==digest
  assert not any(pathlib.Path(str(path)+suffix).exists() for suffix in ('-wal','-shm','-journal'))
 for trace in traces:
  from aggregate_mvt_http_smoke import assert_no_child
  assert_no_child(binary,trace)
 print('MOUNTED_RASTER_MBTILES_PASS native PNG/JPEG/WebP, 256/512, TMS/XYZ, read-only normalized views ignored, RGB/opacity, source coverage, expanded/native/WMS, revision, stable restart and unchanged archive bytes',flush=True)
if __name__=='__main__':
 with tempfile.TemporaryDirectory() as work:run(pathlib.Path(sys.argv[1]).resolve(),pathlib.Path(work))
