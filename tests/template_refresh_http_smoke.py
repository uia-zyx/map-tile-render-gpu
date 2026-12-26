"""Real Studio: template preview/apply on a fixture with exact configured aliases."""
import json,sys,tempfile,subprocess
from pathlib import Path
from symbol_passes_http_smoke import renderer
from style_expressions_http_smoke import ok
ROOT=Path(__file__).resolve().parents[1]
OUT=Path(sys.argv[2]).resolve()
def main(root):
    cfg=json.loads((ROOT/'tests/fixtures/regional/config.json').read_text())
    (root/'point.geojson').write_text(json.dumps({'type':'FeatureCollection','features':[{'type':'Feature','properties':{'name':'Template fixture','category':'hospital'},'geometry':{'type':'Point','coordinates':[37.6,54.2]}}]}))
    layers=[]
    for l in cfg['layers']:
        raster=l['kind'] in ('raster','hillshade')
        path=str(ROOT/'tests/fixtures/regional'/l['path']) if raster else 'point.geojson'
        layers.append(dict(id=l['id'],title=l['title'],kind=l['kind'] if raster else 'geojson',path=path,min_zoom=l.get('min_zoom',0),max_zoom=l.get('max_zoom',22)))
    (root/'config.json').write_text(json.dumps(dict(renderer='cpu',view=dict(lon=37.6,lat=54.2,zoom=14),layers=layers)))
    with renderer(root) as b:
        ok(b,'/api/projects/templatefixture','POST',dict(title='Template refresh fixture',clone_configured=True))
        OUT.mkdir(parents=True,exist_ok=True)
        subprocess.run(['node',str(ROOT/'tests/template_refresh_browser_smoke.mjs'),b,str(OUT)],check=True,timeout=140)
if __name__=='__main__':
    with tempfile.TemporaryDirectory(prefix='template-refresh-') as d:main(Path(d))
