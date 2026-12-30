"""Strict active-cache fixture for the disposable actual regional CI database.

No product fallback, changes to imported data, reduced styles, or hidden
unsupported layers. Calls prepare/activate only for saved fixture projects.
Physical cap 22 preserves the finest supported grid; logical region 14.
"""
import hashlib,json,math,re,subprocess,urllib.error,urllib.parse,urllib.request
from pathlib import Path

class RegionalGate:
    def __init__(self, base):
        self.base=base.rstrip('/');self.verified={};self.first_direct=None
    def request(self,path,body=None,method=None):
        rq=urllib.request.Request(self.base+path,data=None if body is None else json.dumps(body).encode(),method=method,headers={'Content-Type':'application/json'})
        try:
            with urllib.request.urlopen(rq,timeout=180) as r:return r.headers,r.read()
        except urllib.error.HTTPError as e:
            raise AssertionError((path,e.code,e.read()[:1800])) from e
    def obj(self,path,body=None,method=None):return json.loads(self.request(path,body,method)[1])
    @staticmethod
    def db(sql):
        # Only the disposable regional CI role/database. No real user DB.
        examples=Path(__file__).resolve().parents[1]
        compose=['docker','compose']
        # Full-region CI uses the explicit .env + .env.local compose
        # project; other regional gates export the project in their env.
        if (examples/'.env.local').is_file():
            if (examples/'.env').is_file():compose+=['--env-file','.env']
            compose+=['--env-file','.env.local']
        return subprocess.check_output(compose+['exec','-T','db','psql','-XqAt','-v','ON_ERROR_STOP=1','-U','postgres','-d','regional','-c',sql],text=True,cwd=examples).strip()
    def query_counts(self):
        q="""SELECT json_build_object('mvt',coalesce(sum(calls) FILTER (WHERE query ILIKE '%ST_AsMVT(%'),0),'direct',coalesce(sum(calls) FILTER (WHERE query ~ 'WITH search AS (NOT )?MATERIALIZED'),0)) FROM pg_stat_statements WHERE userid=(SELECT oid FROM pg_roles WHERE rolname='region_reader')"""
        return json.loads(self.db(q))
    @staticmethod
    def xy(z,lon=37.62,lat=54.19):
        n=2**z
        return int((lon+180)/360*n),int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*n)
    def clone_configured(self,key='ci-tegola-configured',probe=(37.62,54.19)):
        prefix='/api/projects/'+key
        if key not in {p['id'] for p in self.obj('/api/projects')['projects']}:
            self.obj(prefix,{'title':'Unmodified configured regional CI style','clone_configured':True},'POST')
        self.ensure(prefix,probe=probe)
        return prefix
    def verify_no_direct(self):
        assert self.first_direct is not None and self.query_counts()['direct']==self.first_direct,'managed fixture used direct SQL fallback'
    def invalidate(self,prefix):self.verified.pop(prefix,None)
    def before_render(self,path):
        match=re.match(r'^(/api/projects/[a-zA-Z0-9_-]+)/(?:composite/|tiles/|wms(?:\?|$))',path)
        if match:self.ensure(match.group(1))
    def ensure(self,prefix,allow_empty=False,probe=(37.62,54.19)):
        if prefix in self.verified:return self.verified[prefix]
        current=self.obj(prefix);assert current['applied'] and current['revision'] and current['active']['nodes']
        revision=current['revision'];generation=self.db("SELECT manifest->>'generation' FROM region_control.active")
        assert re.fullmatch('[a-f0-9]{16}',generation),generation
        layers=self.obj(prefix+'/layers');count=sum(v['kind']=='postgis' for v in layers)
        assert count>0,(prefix,'fixture must have real managed PostGIS leaves')
        plan=self.obj(prefix+'/tegola/plan',{'revision':revision,'cache_maxzoom':22},'POST')
        # Report precise compiler stop; no use of reduced stock style as fake proof.
        print('TEGOLA_REGIONAL_PLAN',prefix,json.dumps({k:plan[k] for k in ('compile_ready','postgis_leaves','query_groups','issues','maplibre_unsupported','logical_region_zoom','physical_maxzoom')}),flush=True)
        assert plan['postgis_leaves']==count and plan['compile_ready'] and not plan['issues'],(prefix,'full managed plan blocked',plan)
        assert plan['data_revision']==generation and plan['logical_region_zoom']==14 and plan['physical_maxzoom']==22 and plan['addressing']=='sparse_actual_xyz'
        assert 0<plan['query_groups']<=plan['group_limit']
        status=self.obj(prefix+'/tegola/status');before=self.query_counts()
        if self.first_direct is None:self.first_direct=before['direct']
        assert before['direct']==self.first_direct,(prefix,'previous managed render used direct SQL',before,self.first_direct)
        z=16;x,y=self.xy(z,*probe)
        if not (status.get('available') and status.get('map')==plan['map'] and status.get('style_revision')==revision and status.get('data_revision')==generation and status.get('maxzoom')==22):
            activated=self.obj(prefix+'/tegola/activate',{'revision':revision,'cache_maxzoom':22,'probe':[z,x,y],'allow_quantized_preview':True},'POST')
            assert activated['active'] and activated['map']==plan['map'] and activated['data_revision']==generation and activated['readiness']['anchor']==[z,x,y],activated
        status=self.obj(prefix+'/tegola/status');assert status['selected'] and status['available'] and status['map']==plan['map'] and status['style_revision']==revision and status['data_revision']==generation and status['maxzoom']==22,status
        after=self.query_counts();assert after['direct']==before['direct'],(prefix,'activation executed direct SQL fallback',before,after)
        q=urllib.parse.urlencode({'map':plan['map'],'rev':revision});url=prefix+f'/tegola/tiles/{z}/{x}/{y}.pbf?'+q
        if plan['maplibre_style_compatible']:
            h,pbf=self.request(url);assert (pbf or allow_empty) and h.get_content_type()=='application/vnd.mapbox-vector-tile',(prefix,h,pbf[:80])
            filled=self.query_counts();h2,second=self.request(url);assert pbf==second and self.query_counts()==filled,(prefix,'warm PBF changed or performed SQL')
            assert filled['direct']==before['direct'] and filled['mvt']-before['mvt']<=plan['query_groups'],(prefix,before,filled,plan['query_groups'])
            print('TEGOLA_REGIONAL_READY',prefix,revision,plan['map'],'PBF bytes',len(pbf),'sha256',hashlib.sha256(pbf).hexdigest(),'cold source calls',filled['mvt']-before['mvt'],'direct SQL0, repeat SQL0',flush=True)
        else:
            # Native-only full-original/labeled/raster paint is intentionally
            # not a misleading standard MapLibre style or raw private group.
            denied=self.query_counts()
            try:self.request(url)
            except AssertionError as error:assert error.args[0][1]==400,(url,error.args)
            else:raise AssertionError('unsupported rich project exposed native private PBF')
            assert self.query_counts()==denied
            # Keep full authored visible style: no layer selection/filtering,
            # no recover_sources or omitted-source preview.
            visible=[v['id'] for v in layers if v.get('visible',True) and v['min_zoom']<=z<=v['max_zoom']]
            assert visible and all(v in {l['id'] for l in layers} for v in visible)
            query=urllib.parse.urlencode(dict(layers=','.join(visible),renderer='cpu',priorities=','.join(map(str,range(len(visible)))),buffer=4))
            png_url=prefix+f'/composite/{z}/{x}/{y}.png?'+query
            h,png=self.request(png_url);assert png.startswith(bytes.fromhex('89504e470d0a1a0a')) and h.get('X-Map-Partial')!='true',(prefix,png[:16].hex(),h.get('Content-Type'),h.get('X-Map-Partial'))
            filled=self.query_counts();h2,second=self.request(png_url);assert png==second and self.query_counts()==filled,(prefix,'warm full native PNG changed or performed SQL')
            assert filled['direct']==before['direct'],(prefix,before,filled)
            print('TEGOLA_REGIONAL_READY_NATIVE',prefix,revision,plan['map'],'complete visible PNG bytes',len(png),'sha256',hashlib.sha256(png).hexdigest(),'cold source calls',filled['mvt']-before['mvt'],'direct SQL0, repeat SQL0, private PBF denied',flush=True)
        self.verified[prefix]=status
        return status

if __name__=='__main__':
    import sys
    RegionalGate(sys.argv[1]).ensure(sys.argv[2])
