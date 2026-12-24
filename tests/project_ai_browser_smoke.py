"""Built React desktop/mobile, mocked bounded server APIs (no external AI)."""
from pathlib import Path
from playwright.sync_api import sync_playwright
from PIL import Image
from io import BytesIO
from urllib.parse import urlparse
import copy,mimetypes,sys
root=Path(sys.argv[1]).resolve();chrome=str(Path(sys.argv[2]).resolve());out=Path(sys.argv[3]).resolve();out.mkdir(parents=True,exist_ok=True)
style={'fill':[.18,.55,.39,.85],'stroke':[.1,.27,.21,1],'point':[.95,.58,.2,1],'width':1.6,'radius':5,'generalize':True,'point_outline':{'color':[1,1,1,1],'width':1}}
basic={k:style[k] for k in ('fill','stroke','point','width','radius','generalize')};candidate={**basic,'width':2.8,'stroke':[.15,.22,.11,1]}
ids=['layer-'+str(i) for i in range(10)];draft0={'title':'Полный проект','view':{'lon':0,'lat':0,'zoom':2},'sources':[{'id':'one-src','kind':'configured','layer_id':'original'}],'nodes':[{'kind':'layer','id':id,'source_id':'one-src','title':'Слой '+str(i),'style':style,'visible':True,'opacity':1,'min_zoom':0,'max_zoom':20} for i,id in enumerate(ids)]}
buf=BytesIO();Image.new('RGBA',(256,256),(30,70,100,255)).save(buf,format='PNG');png=buf.getvalue()
with sync_playwright() as p:
 browser=p.chromium.launch(executable_path=chrome,args=['--no-sandbox','--disable-dev-shm-usage'])
 for name,w,h in [('desktop',1440,900),('mobile',390,844)]:
  ctx=browser.new_context(viewport={'width':w,'height':h});draft=copy.deepcopy(draft0);posts=[];puts=[];composed=[];individual=[];errors=[];failed=[False]
  def route(r):
   path=urlparse(r.request.url).path;method=r.request.method
   if path=='/':r.fulfill(body=(root/'index.html').read_text(),content_type='text/html')
   elif path.startswith('/assets/'):
    asset=root/path.lstrip('/');r.fulfill(body=asset.read_bytes(),content_type=mimetypes.guess_type(str(asset))[0] or 'application/octet-stream')
   elif path=='/api/projects':r.fulfill(json={'enabled':True,'projects':[{'id':'p','title':draft['title']}]})
   elif path=='/api/projects/p':
    if method=='PUT':
     puts.append(r.request.post_data_json);draft.clear();draft.update(puts[-1]);r.fulfill(json={'id':'p','applied':True,'active':draft})
    else:r.fulfill(json={'id':'p','applied':True,'active':draft})
   elif path=='/api/projects/p/healthz':r.fulfill(json={'status':'ok','backend':'cpu','gpu_available':False,'view':draft['view'],'style_features':{'labels':True,'shared_overlap':True,'max_shared_layers':32,'composite_preview':True,'max_composite_layers':128}})
   elif path=='/api/projects/p/layers':r.fulfill(json=[{**{k:n[k] for k in ('id','title','style','visible','opacity','min_zoom','max_zoom')},'kind':'geojson'} for n in draft['nodes']])
   elif path=='/ai/settings':r.fulfill(json={'enabled':True,'feature_compiled':True,'configuration_allowed':False,'runtime_override':False,'key_set':True,'persistence':'memory','configured':{'router':'openai','model':'fixture-model','timeout_seconds':20,'max_tokens':1200,'format':'json_schema','rate_limit':6,'token_field':'max_completion_tokens'},'routers':['openai','openrouter'],'model_listing':False,'pdf_vision':False})
   elif path=='/ai/agent/status':r.fulfill(json={'enabled':True,'models':[],'router':'openai','sample_columns':[]})
   elif path=='/api/projects/p/ai/project-style':
    b=r.request.post_data_json;posts.append(b);batch=b['batch'];cover=ids[batch*8:(batch+1)*8]
    if failed[0] and batch==1:r.fulfill(status=502,json={'error':'incomplete proposal'});return
    r.fulfill(json={'reply':'Предложение '+str(batch+1),'proposals':[{'layer_id':cover[0],'style':{**candidate,'width':2.8 if len(posts)<=2 else 3.2},'visible':None,'opacity':.8}],'coverage':cover,'snapshot':'a'*64,'batch_count':2,'preview_only':True,'database_metadata':[]})
   elif '/composite/' in path:
    composed.append((method,r.request.post_data_json if method=='POST' else None));r.fulfill(body=png,content_type='image/png')
   elif '/tiles/' in path:individual.append(path);r.fulfill(body=png,content_type='image/png')
   else:r.fulfill(status=404,body='not found')
  ctx.route('http://project-style.test/**',route);page=ctx.new_page();page.on('pageerror',lambda e:errors.append(str(e)));page.goto('http://project-style.test/?project=p',wait_until='domcontentloaded')
  page.get_by_role('button',name='ИИ · оформление всей карты').click();dialog=page.get_by_role('dialog',name='ИИ · оформление проекта');dialog.wait_for();panel=dialog.get_by_role('region',name='Оформление проекта ИИ');panel.wait_for()
  generate=panel.get_by_role('button',name='Сформировать стиль проекта');prompt=panel.get_by_role('textbox',name='Задание для всей карты');consent=panel.get_by_role('checkbox',name='Разрешаю отправить текст',exact=False)
  prompt.fill('Единый стиль');assert not generate.is_enabled();consent.check();generate.click();panel.get_by_text('Проанализировано 10/10 слоёв',exact=False).wait_for(timeout=15000)
  assert len(posts)==2 and posts[0]['batch']==0 and posts[1]['batch']==1 and posts[1]['snapshot']=='a'*64 and all(b['layer_ids']==ids and b['consent'] for b in posts)
  assert not puts and not consent.is_checked()
  panel.get_by_role('button',name='Сохранить всё в проекте').scroll_into_view_if_needed();page.screenshot(path=str(out/(name+'-review.png')))
  assert page.evaluate('document.documentElement.scrollWidth <= document.documentElement.clientWidth+1');assert dialog.evaluate('e=>e.scrollWidth<=e.clientWidth+1')
  panel.get_by_role('button',name='Сохранить всё в проекте').click();panel.get_by_text('Сохранено в проекте.',exact=True).wait_for(timeout=15000)
  assert len(puts)==1 and puts[0]['sources']==draft0['sources'] and puts[0]['nodes'][0]['style']['point_outline']==style['point_outline']
  assert puts[0]['nodes'][0]['style']['width']==2.8 and puts[0]['nodes'][8]['style']['width']==2.8 and puts[0]['nodes'][1]['style']['width']==1.6
  prompt.fill('Продолжение общего стиля');consent.check();generate.click();panel.get_by_text('Проанализировано 10/10 слоёв',exact=False).wait_for(timeout=15000)
  panel.get_by_role('button',name='Применить всё к просмотру').click();panel.get_by_text('Применено к просмотру.',exact=False).wait_for(timeout=15000)
  for _ in range(50):
   if any(m=='POST' for m,_ in composed):break
   page.wait_for_timeout(200)
  assert len(puts)==1 and composed and any(m=='POST' for m,_ in composed) and not individual,(composed,individual)
  failed[0]=True;prompt.fill('Следующее уточнение');consent.check();generate.click();panel.get_by_role('alert').wait_for(timeout=15000)
  assert len(puts)==1 and not panel.get_by_role('button',name='Сохранить всё в проекте').count() and not errors,errors
  dialog.get_by_role('button',name='Закрыть ИИ').click();assert not dialog.count()
  print(name,'passed all-layer consent, 2 complete batches, single save, preserved advanced values, AI draft composed POST, no independent tiles, no partial apply, no page errors')
  ctx.close()
 browser.close()
