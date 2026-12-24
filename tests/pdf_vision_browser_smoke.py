"""Built React desktop/mobile fixture for PDF image-specific one-shot consent.
Usage: python3 tests/pdf_vision_browser_smoke.py WEB_DIST CHROME [OUTPUT_DIR]
All API responses and map PNGs are fixtures, no real provider or network.
"""
from pathlib import Path
from playwright.sync_api import sync_playwright
from PIL import Image
from io import BytesIO
from urllib.parse import urlparse
import base64, mimetypes, sys

dist = Path(sys.argv[1]).resolve()
chrome = str(Path(sys.argv[2]).resolve())
out = Path(sys.argv[3] if len(sys.argv)>3 else '/tmp/pdf-vision-browser-fixture')
out.mkdir(parents=True,exist_ok=True)
style={'fill':[.18,.55,.39,.85],'stroke':[.1,.27,.21,1],'width':1.6,'point':[.95,.58,.2,1],'radius':5,'generalize':True}
png=BytesIO();Image.new('RGB',(256,256),(179,215,164)).save(png,format='PNG');tile=png.getvalue()
image='data:image/png;base64,'+base64.b64encode(tile).decode()
with sync_playwright() as p:
 browser=p.chromium.launch(executable_path=chrome,args=['--no-sandbox','--disable-dev-shm-usage'])
 for name,w,h,vision in [('desktop',1440,900,True),('mobile',390,844,True),('disabled',1366,800,False)]:
  ctx=browser.new_context(viewport={'width':w,'height':h}); chat_posts=[]; pdf_posts=[]; errors=[]
  def route(r):
   path=urlparse(r.request.url).path
   if path=='/': r.fulfill(body=(dist/'index.html').read_text(),content_type='text/html')
   elif path.startswith('/assets/'):
    asset=dist/path.lstrip('/');r.fulfill(body=asset.read_bytes(),content_type=mimetypes.guess_type(str(asset))[0] or 'application/octet-stream')
   elif path=='/healthz':r.fulfill(json={'status':'ok','backend':'cpu','gpu_available':False,'view':{'lon':37.5,'lat':55.75,'zoom':11}})
   elif path=='/layers':r.fulfill(json=[{'id':'forest','title':'Лес','kind':'geojson','visible':True,'opacity':1,'min_zoom':0,'max_zoom':22,'style':style}])
   elif path=='/api/catalog':r.fulfill(json={'sources':[],'trees':[]})
   elif path=='/ai/settings':r.fulfill(json={'enabled':True,'feature_compiled':True,'configuration_allowed':False,'runtime_override':False,'key_set':True,'persistence':'memory','configured':{'router':'openai','model':'fixture-model','timeout_seconds':20,'max_tokens':1200,'format':'json_schema','rate_limit':6,'token_field':'max_completion_tokens'},'routers':['openai','openrouter'],'model_listing':False,'pdf_vision':vision})
   elif path=='/ai/reference/pdf':
    pdf_posts.append(r.request.post_data_buffer)
    r.fulfill(json={'pages':1,'extracted_pages':1,'text':'Forest style reference','text_truncated':False,'pages_truncated':False,'images':[{'page':1,'width':256,'height':256,'data_url':image}],'image_warning':False,'local_only':True,'sent_to_model':False,'vision_supported':vision})
   elif path=='/ai/chat':
    chat_posts.append(r.request.post_data_json)
    reply='Ответ '+str(len(chat_posts))+(' reference-derived-private' if chat_posts[-1].get('reference') or chat_posts[-1].get('visual_reference') else '')
    r.fulfill(json={'reply':reply,'proposals':[{'layer_id':'forest','style':style,'visible':True,'opacity':0.8}],'groups':[],'preview_only':True,'groups_review_only':True})
   elif path.startswith('/tiles/'):r.fulfill(body=tile,content_type='image/png')
   elif path=='/ai/style/status':r.fulfill(json={'enabled':True})
   else:r.fulfill(status=404,body='not found')
  ctx.route('http://map-assistant.test/**',route);page=ctx.new_page();page.on('pageerror',lambda e:errors.append(str(e)))
  page.goto('http://map-assistant.test/',wait_until='domcontentloaded')
  page.get_by_role('button',name='ИИ · оформление всей карты',exact=True).click()
  page.get_by_text('Провайдер и ключ',exact=True).click()
  page.get_by_text('ИИ включён · openai / fixture-model',exact=True).wait_for(timeout=15000)
  page.get_by_text('Дополнительно · референс PDF и выбранные слои',exact=True).click()
  page.get_by_text('PDF-референс · локальный разбор',exact=True).click()
  page.get_by_label('PDF референс').set_input_files({'name':'reference.pdf','mimeType':'application/pdf','buffer':b'%PDF-1.4 fixture only'})
  page.get_by_role('button',name='Разобрать PDF локально',exact=True).click()
  page.get_by_label('Извлечённый текст PDF',exact=True).wait_for()
  textConsent=page.get_by_role('checkbox',name='Передать извлечённый текст PDF при следующем запросе')
  visualConsent=page.get_by_role('checkbox',name='Передать показанные изображения страниц PDF при следующем запросе')
  assert not textConsent.is_checked() and not visualConsent.is_checked() and len(pdf_posts)==1 and not chat_posts
  assert visualConsent.is_enabled()==vision
  visualConsent.scroll_into_view_if_needed();page.screenshot(path=str(out/(name+'.png')))
  def send(msg):
   count=len(chat_posts)+1
   page.get_by_role('textbox',name='Сообщение',exact=True).fill(msg)
   page.get_by_role('button',name='Отправить ИИ (внешний запрос)',exact=True).click()
   page.wait_for_function("n=>document.querySelectorAll('.chat-turn.assistant').length===n",arg=count)
   assert not textConsent.is_checked() and not visualConsent.is_checked()
   return chat_posts[-1]
  req=send('Без референса');assert req['reference'] is None and req['visual_reference'] is None
  textConsent.check();req=send('Только текст');assert req['reference']=={'text':'Forest style reference','consent':True} and req['visual_reference'] is None
  if vision:
   visualConsent.check();req=send('Только картинка')
   assert req['reference'] is None and req['visual_reference']=={'consent':True,'expected_router':'openai','expected_model':'fixture-model','pages':[{'page':1,'data_url':image}]}
   assert all('reference-derived-private' not in x['text'] for x in req['history'])
   req=send('Без повторной передачи');assert req['reference'] is None and req['visual_reference'] is None
   assert all('reference-derived-private' not in x['text'] for x in req['history'])
   # A newly selected PDF resets both checkboxes immediately.
   textConsent.check();visualConsent.check()
   page.get_by_label('PDF референс').set_input_files({'name':'other.pdf','mimeType':'application/pdf','buffer':b'%PDF-1.4 fixture 2'})
   assert not chat_posts[-1]['visual_reference']
   page.get_by_role('button',name='Разобрать PDF локально',exact=True).click();page.get_by_label('Извлечённый текст PDF',exact=True).wait_for()
   assert not textConsent.is_checked() and not visualConsent.is_checked()
  assert not errors,errors
  assert page.evaluate('document.documentElement.scrollWidth<=document.documentElement.clientWidth+1')
  print(name,'passed; fixture API, independent consents, one-shot, local preview, history and disabled state')
  ctx.close()
 browser.close()
