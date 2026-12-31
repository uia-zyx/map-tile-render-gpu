"""Capability and native response proof for the example gallery (no rendering)."""
from __future__ import annotations

RAYTRACE_V15='cpu-bvh-pbr-primary-shadow-rough-reflection-volume'
RAYTRACE_VOLUME_GEOMETRY='hit_depth_cloud_fog_cpu_geometry_visibility'
CLOUD_TYPES=('auto','cumulus','stratus','cirrus','cumulonimbus')


def _in_range(value, limits):
    return isinstance(limits,list) and len(limits)==2 and all(type(x) in (int,float) for x in limits) and limits[0]<=value<=limits[1]


def capability_issue(row,caps,zoom):
    p=row['params'];light=p.get('lighting','day');sensor=p.get('sensor','none');ray=caps.get('raytrace') or {};weather=caps.get('weather') or {}
    if not row.get('min_zoom',1)<=zoom<=row.get('max_zoom',22):return f'variant requires zoom {row.get("min_zoom",1)}..{row.get("max_zoom",22)}'
    if light not in caps.get('lighting',['day','night']):return 'lighting '+light+' not advertised'
    if sensor not in (caps.get('sensor') or {}).get('modes',[]):return 'sensor '+sensor+' not advertised'
    if p.get('renderer')=='raytrace' and ray.get('available') is not True:return 'experimental CPU raytrace unavailable (strict GPU or older runtime)'
    if 'ray_relief' in p and not ray.get('height_parallax'):return 'PBR ray microrelief unavailable'
    if row.get('requires_geometry_visibility') and ray.get('volume_atmosphere')!=RAYTRACE_VOLUME_GEOMETRY:return 'native geometry sunlight visibility in fog/cloud samples not advertised'
    if 'weather' in p and p['weather'] not in weather.get('modes',[]):return 'weather '+p['weather']+' not advertised'
    if 'season' in p and p['season'] not in weather.get('seasons',[]):return 'season '+p['season']+' not advertised'
    if 'cloud_type' in p and p['cloud_type'] not in weather.get('cloud_types',[]):return 'procedural cloud type '+p['cloud_type']+' not advertised'
    if 'geometry_relief_cm' in p:
        maps=caps.get('material_maps') or {}
        if not _in_range(p['geometry_relief_cm'],maps.get('geometry_relief_cm')) or not _in_range(zoom,maps.get('geometry_relief_zoom')):return 'synthetic roof geometry relief capability/zoom unavailable'
        if p.get('renderer')=='raytrace' and (not _in_range(p['geometry_relief_cm'],ray.get('geometry_relief_cm')) or not _in_range(zoom,ray.get('geometry_relief_zoom'))):return 'CPU BVH roof geometry relief unavailable at this zoom'
    if row.get('requires_imagery') and not (caps.get('imagery') or {}).get('georeferenced'):return 'georeferenced drape not advertised'
    return None


def roof_relief_proof(header,cm,zoom):
    """Verify native declaration and counts; cached counts are not reconstructed."""
    value=header.get('x-map-3d-geometry-relief')
    if not cm:
        if value:raise RuntimeError('Reference requested zero geometry relief but response reports nonzero relief')
        return {'status':'disabled'}
    if zoom<19:raise RuntimeError('Synthetic roof geometry relief is inactive below z19')
    prefix=f'synthetic-roof-only;requested-cm={cm};'
    if not value or not value.startswith(prefix):raise RuntimeError('Native synthetic roof geometry relief request not confirmed')
    rest=value[len(prefix):]
    if rest=='cached-counts-unavailable':
        if header.get('x-map-3d-cache')!='hit':raise RuntimeError('Native relief counts missing on a fresh render')
        return {'status':'cached-counts-unavailable','requested_cm':cm}
    import re
    match=re.fullmatch(r'source-faces=(\d+);added-triangles=(\d+)',rest)
    if not match:raise RuntimeError('Invalid native roof geometry relief count metadata')
    faces,added=map(int,match.groups())
    return {'status':'fresh-counts','requested_cm':cm,'source_faces':faces,'added_triangles':added}


def summarize_relief(proofs):
    fresh=[p for p in proofs if p['status']=='fresh-counts'];cached=sum(p['status']=='cached-counts-unavailable' for p in proofs)
    confirmed=any(p['added_triangles']>0 for p in fresh)
    status='confirmed-changed-geometry' if confirmed else 'cached-counts-unavailable' if cached else 'no-eligible-roof-in-rendered-tiles'
    # Metatile/halo counts can overlap; report maxima, never claim a feature sum.
    return {'status':status,'fresh_responses':len(fresh),'cached_count_unavailable_responses':cached,'max_reported_source_faces':max((p['source_faces'] for p in fresh),default=None),'max_reported_added_triangles':max((p['added_triangles'] for p in fresh),default=None)}


def validate_variant_response(row,params,header,zoom):
    if params.get('renderer')=='raytrace':
        marker=header.get('x-map-3d-raytrace');valid=(RAYTRACE_V15,) if row.get('requires_geometry_visibility') or 'geometry_relief_cm' in params else ('cpu-bvh-primary-and-sun-shadows',RAYTRACE_V15)
        if header.get('x-map-3d-backend')!='cpu-bvh-raytrace' or marker not in valid:raise RuntimeError('Experimental native CPU BVH ray tracing not confirmed by server')
    elif header.get('x-map-3d-backend')=='cpu-bvh-raytrace':raise RuntimeError('Raster preset unexpectedly returned ray tracing')
    cloud=header.get('x-map-3d-cloud-type')
    if 'cloud_type' in params and cloud!=params['cloud_type']:raise RuntimeError('Native selected procedural cloud type not confirmed by response')
    relief=roof_relief_proof(header,params['geometry_relief_cm'],zoom) if 'geometry_relief_cm' in params else None
    return {'cloud_type':cloud,'geometry_relief':relief,'geometry_relief_header':header.get('x-map-3d-geometry-relief'),'raytrace':header.get('x-map-3d-raytrace')}
