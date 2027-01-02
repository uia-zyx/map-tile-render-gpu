"""Deterministic sparse illustrative cars on public road *geometry*.
No observed traffic, speed, occupancy, road routing, or vehicle tracking.
No mutation of imported OSM data. No external dependencies.
"""
from __future__ import annotations
import hashlib, math

MAX_CARS=20_000
MAX_SEGMENTS=500_000
M_PER_DEG=111319.49079327358
RESTRICTED={'no','private','agricultural','forestry','customers'}
ALLOWED={'motorway','trunk','primary','secondary','tertiary','motorway_link','trunk_link','primary_link','secondary_link','tertiary_link','residential','living_street','unclassified','service'}

def _key(seed,*parts):
    h=hashlib.sha256(str(seed).encode())
    for part in parts:h.update(repr(part).encode());h.update(b'\0')
    return int.from_bytes(h.digest()[:8],'big')

def _meters(a,b):
    lat=math.radians((a[1]+b[1])*0.5)
    dx=(b[0]-a[0])*M_PER_DEG*math.cos(lat);dy=(b[1]-a[1])*M_PER_DEG
    return dx,dy,math.hypot(dx,dy)

def _grid(p):
    # Approximately 14m physical separation in the local latitude band.
    lat=math.radians(p[1]); x=p[0]*M_PER_DEG; y=6378137*math.asinh(math.tan(lat))
    # Global fixed Web Mercator 18m cells; physical size varies by latitude.
    return math.floor(x/18),math.floor(y/18)

def illustrative_vehicles(roads,per_km=5.0,seed=1):
    if not math.isfinite(per_km) or not 0<=per_km<=30:raise ValueError('vehicle density must be 0..30 per km')
    if not isinstance(seed,int) or not 0<=seed<=0xffffffff:raise ValueError('vehicle seed must be uint32')
    out={'illustrative-sedans':[],'illustrative-vans':[]}
    if not per_km:return out
    step=1000/per_km;seen=set();segments=0
    for feature in roads:
        props=feature.get('properties') or {};g=feature.get('geometry') or {}
        if props.get('highway') not in ALLOWED or props.get('tunnel') not in (None,'no') or props.get('bridge') not in (None,'no'):continue
        if props.get('access') in RESTRICTED or props.get('motor_vehicle') in RESTRICTED:continue
        parts=[g.get('coordinates',[])] if g.get('type')=='LineString' else g.get('coordinates',[]) if g.get('type')=='MultiLineString' else []
        for coords in parts:
            if len(coords)<2:continue
            if any(len(p)<2 or not all(isinstance(v,(int,float)) and math.isfinite(v) for v in p[:2]) or abs(p[0])>180 or abs(p[1])>85 for p in coords):continue
            pts=[tuple(p[:2]) for p in coords]
            if pts[0]>pts[-1]:pts.reverse()
            segments+=len(pts)-1
            if segments>MAX_SEGMENTS:raise ValueError('illustrative vehicle source segment budget exceeded; reduce area')
            spans=[_meters(a,b) for a,b in zip(pts,pts[1:])]
            total=sum(x[2] for x in spans)
            if total<25 or total>2_000_000:continue
            h=_key(seed,props.get('osm_id',props.get('osm_way_id','')),pts[0],pts[-1],len(pts))
            at=5+(h%1_000_000)/1_000_000*step
            distance=0.;idx=0
            while at<total-5 and idx<len(spans):
                dx,dy,n=spans[idx]
                if n<1e-6 or at>distance+n:distance+=n;idx+=1;continue
                local=(at-distance)/n;a,b=pts[idx:idx+2]
                p=(a[0]+(b[0]-a[0])*local,a[1]+(b[1]-a[1])*local)
                cell=_grid(p)
                # Same fixed cell and its neighbors never receive two cars.
                if not any((cell[0]+i,cell[1]+j) in seen for i in (-1,0,1) for j in (-1,0,1)):
                    seen.add(cell);k=_key(seed,cell)
                    kind='illustrative-vans' if k%10==0 else 'illustrative-sedans'
                    heading=(math.degrees(math.atan2(dx,dy))+(180 if k%2 else 0))%360
                    out[kind].append({'type':'Feature','geometry':{'type':'Point','coordinates':[round(p[0],8),round(p[1],8)]},'properties':{'synthetic':True,'heading_deg':round(heading,2),'label':'Illustrative vehicle (not observed traffic)'}})
                    if sum(map(len,out.values()))>=MAX_CARS:return out
                at+=step
    return out

def vehicle_layers():
    layers=[]
    for layer,asset,height in [('illustrative-sedans','sedan',1.55),('illustrative-vans','van',2.2)]:
        layers.append({'id':layer,'title':f'{asset.title()} · illustrative (not observed traffic)','kind':'geojson','path':f'data/{layer}.geojson',
             'style':{'fill':[0,0,0,0],'stroke':[0,0,0,0],'point':[0,0,0,0],'width':0,'radius':0,'generalize':False,'scene3d':{'role':'auto','assets':{'asset':asset,'placement':'points','spacing_m':12,'height_m':height,'seed':1,'min_zoom':15,'detail_zoom':21},'material':{'kind':'neutral','roughness':.65}}}})
    return layers
