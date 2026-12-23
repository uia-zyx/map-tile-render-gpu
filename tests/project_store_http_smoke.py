"""Actual server restart persistence of project draft and validated style."""
import contextlib,json,os,pathlib,socket,subprocess,sys,tempfile,time,urllib.request,urllib.error
binary=pathlib.Path(sys.argv[1]).resolve();config=pathlib.Path(sys.argv[2]).resolve()
def port():
 with socket.socket() as sock:sock.bind(('127.0.0.1',0));return sock.getsockname()[1]
@contextlib.contextmanager
def renderer(projects):
 p=port();base=f'http://127.0.0.1:{p}';env=dict(os.environ,MAP_BIND=f'127.0.0.1:{p}',MAP_RENDERER='cpu',MAP_AI_ENABLE='0',MAP_CONFIG=str(config),MAP_PROJECTS_DIR=str(projects));proc=subprocess.Popen([str(binary)],cwd=config.parent,env=env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
 try:
  for _ in range(100):
   try:
    with urllib.request.urlopen(base+'/healthz',timeout=.5) as r:assert r.status==200
    break
   except OSError:time.sleep(.1)
  else:raise AssertionError('renderer readiness timeout')
  yield base
 finally:
  proc.terminate()
  try:proc.wait(timeout=5)
  except subprocess.TimeoutExpired:proc.kill();proc.wait()
def req(base,path,data=None):
 r=urllib.request.Request(base+path,data=json.dumps(data).encode() if data is not None else None,method='PUT' if data is not None else 'GET',headers={'Content-Type':'application/json'})
 try:
  with urllib.request.urlopen(r,timeout=10) as f:return f.status,json.load(f)
 except urllib.error.HTTPError as e:return e.code,json.loads(e.read())
with tempfile.TemporaryDirectory() as td:
 root=pathlib.Path(td)
 style={'title':'Fixture road','style':{'stroke':[1,.8,.4,1],'width':2,'casing':{'color':[.3,.2,.1,1],'width':4}}}
 draft={'title':'Fixture project','sources':[{'kind':'catalog','id':'roadsource','source_id':'example','table_id':'roads'}],'nodes':[{'kind':'layer','id':'roads','title':'Roads','source_id':'roadsource','style':style['style']}]}
 with renderer(root) as b:
  assert req(b,'/projects/status')[1]['enabled']
  assert req(b,'/projects/fixture/styles/road',style)[0] in (200,201)
  assert req(b,'/projects/fixture/draft',draft)[0] in (200,201)
  assert req(b,'/projects/fixture/styles/road',{'title':'Invalid','style':{'width':1000}})[0]>=400
 with renderer(root) as b:
  _,saved=req(b,'/projects/fixture/styles/road');assert saved['title']=='Fixture road' and saved['style']['casing']['width']==4,saved
  _,saved=req(b,'/projects/fixture');assert saved['draft']['title']=='Fixture project' and saved['applied'] is False,saved
  assert req(b,'/projects')[1]['projects'][0]['id']=='fixture'
print('Actual project draft/style persist across restart; invalid style did not overwrite and no live activation')
