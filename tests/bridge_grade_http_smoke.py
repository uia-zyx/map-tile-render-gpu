"""Actual native highway bridge class/approach continuity and explicitly
graded railway crossings. Synthetic fixture, not a reconstruction of user map.
Optional --legacy checks the reproducible previous defect against older binary.
"""
import io,json,math,os,pathlib,socket,subprocess,sys,tempfile,time,urllib.error,urllib.parse,urllib.request
from PIL import Image
binary=pathlib.Path(sys.argv[1]).resolve();legacy='--legacy' in sys.argv
out=next((pathlib.Path(a) for a in sys.argv[2:] if not a.startswith('--')),None)
if out:out.mkdir(parents=True,exist_ok=True)
Z=16;X=Y=32768;N=256*2**Z;O=20037508.342789244
def ll(x,y):
 return [(X*256+x)*360/N-180,math.degrees(math.atan(math.sinh(math.pi*(1-2*(Y*256+y)/N))))]
def feat(a,b,props):
 return {'type':'Feature','properties':props,'geometry':{'type':'LineString','coordinates':[ll(*a),ll(*b)]}}
green=(0,255,0,255);red=(255,0,0,255);black=(0,0,0,255)
base={'fill':[0,0,0,0],'point':[0,0,0,0],'radius':0,'generalize':False}
road={**base,'stroke':[0,1,0,1],'width':8,'casing':{'color':[0,0,0,1],'width':12},'road_attributes':True,'road_options':{'max_width_px':18,'width_from_tags':False,'arrows_min_zoom':None,'bridge_extra_px':2},'line_options':{'cap':'round','join':'round'}}
rail={**base,'stroke':[1,0,0,1],'width':4}
if not legacy:rail['line_grade']=True
approach=[feat((24,128),(96,128),{'category':'motorway','tags':{'highway':'motorway'}}),feat((160,128),(232,128),{'category':'motorway'})]
bridge=feat((96,128),(160,128),{'category':'bridge','tags':{'highway':'motorway','bridge':'yes','layer':'1'}})
road_ground=feat((24,128),(232,128),{'category':'motorway','tags':{'highway':'motorway'}})
def rail_feature(tags=None):
 return feat((128,24),(128,232),{'tags':{'railway':'rail',**(tags or {})}})
def rule(title,c,w,dash=None):
 return {'title':title,'stroke':c,'width':w,'fill':[0,0,0,0],'mode':'all','conditions':[{'input':{'kind':'field','field':'tags.railway'},'op':'eq','value':'rail'}],'min_zoom':0,'max_zoom':22,**({'dash':dash} if dash else {})}
