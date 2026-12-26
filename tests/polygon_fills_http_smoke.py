"""Native scoped polygon fills: ordered components, projected phase, holes, WMS, restart."""
import copy,io,json,sys,tempfile,subprocess,urllib.parse
from pathlib import Path
from PIL import Image
from style_expressions_http_smoke import ok,request,rgba,same,ll,feature,O
from symbol_passes_http_smoke import renderer
ROOT=Path(__file__).resolve().parents[1]
OUT=Path(sys.argv[2]).resolve() if len(sys.argv)>2 else None
P='/api/projects/polygonfills'
BASE=dict(fill=[0,0,0,0],stroke=[0,0,0,0],point=[0,0,0,0],width=0,radius=0,generalize=False)
def fixture(root):
    coords=[[ll(180,40),ll(380,40),ll(380,200),ll(180,200),ll(180,40)],[ll(240,100),ll(240,140),ll(280,140),ll(280,100),ll(240,100)]]
    (root/'areas.geojson').write_text(json.dumps({'type':'FeatureCollection','features':[feature({},'Polygon',coords)]}))
    lon,lat=ll(205,110)
    (root/'config.json').write_text(json.dumps(dict(renderer='cpu',view=dict(lon=lon,lat=lat,zoom=2),layers=[dict(id='areas',title='Surfaces',kind='geojson',path='areas.geojson',style=BASE,visible=True)])))
def active(b):return json.loads(ok(b,P))
def image(b,x):return rgba(ok(b,f'{P}/tiles/areas/2/{x}/2.png?renderer=cpu'))
def main(root):
    fixture(root)
    with renderer(root) as b:
        assert json.loads(ok(b,'/healthz'))['style_features']['polygon_fills']
        ok(b,P,'POST',dict(title='Native polygon fill fixture',clone_configured=True))
        draft=active(b)['active']
        fills=[dict(kind='linear',start=[1,0,0,1],end=[0,0,1,1],angle=0,length_px=256),dict(kind='solid',color=[0,1,0,.25])]
        draft['nodes'][0]['style']={**BASE,'polygon_fills':fills}
        ok(b,P,'PUT',draft)
        good=active(b)
        meta=json.loads(ok(b,P+'/layers'))[0]
        assert meta['style']['polygon_fills']==fills and not meta['mvt_eligible'] and not meta['queryable']
        l,r=image(b,2),image(b,3)
        assert l.getpixel((250,120))[3]==0 and r.getpixel((10,120))[3]==0
        a,c=l.getpixel((190,80)),l.getpixel((230,80))
        assert a[3]==c[3]==255 and abs(a[1]-64)<=1 and a[0]>c[0]+15 and c[2]>a[2]+15,(a,c)
        comp=P+'/composite/2/2/2.png?'+urllib.parse.urlencode(dict(layers='areas',priorities='0',buffer=0,renderer='cpu'))
        baseline=ok(b,comp)
        same(l,rgba(baseline))
        span=2*O/4;bbox=[0,-span,span,0]
        wms=P+'/wms?'+urllib.parse.urlencode(dict(SERVICE='WMS',VERSION='1.1.1',REQUEST='GetMap',SRS='EPSG:3857',BBOX=','.join(map(str,bbox)),WIDTH=256,HEIGHT=256,LAYERS='areas',STYLES='',FORMAT='image/png',TRANSPARENT='TRUE',DECLUTTER='shared',BUFFER=0,PRIORITIES='0',renderer='cpu'))
        same(rgba(baseline),rgba(ok(b,wms)))
        metaurl=P+'/metatiles/2/2/2.png?'+urllib.parse.urlencode(dict(layers='areas',priorities='0',buffer=0,renderer='cpu',span=2))
        wide=Image.open(io.BytesIO(ok(b,metaurl))).convert('RGBA')
        assert wide.size==(512,512)
        for y in (50,80,120,190,240):
            for x in (185,190,230,250,255,256,266,280,300,370,400):
                assert wide.getpixel((x,y))==(l.getpixel((x,y)) if x<256 else r.getpixel((x-256,y))),(x,y)
        for invalid in [[],fills*3,[{**fills[0],'length_px':32}],[{**fills[1],'color':[1,1,1,2]}]]:
            bad=copy.deepcopy(good['active']);bad['nodes'][0]['style']['polygon_fills']=invalid
            status,err=request(b,P,'PUT',bad);assert status in (400,422),(status,err[:200])
        assert active(b)==good
        if OUT:
            OUT.mkdir(parents=True,exist_ok=True)
            wide.save(OUT/'polygon-gradient-fill-stack.png')
            ok(b,'/api/projects/browserfills','POST',dict(title='Studio polygon fills',clone_configured=True))
            subprocess.run(['node',str(ROOT/'tests/polygon_fills_browser_smoke.mjs'),b,str(OUT)],check=True,timeout=140)
    with renderer(root) as b:
        assert active(b)==good and ok(b,comp)==baseline
    print('POLYGON FILLS HTTP PASS: ordered alpha gradient components, polygon hole, seam/metatile samples, WMS parity, validation and restart.')
if __name__=='__main__':
    with tempfile.TemporaryDirectory(prefix='polygon-fills-') as d:main(Path(d))
