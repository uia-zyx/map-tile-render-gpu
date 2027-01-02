"""Verify one-command actual imported regional example, without project API writes."""
import io,json,math,subprocess,sys,urllib.parse,urllib.request
from PIL import Image
base=sys.argv[1].rstrip('/')
# Fresh import must not have direct-reader query history. A restart of an existing
# database can legitimately contain prior direct queries; the invariant is no
# increase in any query count during cached replay.
allow_prior_direct=sys.argv[2:]==['--allow-prior-direct']
assert not sys.argv[2:] or allow_prior_direct
def get(path):
 with urllib.request.urlopen(base+path,timeout=180) as r:return r.headers,r.read()
def obj(path):return json.loads(get(path)[1])
def stats():
 q="""SELECT json_build_object('mvt',coalesce(sum(calls) FILTER (WHERE query ILIKE '%ST_AsMVT(%'),0),'direct',coalesce(sum(calls) FILTER (WHERE query ~ 'WITH search AS (NOT )?MATERIALIZED'),0)) FROM pg_stat_statements WHERE userid=(SELECT oid FROM pg_roles WHERE rolname='region_reader')"""
 return json.loads(subprocess.check_output(['docker','compose','exec','-T','db','psql','-XqAt','-v','ON_ERROR_STOP=1','-U','postgres','-d','regional','-c',q],text=True))
listing=obj('/api/projects');key=listing['default_project'];assert key=='example-tegola-base' and key in {p['id'] for p in listing['projects']},listing
prefix='/api/projects/'+key;saved=obj(prefix);status=obj(prefix+'/tegola/status');draft=saved['active'];assert status['available'] and status['style_revision']==saved['revision'] and status['maplibre_unsupported'] is False and len(draft['nodes'])==24,status
v=draft['view'];z=v['zoom'];n=2**z;x=int((v['lon']+180)/360*n);y=int((1-math.asinh(math.tan(math.radians(v['lat'])))/math.pi)/2*n)
ids=','.join(l['id'] for l in draft['nodes']);png_url=prefix+f'/composite/{z}/{x}/{y}.png?'+urllib.parse.urlencode({'layers':ids,'renderer':'auto'});pbf_url=prefix+f'/tegola/tiles/{z}/{x}/{y}.pbf?'+urllib.parse.urlencode({'map':status['map'],'rev':saved['revision']})
before=stats();hp,pbf=get(pbf_url);h,png=get(png_url);assert pbf and hp.get_content_type()=='application/vnd.mapbox-vector-tile' and h.get_content_type()=='image/png' and Image.open(io.BytesIO(png)).size==(256,256)
assert get(pbf_url)[1]==pbf and get(png_url)[1]==png and stats()==before and (allow_prior_direct or before['direct']==0),(before,stats())
print('TEGOLA_REAL_IMPORTED_DEFAULT_PASS',key,z,len(pbf),len(png),before,flush=True)