pass_style={**base,'stroke':[0,0,0,0],'width':0,'symbol_passes':[rule('Rail casing',[0,0,1,1],8),rule('Rail inside',[1,0,0,1],4)]}
if not legacy:pass_style['line_grade']=True
dash_style={**rail,'stroke':[1,0,0,1],'width':4,'casing':{'color':[0,0,1,1],'width':7},'line_options':{'cap':'butt','dash_pattern':{'segments':[7,3,2,3],'offset':1.5}}}
layers=[]
with tempfile.TemporaryDirectory() as work:
 root=pathlib.Path(work)
 def add(name,features,style):
  file=root/(name+'.geojson');file.write_text(json.dumps({'type':'FeatureCollection','features':features}))
  layers.append({'id':name,'title':name,'kind':'geojson','path':file.name,'style':style})
 add('road-all',[approach[0],bridge,approach[1]],road)
 add('road-approach',approach,road);add('road-bridge',[bridge],road);add('road-ground',[road_ground],road)
 add('rail-ground',[rail_feature()],rail)
 if not legacy:
  add('rail-bridge',[rail_feature({'bridge':'yes','layer':1})],rail)
  add('rail-tunnel',[rail_feature({'tunnel':'yes'})],rail)
  add('rail-explicit-ground',[rail_feature({'bridge':'yes','layer':'0'})],rail)
  add('rail-contradiction',[rail_feature({'bridge':'yes','tunnel':'yes'})],rail)
  add('rail-pass',[rail_feature({'bridge':'yes'})],pass_style)
  add('rail-pass-ground',[rail_feature()],pass_style)
  add('rail-pass-reference',[rail_feature()],{k:v for k,v in pass_style.items() if k!='line_grade'})
  add('rail-dash',[rail_feature()],dash_style)
  add('rail-dash-reference',[rail_feature()],{k:v for k,v in dash_style.items() if k!='line_grade'})
  expr={**rail,'expressions':{'stroke':{'op':'match','input':{'kind':'field','field':'tags.railway'},'branches':[{'key':'rail','value':[1,.5,0,1]}],'fallback':[1,0,1,1]},'width':{'op':'step','input':{'kind':'zoom'},'stops':[{'at':15,'value':5},{'at':17,'value':7}],'fallback':2}}}
  add('rail-expr',[rail_feature()],expr)
  add('rail-expr-reference',[rail_feature()],{k:v for k,v in expr.items() if k!='line_grade'})
  add('rail-plain-reference',[rail_feature()],{k:v for k,v in rail.items() if k!='line_grade'})
  # Combined curve + grade oracle: one bent real renderer line, same
  # motorway tag and bridge grade, with the text offset off the road so
  # the crossing pixel still tests topology independently of glyph ink.
  bend={'type':'Feature','properties':{'category':'bridge','name':'Мостовая','tags':{'highway':'motorway','bridge':'yes','layer':'1'}},
        'geometry':{'type':'LineString','coordinates':[ll(x,y) for x,y in [(20,100),(70,105),(98,114),(128,128),(155,142),(190,150),(236,150)]]}}
  label={'field':'name','size':14,'color':[0,0,1,1],'halo':[1,1,1,1],'halo_width':1,'placement':'line','repeat_distance':0,'min_zoom':0,'max_zoom':22,'offset_px':[0,-19]}
  add('curved-bridge',[bend],{**road,'label':{**label,'line_layout':'follow_curve','max_turn_deg':35}})
  add('tangent-bridge',[bend],{**road,'label':label})
  add('unlabeled-bend-bridge',[bend],road)

 (root/'config.json').write_text(json.dumps({'renderer':'cpu','layers':layers}))
 with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
 env={k:v for k,v in os.environ.items() if not k.startswith('MAP_')}
 env.update(MAP_CONFIG=str(root/'config.json'),MAP_RENDERER='cpu',MAP_BIND=f'127.0.0.1:{port}',MAP_PROJECTS_DIR=str(root/'projects'),MAP_PATTERNS_DIR=str(root/'patterns'),MAP_MVT_ENABLE='1')
 baseurl=f'http://127.0.0.1:{port}';p=f'/composite/{Z}/{X}/{Y}.png'
 def call(path,method='GET',body=None):
  req=urllib.request.Request(baseurl+path,method=method,data=json.dumps(body).encode() if body is not None else None,headers={'Content-Type':'application/json'})
  try:
   with urllib.request.urlopen(req,timeout=65) as r:return r.status,r.read()
  except urllib.error.HTTPError as e:return e.code,e.read()
 def ok(path,method='GET',body=None):
  code,raw=call(path,method,body);assert code==200,(path,code,raw[:300]);return raw
 def png(raw):return Image.open(io.BytesIO(raw)).convert('RGBA')
 def comp(ids,scope=''):
  return png(ok(scope+p+'?'+urllib.parse.urlencode({'layers':','.join(ids),'renderer':'cpu'})))
 def save(img,name):
  if out:img.save(out/(name+'.png'))
 def same(a,b):assert a.tobytes()==b.tobytes(),'pixel parity failed'
 def exact_cross(img,color):assert img.getpixel((128,128))==color,img.getpixel((128,128))
 with (root/'server.log').open('wb') as log:
  proc=subprocess.Popen([str(binary)],cwd=root,env=env,stdout=log,stderr=subprocess.STDOUT)
  try:
   for _ in range(150):
    try:
     if call('/healthz')[0]==200:break
    except OSError:pass
    assert proc.poll() is None,'renderer exited';time.sleep(.1)
   else:raise AssertionError('renderer readiness')
   highway=comp(['road-all']);cross=comp(['road-all','rail-ground'])
   save(highway,'bridge-road-legacy' if legacy else 'bridge-road-fixed');save(cross,'road-over-rail-legacy' if legacy else 'road-over-rail-fixed')
   seams=[x for x in range(32,224) if highway.getpixel((x,128))!=green]
   widths=[highway.getpixel((80,123)),highway.getpixel((128,123)),highway.getpixel((176,123))]
   if legacy:
    assert widths[0]==green and widths[1]!=green and widths[2]==green,widths
    assert seams,'legacy transverse seam not reproduced'
    exact_cross(cross,red)
    print('LEGACY BRIDGE DEFECT reproduced: bridge narrower than approaches, seam pixels',seams,'rail overpaints road bridge',widths)
   else:
    assert widths==[green,green,green],widths
    assert not seams,seams
    # Inheritance works even when the bridge is a separate line source with
    # the same class appearance; no standalone bridge repaint is required.
    same(highway,comp(['road-approach','road-bridge']))
    exact_cross(cross,green)
    exact_cross(comp(['rail-bridge','road-ground']),red)
    exact_cross(comp(['road-ground','rail-tunnel']),green)
    exact_cross(comp(['rail-ground','road-ground']),green)
    exact_cross(comp(['road-ground','rail-ground']),red)
    exact_cross(comp(['rail-explicit-ground','road-ground']),green)
    exact_cross(comp(['rail-contradiction','road-ground']),green)
    exact_cross(comp(['rail-pass','road-ground']),red)
    same(comp(['rail-pass-ground']),comp(['rail-pass-reference']))
    same(comp(['rail-dash']),comp(['rail-dash-reference']))
    same(comp(['rail-expr']),comp(['rail-expr-reference']))
    meta={l['id']:l for l in json.loads(ok('/layers'))};assert not meta['rail-ground']['mvt_eligible'] and meta['rail-plain-reference']['mvt_eligible']
    assert json.loads(ok('/healthz'))['style_features']['line_grade']
    # Explicitly link authored separate approach and bridge leaves to the
    # SAME existing project style definition. This is safe even if a custom
    # bridge layer formerly had no style; no heuristic selects another layer.
    scope='/api/projects/bridge-link';ok(scope,'POST',{'title':'Bridge linked appearance','clone_configured':True})
    draft=json.loads(ok(scope))['active'];nodes={n['id']:n for n in draft['nodes']}
    shared=nodes['road-approach']['style'];draft['style_library']=[{'id':'highway-common','title':'Highway appearance','style':shared}]
    for name in ['road-approach','road-bridge']:
     nodes[name]['style_ref']='highway-common';nodes[name]['style']=shared
    ok(scope,'PUT',draft);same(highway,comp(['road-approach','road-bridge'],scope))
    saved=json.loads(ok(scope))['active'];assert {n['style_ref'] for n in saved['nodes'] if n['id'] in ['road-approach','road-bridge']}=={'highway-common'}
    # Native WMS same tile/scale and ordered grade grouping in both modes.
    span=2*O/2**Z;bbox=f'{-O+X*span},{O-(Y+1)*span},{-O+(X+1)*span},{O-Y*span}'
    q=dict(SERVICE='WMS',VERSION='1.1.1',REQUEST='GetMap',SRS='EPSG:3857',BBOX=bbox,WIDTH=256,HEIGHT=256,LAYERS='road-all,rail-ground',STYLES='',FORMAT='image/png',TRANSPARENT='TRUE',renderer='cpu')
    for params in [{**q,'DECLUTTER':'shared'},q]:
     actual=png(ok('/wms?'+urllib.parse.urlencode(params)));exact_cross(actual,green)
    save(comp(['rail-bridge','road-ground']),'rail-over-road-fixed')
    assert json.loads(ok('/healthz'))['style_features']['curved_labels']
    curved=comp(['curved-bridge','rail-ground']);tangent=comp(['tangent-bridge','rail-ground']);unlabeled=comp(['unlabeled-bend-bridge','rail-ground'])
    assert curved.tobytes()!=tangent.tobytes() and curved.tobytes()!=unlabeled.tobytes()
    for img in (curved,tangent,unlabeled):exact_cross(img,green)
    same(curved,png(ok('/wms?'+urllib.parse.urlencode({**q,'LAYERS':'curved-bridge,rail-ground','DECLUTTER':'shared'}))))
    save(curved,'bridge-curved-road-label');save(tangent,'bridge-tangent-road-label');save(unlabeled,'bridge-no-road-label')
    print('COMBINED BRIDGE LABEL PASS: typed curve paint, real grade-crossing pixel preserved, WMS/XYZ exact and curve differs from tangent/no-label')
    print('BRIDGE GRADE PASS: real highway class same width; zero transverse seam; separate linked bridge source; road above rail / rail above road; true same-level authored order; numeric/explicit/contradictory grades; rail symbol pass + dash + expression parity, MVT fallback; native WMS')
  except BaseException:
   log.flush();print((root/'server.log').read_text(errors='replace')[-4000:],file=sys.stderr);raise
  finally:proc.terminate();proc.wait(timeout=10)
