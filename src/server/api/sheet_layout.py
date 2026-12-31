"""Civil map-sheet projection/layout helper. Invoked by the Rust operator API,
not as an exposed CGI. Only fixed EPSG IDs and relative temporary files.
A disk-backed GDAL VRT + warped TIFF and short Pillow strips keep 100MP
exports from requiring a full-page RGBA allocation."""
import json, math, sys, struct, zlib, binascii, os
from datetime import datetime, date, timezone
from osgeo import osr, gdal
from PIL import Image, ImageDraw, ImageFont

ORIGIN = 20037508.342789244
MAX_TILES = 4096
MAX_ZOOM = 22
gdal.UseExceptions()
osr.UseExceptions()
gdal.SetCacheMax(48 * 1024 * 1024)
gdal.SetConfigOption("PROJ_NETWORK", "OFF")

def srs(code):
    s = osr.SpatialReference()
    s.ImportFromEPSG(code)
    s.SetAxisMappingStrategy(osr.OAMS_TRADITIONAL_GIS_ORDER)
    return s

def tx(a, b):
    return osr.CoordinateTransformation(a, b)

def transform(t, x, y):
    p = t.TransformPoint(x, y)
    if not all(math.isfinite(v) for v in p[:2]):
        raise ValueError("Non-finite projection")
    return p[:2]

def lon_near(lon,centre):
    return centre+((lon-centre+180)%360)-180

def in_area(s, lon, lat):
    a=s.GetAreaOfUse()
    if not a or not a.south_lat_degree-1e-8<=lat<=a.north_lat_degree+1e-8:return False
    west,east=a.west_lon_degree,a.east_lon_degree
    if west>east:east+=360
    value=lon_near(lon,(west+east)/2)
    return west-1e-8<=value<=east+1e-8

def family_code(code):
    if code==3857:return "mercator",None
    for base,lo,hi,family in ((28400,4,32,"sk42"),(20900,4,32,"gsk2011"),(32600,1,60,"utm_wgs84"),
                              (32700,1,60,"utm_wgs84"),(25800,28,38,"etrs89"),(26900,1,23,"nad83")):
        if base+lo<=code<=base+hi:return family,code-base
    raise ValueError("Unsupported projected EPSG CRS")

def parse_crs(value):
    if not isinstance(value,str) or not value.startswith("EPSG:") or not value[5:].isdigit():
        raise ValueError("Use a supported EPSG CRS")
    code=int(value[5:]);family_code(code);return code

def projection_entry(code):
    family,zone=family_code(code);s=srs(code);a=s.GetAreaOfUse()
    axis="north_east" if s.GetAxisName(None,0).lower().startswith("north") else "east_north"
    return dict(crs=f"EPSG:{code}",family=family,zone=zone,projection=s.GetName(),axis_order=axis,
                central_meridian=s.GetProjParm("central_meridian") if zone else None,
                area=dict(west=a.west_lon_degree,south=a.south_lat_degree,east=a.east_lon_degree,north=a.north_lat_degree,name=a.name))

def registry():
    result=[projection_entry(3857)]
    for base,lo,hi in ((28400,4,32),(20900,4,32),(32600,1,60),(32700,1,60),(25800,28,38),(26900,1,23)):
        for zone in range(lo,hi+1):
            try:result.append(projection_entry(base+zone))
            except (RuntimeError,ValueError):pass
    return {"projections":result}

def choose_family(family,lon,lat,zone=None):
    if family=="mercator":return 3857
    if family in ("sk42","gsk2011"):
        z=int((lon%360)//6)+1 if zone is None else int(zone)
        code=(28400 if family=="sk42" else 20900)+z
    else:
        # EPSG UTM zones use their registered nominal 6-degree areas. The
        # endpoint +180 belongs to zone 60 and -180 belongs to zone 1.
        # This is not MGRS special Norway/Svalbard grid-zone lettering.
        z=min(60,max(1,int((lon+180)//6)+1)) if zone is None else int(zone)
        bases={"utm_wgs84":32600 if lat>=0 else 32700,"etrs89":25800,"nad83":26900}
        if family not in bases:raise ValueError("Unknown projection family")
        code=bases[family]+z
    actual,_=family_code(code)
    if actual!=family:raise ValueError("Unsupported zone in selected family")
    if not in_area(srs(code),lon,lat):raise ValueError("Centre is outside the registered projection area")
    return code

def choose_crs(template,lon,lat,req):
    requested=req.get("crs")
    family=req.get("family")
    zone=req.get("zone")
    if requested or family or zone is not None:
        if requested and (family or zone is not None):raise ValueError("Choose exact CRS or family/zone, not both")
        if requested:code=parse_crs(requested)
        else:code=choose_family(family or ("sk42" if template=="soviet" else "utm_wgs84"),lon,lat,zone)
        fam,_=family_code(code)
        valid={"soviet":("sk42","gsk2011","utm_wgs84"),"european":("etrs89","utm_wgs84"),"american":("nad83","utm_wgs84")}
        if fam not in valid[template]:raise ValueError("Projection family does not match sheet template")
        if not in_area(srs(code),lon,lat):raise ValueError("Centre is outside the registered projection area")
        return code,("Soviet-inspired layout adapted to WGS 84 / UTM; not an indexed SK-42 or GSK-2011 series." if template=="soviet" and fam=="utm_wgs84" else "Civilian layout with explicitly selected CRS; not an official product." if template!="soviet" else "")
    if template=="soviet":
        # Styling and coordinate reference are independent. Registered SK-42
        # zones cover only part of the world; never invent an EPSG GK code.
        try:return choose_family("sk42",lon,lat),""
        except (ValueError,RuntimeError):return choose_family("utm_wgs84",lon,lat),"Soviet-inspired layout adapted to WGS 84 / UTM outside registered SK-42 coverage; not an indexed SK-42 or GSK-2011 series."
    if template=="european":
        try:return choose_family("etrs89",lon,lat),""
        except (ValueError,RuntimeError):return choose_family("utm_wgs84",lon,lat),"European metric layout adapted to WGS 84 / UTM outside registered ETRS89 coverage."
    if template=="american":
        if -168<=lon<=-52 and 15<=lat<=72:
            try:return choose_family("nad83",lon,lat),"Civilian layout inspired by USGS; not an official USGS map."
            except (ValueError,RuntimeError):pass
        return choose_family("utm_wgs84",lon,lat),"USGS-inspired layout adapted to WGS 84 / UTM outside NAD83 coverage; not an official USGS map."
    raise ValueError("Unknown template")

def edge_samples(bbox, steps=32):
    x0,y0,x1,y1=bbox
    return [(x0+(x1-x0)*i/steps,y) for i in range(steps+1) for y in (y0,y1)]+[(x,y0+(y1-y0)*i/steps) for i in range(1,steps) for x in (x0,x1)]

def ring(bbox, steps=64):
    x0,y0,x1,y1=bbox
    return [(x0+(x1-x0)*i/steps,y0) for i in range(steps)]+[(x1,y0+(y1-y0)*i/steps) for i in range(steps)]+[(x1-(x1-x0)*i/steps,y1) for i in range(steps)]+[(x0,y1-(y1-y0)*i/steps) for i in range(steps)]

def bounds(points):
    return [min(p[0] for p in points),min(p[1] for p in points),max(p[0] for p in points),max(p[1] for p in points)]

def validate_footprint(target,bb):
    code=int(target.GetAuthorityCode(None));fam,zone=family_code(code)
    geo=target.CloneGeogCS();geo.SetAxisMappingStrategy(osr.OAMS_TRADITIONAL_GIS_ORDER)
    pgeo=tx(target,geo);pwgs=tx(target,srs(4326))
    centre=target.GetProjParm("central_meridian") if zone else 0
    for x,y in edge_samples(bb,128):
        lon,lat=transform(pwgs,x,y)
        if not in_area(target,lon,lat):raise ValueError("Selected rectangle crosses the registered projection extent")
        if zone:
            glon,_=transform(pgeo,x,y)
            if abs(lon_near(glon,centre)-centre)>3.00000001:
                raise ValueError("Selected rectangle crosses the nominal 6-degree zone boundary")
    return centre

def native_projection_plan(code,bb,w,h,pad_pixels=1):
    if not all(math.isfinite(x) for x in bb) or not bb[0]<bb[2] or not bb[1]<bb[3]:
        raise ValueError("Invalid projected map bounds")
    target=srs(code);centre=validate_footprint(target,bb)
    pwgs=tx(target,srs(4326));wm=tx(srs(4326),srs(3857))
    def merc_point(x,y):
        if code==3857:return x,y
        lon,lat=transform(pwgs,x,y)
        lon=lon_near(lon,centre)
        if lon < -180-1e-8 or lon > 180+1e-8 or not -85.05112878<=lat<=85.05112878:
            raise ValueError("Requested rectangle crosses a Web Mercator wrap or latitude limit")
        lon=min(180,max(-180,lon))
        return transform(wm,lon,lat)
    mercbb=bounds([merc_point(x,y) for x,y in edge_samples(bb,128)])
    if mercbb[2]-mercbb[0]>ORIGIN*1.95 and code!=3857:raise ValueError("Unsupported wrapped projected footprint")
    dx=(bb[2]-bb[0])/w;dy=(bb[3]-bb[1])/h
    if code==3857:minimum=min(dx,dy)
    else:
        minimum=float("inf")
        for i in range(9):
            for j in range(9):
                x=bb[0]+(bb[2]-bb[0])*i/8;y=bb[1]+(bb[3]-bb[1])*j/8
                p=merc_point(x,y);q=merc_point(x+(dx if x+dx<=bb[2] else -dx),y);r=merc_point(x,y+(dy if y+dy<=bb[3] else -dy))
                a,b=q[0]-p[0],r[0]-p[0];c,d=q[1]-p[1],r[1]-p[1]
                t=a*a+b*b+c*c+d*d;det=(a*d-b*c)**2
                sigma=math.sqrt(max(0,(t-math.sqrt(max(0,t*t-4*det)))/2))
                minimum=min(minimum,sigma)
        minimum*=.995
    if not math.isfinite(minimum) or minimum<=0:raise ValueError("Invalid native pixel resolution")
    z=max(0,math.ceil(math.log2(2*ORIGIN/(256*minimum))-1e-10))
    if z>MAX_ZOOM:raise ValueError("Required source resolution exceeds maximum XYZ zoom")
    span=2*ORIGIN/(2**z);res=span/256
    n=2**z
    ix=lambda x:max(0,min(n-1,x))
    x0=ix(math.floor((mercbb[0]+ORIGIN)/span-pad_pixels/256))
    x1=ix(math.ceil((mercbb[2]+ORIGIN)/span+pad_pixels/256)-1)
    y0=ix(math.floor((ORIGIN-mercbb[3])/span-pad_pixels/256))
    y1=ix(math.ceil((ORIGIN-mercbb[1])/span+pad_pixels/256)-1)
    count=(x1-x0+1)*(y1-y0+1)
    if count>MAX_TILES:raise ValueError(f"Native source needs {count} tiles, limit {MAX_TILES}; choose a smaller extent")
    info=projection_entry(code)
    return dict(crs=info["crs"],projection=info["projection"],family=info["family"],zone=info["zone"],axis_order=info["axis_order"],
                central_meridian=info["central_meridian"],geographic_crs=target.CloneGeogCS().GetName(),
                projected_bbox=bb,source_zoom=z,tile_count=count,tile_range=[x0,y0,x1,y1],
                source_mercator_mpp=res,scale_denominator=math.sqrt(dx*dy)/.00028)

def roman(n):
    out=""
    for v,l in ((10,"X"),(9,"IX"),(5,"V"),(4,"IV"),(1,"I")):
        while n>=v:out+=l;n-=v
    return out

def russian_series(lon,lat,scale):
    if not 0<=lat<84:raise ValueError("Northern civil indexed sheet outside supported latitude")
    lon=((lon+180)%360)-180
    row=int(lat//4);col=int((lon+180)//6)
    name=chr(ord("A")+row)+"-"+str(col+1);west=-180+6*col;north=4*(row+1)
    n={200000:6,100000:12,50000:24,25000:48}[scale]
    r=min(n-1,max(0,int((north-lat)*n/4)));c=min(n-1,max(0,int((lon-west)*n/6)))
    mult=4 if lat>=76 else (2 if lat>=60 else 1);c0=(c//mult)*mult
    if c0+mult>n:raise ValueError("High-latitude combined indexed sheet crosses one projection zone; choose custom extent")
    def index(col):
        if scale==200000:return name+"-"+roman(r*6+col+1)
        group=n//12;root=name+"-"+str((r//group)*12+(col//group)+1)
        if scale==100000:return root
        sub=group//2;root+="-"+("АБВГ"[(r%group)//sub*2+(col%group)//sub])
        if scale==25000:root+="-"+("абвг"[(r%2)*2+col%2])
        return root
    quad=[west+c0*6/n,north-(r+1)*4/n,west+(c0+mult)*6/n,north-r*4/n]
    return quad," / ".join(index(k) for k in range(c0,c0+mult))

def plan(req):
    lon,lat=req["center"];n,requested_dpi,scale=req["pixels"],req["dpi"],req["scale"]
    code,warning=choose_crs(req["template"],lon,lat,req)
    target=srs(code);geo=target.CloneGeogCS();geo.SetAxisMappingStrategy(osr.OAMS_TRADITIONAL_GIS_ORDER)
    wgs=srs(4326);gx,gy=transform(tx(wgs,target),lon,lat)
    dpi=requested_dpi;maxw,maxh=int(n*.84),int(n*.72)
    quad=None;sheet_index=None;series="custom_metric"
    glon,glat=transform(tx(wgs,geo),lon,lat)
    if req.get("series","auto")!="custom":
        if req["template"]=="soviet" and family_code(code)[0] in ("sk42","gsk2011"):
            quad,sheet_index=russian_series(glon,glat,scale)
            series="gsk2011_indexed" if family_code(code)[0]=="gsk2011" else "sk42_indexed"
        elif req["template"]=="american" and scale in (24000,25000,100000):
            dlon,dlat=(1,.5) if scale==100000 else (.125,.125)
            a,b=math.floor(glon/dlon)*dlon,math.floor(glat/dlat)*dlat
            quad=[a,b,a+dlon,b+dlat];series="us_30_60" if scale==100000 else "us_7_5"
    if quad:
        qp=[transform(tx(geo,target),x,y) for x,y in ring(quad,128)]
        qbox=bounds(qp);gx,gy=(qbox[0]+qbox[2])/2,(qbox[1]+qbox[3])/2
        qw,qh=qbox[2]-qbox[0],qbox[3]-qbox[1]
        fit_dpi=math.floor(min(maxw*scale*.0254/qw,maxh*scale*.0254/qh)-1e-8)
        dpi=min(requested_dpi,fit_dpi)
        if dpi<36:raise ValueError("Series extent does not fit at usable physical DPI; increase pixels or choose custom extent")
        if dpi<requested_dpi:
            warning=(warning+" " if warning else "")+f"Actual print DPI reduced to {dpi} to preserve the indexed extent and exact scale."
        mpp=scale*.0254/dpi
        w,h=math.ceil(qw/mpp),math.ceil(qh/mpp)
        if w>maxw or h>maxh:raise ValueError("Indexed sheet does not fit the requested page dimensions")
    else:
        mpp=scale*.0254/dpi;w,h=maxw,maxh
        if req["template"]=="american":warning=(warning+" " if warning else "")+"Custom metric extent; not an official 7.5-minute quadrangle."
        if req["template"]=="soviet":warning=(warning+" " if warning else "")+"Custom metric extent; not indexed series."
        if req["template"]=="european":warning=(warning+" " if warning else "")+"Generic European metric layout; no single national sheet grid is claimed."
    bb=[gx-w*mpp/2,gy-h*mpp/2,gx+w*mpp/2,gy+h*mpp/2]
    base=native_projection_plan(code,bb,w,h,2)
    rect=[(n-w)//2,int(n*.12)+(maxh-h)//2,w,h]
    return dict(base,template=req["template"],scale=scale,dpi=dpi,requested_dpi=requested_dpi,pixels=n,map_rect=rect,
                ground_width_m=w*mpp,ground_height_m=h*mpp,warning=warning,quad=quad,
                geographic_bounds=quad,sheet_index=sheet_index,series=series,
                grid_units="metres",mpp=mpp)

def wms_plan(req):
    w,h=req["width"],req["height"];bb=req["bbox"];source=req.get("bbox_crs","EPSG:3857")
    if source not in ("EPSG:3857","EPSG:4326"):raise ValueError("Input extent must use EPSG:3857 or longitude/latitude EPSG:4326")
    if not all(math.isfinite(x) for x in bb) or bb[0]>=bb[2] or bb[1]>=bb[3]:raise ValueError("Invalid input extent")
    if source=="EPSG:3857" and not all(abs(v)<=ORIGIN+.001 for v in bb):raise ValueError("Input extent outside EPSG:3857")
    if source=="EPSG:4326" and not(-180<=bb[0]<bb[2]<=180 and -85.05112878<=bb[1]<bb[3]<=85.05112878):raise ValueError("Input extent crosses unsupported longitude/latitude bounds")
    src=srs(int(source[5:]));wgs=srs(4326)
    lon,lat=transform(tx(src,wgs),(bb[0]+bb[2])/2,(bb[1]+bb[3])/2)
    requested=req.get("target_crs");family=req.get("family");zone=req.get("zone")
    if requested and (family or zone is not None):raise ValueError("Choose exact CRS or family/zone, not both")
    code=parse_crs(requested) if requested else choose_family(family or "mercator",lon,lat,zone)
    target=srs(code)
    if src.IsSame(target):projected=bb
    else:
        conv=tx(src,target)
        projected=bounds([transform(conv,x,y) for x,y in edge_samples(bb,128)])
    if code==3857 and w<=2048 and h<=2048:
        base=projection_entry(code);base["projected_bbox"]=projected
    else:base=native_projection_plan(code,projected,w,h)
    version=req.get("version","1.3.0")
    e0,n0,e1,n1=projected
    base["wms_bbox"]=[n0,e0,n1,e1] if version=="1.3.0" and base["axis_order"]=="north_east" else projected
    base["warning"]="" if code==3857 else "Projected bounding rectangle of selected extent; must fit a single valid projection zone."
    return base

def vrt(p):
    z=p["source_zoom"]; x0,y0,x1,y1=p["tile_range"]
    span=2*ORIGIN/(2**z); res=span/256
    w,h=(x1-x0+1)*256,(y1-y0+1)*256
    parts=[f'<VRTDataset rasterXSize="{w}" rasterYSize="{h}"><SRS>EPSG:3857</SRS><GeoTransform>{-ORIGIN+x0*span},{res},0,{ORIGIN-y0*span},0,{-res}</GeoTransform>']
    if os.path.isfile("mosaic.rgba"):
        # The Rust WMS Single/Atlas core writes one byte-exact RGBA source
        # in bounded strips. Validate its length; never open a partial file
        # as zero-filled pixels. Fixed private temp path, no operator input.
        size=w*h*4
        if not 0<size<=MAX_TILES*256*256*4 or os.path.getsize("mosaic.rgba")!=size:
            raise ValueError("Invalid native RGBA mosaic length")
        for b,col in enumerate(("Red","Green","Blue","Alpha"),1):
            parts.append(f'<VRTRasterBand dataType="Byte" band="{b}" subClass="VRTRawRasterBand"><ColorInterp>{col}</ColorInterp><SourceFilename relativeToVRT="1">mosaic.rgba</SourceFilename><ImageOffset>{b-1}</ImageOffset><PixelOffset>4</PixelOffset><LineOffset>{w*4}</LineOffset></VRTRasterBand>')
    else:
        # Legacy fixture format used by independent cartographic parity tests.
        for b,col in enumerate(("Red","Green","Blue","Alpha"),1):
            parts.append(f'<VRTRasterBand dataType="Byte" band="{b}"><ColorInterp>{col}</ColorInterp>')
            for y in range(y0,y1+1):
                for x in range(x0,x1+1):
                    fname=f"tile-{x}-{y}.png"
                    parts.append(f'<SimpleSource><SourceFilename relativeToVRT="1">{fname}</SourceFilename><SourceBand>{b}</SourceBand><SrcRect xOff="0" yOff="0" xSize="256" ySize="256"/><DstRect xOff="{(x-x0)*256}" yOff="{(y-y0)*256}" xSize="256" ySize="256"/></SimpleSource>')
            parts.append("</VRTRasterBand>")
    parts.append("</VRTDataset>")
    with open("mosaic.vrt","w",encoding="utf-8") as f: f.write("".join(parts))
    _,_,mw,mh=p["map_rect"]
    out=gdal.Warp("map.tif","mosaic.vrt",format="GTiff",dstSRS=p["crs"],outputBounds=p["projected_bbox"],
                  width=mw,height=mh,srcAlpha=True,dstAlpha=True,resampleAlg="bilinear",
                  warpMemoryLimit=64,multithread=False,creationOptions=["TILED=YES","COMPRESS=DEFLATE","BIGTIFF=NO"])
    if out is None or out.RasterCount!=4: raise ValueError("Projection failed")
    out.FlushCache(); out=None

def nice_step(m):
    # At most ~9 primary grid lines; intervals are actual metre multiples.
    target=m/8
    for power in range(0,8):
        for factor in (1,2,5):
            n=factor*10**power
            if n>=target:return n
    return 10000000

def png_chunk(f, kind, data):
    f.write(struct.pack(">I",len(data)));f.write(kind);f.write(data)
    f.write(struct.pack(">I",binascii.crc32(data,binascii.crc32(kind))&0xffffffff))


def png_filter0_rows(data, stride, rows):
    """One bounded allocation for PNG's zero-filter row prefixes."""
    if len(data)!=stride*rows:
        raise ValueError("Invalid PNG strip byte length")
    if rows==1:
        return b"\0"+data
    result=bytearray((stride+1)*rows)
    source=memoryview(data);target=memoryview(result)
    for row in range(rows):
        target[row*(stride+1)+1:(row+1)*(stride+1)]=source[row*stride:(row+1)*stride]
    return result


def meridian_convergence(target, source_geo, lon, lat):
    """Grid north clockwise from true north, in degrees. Project the local
    true meridian with a centred finite difference; the physical grid is E/N.
    Positive east of central meridian in the northern hemisphere."""
    t=tx(source_geo,target);delta=1e-5
    a=transform(t,lon,lat-delta);b=transform(t,lon,lat+delta)
    dx,dy=b[0]-a[0],b[1]-a[1]
    if not math.hypot(dx,dy)>0:raise ValueError("Degenerate north direction")
    return -math.degrees(math.atan2(dx,dy))

def wmm_model():
    # Version and wheel digest are pinned in Docker. Validate against NOAA's
    # published rounded WMM2025 points before printing any magnetic number.
    from pygeomag import GeoMag
    model=GeoMag(coefficients_file="wmm/WMM_2025.COF")
    points=((2025.,0,80,0,1.28,6523.2),(2025.,0,0,120,-.16,39677.9),
            (2027.5,100,-80,-120,67.93,15927.0))
    for year,h,lat,lon,d,field in points:
        r=model.calculate(glat=lat,glon=lon,alt=h,time=year)
        if abs(r.d-d)>.011 or abs(r.h-field)>.2:raise ValueError("WMM2025 NOAA reference did not match")
    return model

def magnetic_sample(lon,lat,day,model=None):
    year=day.year+(day-date(day.year,1,1)).days/(date(day.year+1,1,1)-date(day.year,1,1)).days
    result=dict(model="WMM2025",date=day.isoformat(),decimal_year=year,
                longitude_deg=lon,latitude_deg=lat,altitude_m=0,
                altitude_reference="WGS 84 ellipsoid reference, not measured ground elevation")
    if not 2025.0<=year<2030.0:
        return dict(result,available=False,reason="WMM2025 epoch expired or not yet valid")
    try:
        g=model or wmm_model()
        r=g.calculate(glat=lat,glon=lon,alt=0,time=year)
        if not math.isfinite(r.d) or not math.isfinite(r.h) or r.h<6000:
            return dict(result,available=False,h_nt=r.h if math.isfinite(r.h) else None,
                        reason="Magnetic caution/blackout zone or invalid model field; direction not printed")
        annual=None
        if year+1<2030.0:
            nxt=g.calculate(glat=lat,glon=lon,alt=0,time=year+1)
            annual=(nxt.d-r.d+180)%360-180
        return dict(result,available=True,declination_deg=r.d,h_nt=r.h,
                    uncertainty_deg=math.sqrt(.26**2+(5417/r.h)**2),
                    uncertainty_basis="NOAA WMM2025, one standard deviation; does not include local anomalies",
                    next_year_change_deg=annual,validation="NOAA published WMM2025 reference points")
    except Exception:
        # A standalone installation can intentionally omit the licensed model.
        # Missing/failed model is not a zero declination.
        return dict(result,available=False,reason="WMM2025 software or validation unavailable")

def orientation(p,day=None):
    target=srs(int(p["crs"][5:]));geo=target.CloneGeogCS();geo.SetAxisMappingStrategy(osr.OAMS_TRADITIONAL_GIS_ORDER)
    wgs=srs(4326);x0,y0,x1,y1=p["projected_bbox"];cx,cy=(x0+x1)/2,(y0+y1)/2
    glon,glat=transform(tx(target,geo),cx,cy);wl,wa=transform(tx(target,wgs),cx,cy)
    gamma=meridian_convergence(target,geo,glon,glat)
    wgs_gamma=meridian_convergence(target,wgs,wl,wa)
    day=day or datetime.now(timezone.utc).date()
    mag=magnetic_sample(wl,wa,day)
    if mag["available"]:mag["grid_direction_deg"]=mag["declination_deg"]-wgs_gamma
    return dict(convergence_deg=gamma,grid_north_clockwise_from_true_deg=gamma,
                true_north_clockwise_from_grid_deg=-gamma,center_projected=[cx,cy],
                center_geographic=[glon,glat],center_wgs84=[wl,wa],
                geographic_datum=geo.GetName(),magnetic=mag,render_date=day.isoformat())

def orientation_selftest():
    # PROJ transverse Mercator: west/east signs and zero on central meridian.
    target=srs(32637);geo=srs(4326)
    a=meridian_convergence(target,geo,37.64088,54.19825)
    b=meridian_convergence(target,geo,40.35912,54.19825)
    c=meridian_convergence(target,geo,39,54.19825)
    if not abs(a-(-1.10238001675))<.0001 or not abs(b-1.10238001675)<.0001 or abs(c)>.0001:
        raise ValueError("PROJ reference convergence check failed")
    g=wmm_model();m=magnetic_sample(37.64088,54.19825,date(2026,12,25),g)
    if not m.get("available") or not 11.3<m["declination_deg"]<11.5 or not .39<m["uncertainty_deg"]<.42:
        raise ValueError("WMM2025 reference sample failed")
    print(json.dumps(dict(convergence=[a,b,c],magnetic=m),ensure_ascii=False))

def write_sheet_pdf(p,req,d,ops,grid_ops,quadpoly,fonts,metrics,paper,grid,ink,accent,label,thin):
    """Hybrid print PDF: native projected map strip images; real drawn PDF
    paths and text. The map is *not* falsely advertised as vector geometry."""
    import cairo
    n=p["pixels"];mx,my,mw,mh=p["map_rect"];unit=72.0/p["dpi"]
    surface=cairo.PDFSurface("sheet.pdf",n*unit,n*unit)
    surface.set_metadata(cairo.PDF_METADATA_TITLE,label)
    surface.set_metadata(cairo.PDF_METADATA_SUBJECT,
        f"Hybrid cartographic sheet: projected raster map + vector collar; {p['crs']}; 1:{p['scale']}; {p['dpi']} DPI; "+str(req.get("attribution") or ""))
    surface.set_metadata(cairo.PDF_METADATA_KEYWORDS,"Hybrid PDF; saved map; raster map; vector marginalia; "+str(p["projected_bbox"]))
    def color(ctx,c):
        if len(c)==4:ctx.set_source_rgba(*(x/255 for x in c))
        else:ctx.set_source_rgb(*(x/255 for x in c))
    def path(ctx,pts):
        ctx.new_path();ctx.move_to(*pts[0])
        for pt in pts[1:]:ctx.line_to(*pt)
    def line(ctx,pts,c,w):
        path(ctx,pts);color(ctx,c);ctx.set_line_width(w);ctx.stroke()
    def rect(ctx,b,fill,outline,w):
        x,y,r,bottom=b;ctx.new_path();ctx.rectangle(x,y,r-x,bottom-y)
        if fill:
            color(ctx,fill)
            if outline:ctx.fill_preserve()
            else:ctx.fill()
        if outline:color(ctx,outline);ctx.set_line_width(w);ctx.stroke()
    def text(ctx,x,y,t,fo,c,anchor,halo=0):
        # Use the same FreeType face and Pillow anchor metrics used to reserve
        # collision-free boxes. Cairo emits embedded, searchable text.
        f=fonts[fo];family="DejaVu Serif" if "Serif" in f.path else "DejaVu Sans"
        ctx.save();ctx.select_font_face(family,cairo.FONT_SLANT_NORMAL,cairo.FONT_WEIGHT_BOLD if "Bold" in f.path else cairo.FONT_WEIGHT_NORMAL)
        ctx.set_font_size(f.size)
        a,b,r,bottom=metrics.textbbox((x,y),t,font=f,anchor=anchor)
        e=ctx.text_extents(t)
        if e.width<=0 or e.height<=0:ctx.restore();return
        sx=(r-a)/e.width;sy=(bottom-b)/e.height
        if not (0<sx<3 and 0<sy<3):ctx.restore();return
        ctx.translate(a,b);ctx.scale(sx,sy);ctx.move_to(-e.x_bearing,-e.y_bearing)
        if halo:
            ctx.text_path(t);color(ctx,paper);ctx.set_line_width(halo*2);ctx.set_line_join(cairo.LINE_JOIN_ROUND);ctx.stroke()
            ctx.move_to(-e.x_bearing,-e.y_bearing)
        color(ctx,c);ctx.show_text(t);ctx.restore()
    def page():
        ctx=cairo.Context(surface);ctx.scale(unit,unit);color(ctx,paper);ctx.paint();return ctx
    ctx=page();ctx.save()
    if quadpoly:path(ctx,quadpoly);ctx.close_path()
    else:ctx.rectangle(mx,my,mw,mh)
    ctx.clip()
    # Read bounded strips rather than allocating a 100MP RGB(A) page. Cairo
    # stores each strip as a compressed PDF image at native output density.
    for start in range(0,mh,128):
        # A few identical rows overlap neighbouring strips. PDF viewers
        # quantise image transforms independently; overlap prevents white
        # hairlines between two abutting image rectangles at arbitrary zoom.
        y=max(0,start-3);sh=min(mh,start+128+3)-y
        raw=d.ReadRaster(0,y,mw,sh,buf_type=gdal.GDT_Byte,band_list=[1,2,3,4],buf_pixel_space=4,buf_line_space=4*mw,buf_band_space=1)
        tile=Image.frombytes("RGBA",(mw,sh),bytes(raw));rgb=Image.new("RGB",(mw,sh),paper)
        rgb.paste(tile,(0,0),tile.getchannel("A"))
        arr=bytearray(rgb.tobytes("raw","BGRX" if sys.byteorder=="little" else "XRGB"))
        raster=cairo.ImageSurface.create_for_data(arr,cairo.FORMAT_RGB24,mw,sh)
        ctx.set_source_surface(raster,mx,my+y);ctx.get_source().set_filter(cairo.FILTER_NEAREST);ctx.paint()
    for a,b in grid_ops:line(ctx,[a,b],grid,thin)
    ctx.restore()
    for op in ops:
        if op[0]=="line":_,pts,c,w=op;line(ctx,pts,c,w)
        elif op[0]=="rect":_,b,fill,outline,w=op;rect(ctx,b,fill,outline,w)
        else:_,x,y,t,fo,c,anchor,halo=op;text(ctx,x,y,t,fo,c,anchor,halo)
    ctx.show_page()
    if req.get("legend_page"):
        # A separate page avoids moving, shrinking or falsifying the map's
        # physical scale. Swatches identify saved layers, not a purported
        # exhaustive legend of categorized/conditional map symbols.
        sov=req["template"]=="soviet";ctx=page()
        text(ctx,n*.5,n*.045,"Слои карты" if sov else "Map layer key","title",accent,"mt")
        text(ctx,n*.5,n*.09,"Условные образцы сохранённых слоёв; не полная легенда объектов" if sov else "Representative saved-layer swatches; not an exhaustive feature legend","body",ink,"mt")
        text(ctx,n*.5,n*.12,f"{p['crs']}   •   1 : {p['scale']:,}".replace(","," "),"heading",ink,"mt")
        entries=req["legend"]
        for i,item in enumerate(entries):
            col,row=divmod(i,16);x=n*(.055+.47*col);y=n*(.175+.044*row)
            c=item.get("color",[.6,.6,.6,1]);swatch=tuple(round(max(0,min(1,k))*255) for k in c[:4]);w=max(1,n*.0005)
            rect(ctx,(x,y,x+n*.034,y+n*.025),swatch,ink,w)
            title=str(item["title"])
            maxwidth=n*.375
            while title and fonts["body"].getlength(title)>maxwidth:title=title[:-1]
            if title!=item["title"] and title:title=title[:-1]+"…"
            text(ctx,x+n*.045,y,title,"body",ink,"lt")
        if req.get("attribution"):
            source=str(req["attribution"])
            while source and fonts["micro"].getlength(source)>n*.90:source=source[:-1]
            text(ctx,n*.5,n*.96,source,"micro",ink,"mt")
        ctx.show_page()
    surface.finish()

def write_sheet(p, req):
    vrt(p)
    n=p["pixels"]; mx,my,mw,mh=p["map_rect"]; x0,y0,x1,y1=p["projected_bbox"]; mpp=p["mpp"]
    target=srs(int(p["crs"][5:])); geo=target.CloneGeogCS(); geo.SetAxisMappingStrategy(osr.OAMS_TRADITIONAL_GIS_ORDER)
    proj_to_geo=tx(target,geo); geo_to_proj=tx(geo,target)
    to_px=lambda x,y:(mx+(x-x0)/mpp,my+(y1-y)/mpp)
    quadpoly=[to_px(*transform(geo_to_proj,x,y)) for x,y in ring(p["quad"])] if p["quad"] else None
    d=gdal.Open("map.tif")
    # Original civilian layout; distinct templates without official seals.
    sov=req["template"]=="soviet"; usa=req["template"]=="american"
    paper=(255,255,255); ink=(29,36,33); accent=(52,82,60) if usa else ((92,51,43) if sov else (37,69,105))
    grid=(59,104,121,84); font_path="/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"
    bold_path="/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf"; serif="/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf"
    sz=lambda ratio:max(10,round(n*ratio))
    fonts={k:ImageFont.truetype(path,sz(ratio)) for k,path,ratio in [
        ("title",serif if sov else bold_path,.027),("heading",bold_path,.015),("body",font_path,.012),
        ("small",font_path,.009),("tick",font_path,.010),("footnote",font_path,.0075),("micro",font_path,.0065)]}
    # Layout instructions retained as ordinary drawing operations, re-evaluated
    # against each strip. Grid sits over actual reprojected pixels, not on a
    # pretending-to-be-geographic background.
    ops=[]
    def line(points,fill=ink,width=1): ops.append(("line",points,fill,width))
    def rect(b,fill=None,outline=ink,width=1): ops.append(("rect",b,fill,outline,width))
    text_boxes=[]; text_lines=[]; omitted=0
    metrics=ImageDraw.Draw(Image.new("RGB",(1,1)))
    def fit(text,font,max_width):
        text=str(text)
        if fonts[font].getlength(text)<=max_width:return text
        while text and fonts[font].getlength(text+"…")>max_width:text=text[:-1]
        return text+"…" if text else ""
    def txt(x,y,text,font="body",fill=ink,anchor="lt",halo=0):
        nonlocal omitted
        text=str(text)
        if not text:return False
        box=metrics.textbbox((x,y),text,font=fonts[font],anchor=anchor,stroke_width=halo)
        # Every actual glyph bounding box guarded across mandatory collar text,
        # projected ticks, geographic ticks, corner labels, and legend rows.
        pad=max(.5,n*.00025)
        if min(box[:2])<0 or max(box[2:])>n or any(box[0]<b[2]+pad and box[2]>b[0]-pad and box[1]<b[3]+pad and box[3]>b[1]-pad for b in text_boxes):
            omitted+=1;return False
        text_boxes.append(box);text_lines.append(text);ops.append(("text",x,y,text,font,fill,anchor,halo));return True
    thick=max(1,n//1800); thin=max(1,n//3500)
    label=req.get("title") or ("Гражданский топографический лист" if sov else ("European metric topographic sheet" if not usa else "Civil topographic quadrangle"))
    if p.get("sheet_index"):label=p["sheet_index"]+" · "+label
    # Independent title/scale/CRS lanes above the geographic tick lane.
    txt(n//2,int(n*.018),fit(label,"title",n*.84),"title",accent,"mt")
    txt(n//2,int(n*.052),fit(f"1 : {p['scale']:,}".replace(","," ")+"  •  "+p["projection"],"heading",n*.84),"heading",ink,"mt")
    txt(n//2,int(n*.075),fit(p["crs"]+"  |  "+p["geographic_crs"],"small",n*.84),"small",ink,"mt")
    step=nice_step(max(p["ground_width_m"],p["ground_height_m"]))
    grid_ops=[]
    for e in range(math.ceil(x0/step)*step,math.floor(x1/step)*step+1,step):
        x,_=to_px(e,y0)
        grid_ops.append(((x,my),(x,my+mh)))
        line([(x,my-sz(.004)),(x,my)],accent,thick)
        line([(x,my+mh),(x,my+mh+sz(.004))],accent,thick)
        txt(x,my-sz(.006),str(e),"tick",accent,"mb")
        txt(x,my+mh+sz(.006),str(e),"tick",accent,"mt")
    for north in range(math.ceil(y0/step)*step,math.floor(y1/step)*step+1,step):
        _,y=to_px(x0,north)
        grid_ops.append(((mx,y),(mx+mw,y)))
        line([(mx-sz(.004),y),(mx,y)],accent,thick)
        line([(mx+mw,y),(mx+mw+sz(.004),y)],accent,thick)
        txt(mx-sz(.006),y,str(north),"tick",accent,"rm")
        txt(mx+mw+sz(.006),y,str(north),"tick",accent,"lm")
    # A true geographic tick is the crossing of a meridian/parallel with
    # the projected rectangle, determined in the actual geographic datum.
    gb=p["quad"] if p["quad"] else bounds([transform(proj_to_geo,x,y) for x,y in edge_samples(p["projected_bbox"])])
    gstep=next(k for k in (1/60,2/60,5/60,10/60,.25,.5,1,2,5,10) if k>=max(gb[2]-gb[0],gb[3]-gb[1])/8)
    def deg(v,axis): return f"{abs(v):.4f}°"+(("E" if v>=0 else "W") if axis==0 else ("N" if v>=0 else "S"))
    def crossing(axis,v):
        # A geographic series has actual meridian/parallel edges, not the
        # projected bounding rectangle. Place ticks on its true curved frame.
        if p["quad"]:
            qa,qb,qc,qd=p["quad"]
            if axis==0:
                for lat,dy,anchor in ((qb,1,"mt"),(qd,-1,"mb")):
                    xp,yp=to_px(*transform(geo_to_proj,v,lat))
                    line([(xp,yp),(xp,yp+dy*sz(.003))],ink,thin)
                    txt(xp,yp+dy*sz(.020),deg(v,axis),"small",ink,anchor)
            else:
                for lon,dx,anchor in ((qa,1,"lt"),(qc,-1,"rt")):
                    xp,yp=to_px(*transform(geo_to_proj,lon,v))
                    line([(xp,yp),(xp+dx*sz(.003),yp)],ink,thin)
                    txt(xp+dx*sz(.004),yp-sz(.007),deg(v,axis),"small",ink,anchor,thin)
            return
        # Use linear interpolation on dense points along the actual frame.
        edges=[((x0,y0),(x1,y0)),((x0,y1),(x1,y1)),((x0,y0),(x0,y1)),((x1,y0),(x1,y1))]
        for side,(a,b) in enumerate(edges):
            if (axis==0 and side>1) or (axis==1 and side<2): continue
            prev=a; gprev=transform(proj_to_geo,*a)[axis]
            for i in range(1,129):
                cur=(a[0]+(b[0]-a[0])*i/128,a[1]+(b[1]-a[1])*i/128)
                gv=transform(proj_to_geo,*cur)[axis]
                if (gprev-v)*(gv-v)<=0 and gv!=gprev:
                    t=(v-gprev)/(gv-gprev)
                    xp,yp=to_px(prev[0]+(cur[0]-prev[0])*t,prev[1]+(cur[1]-prev[1])*t)
                    if side==0:
                        line([(xp,yp),(xp,yp+sz(.003))],ink,thin)
                        txt(xp,yp+sz(.020),deg(v,axis),"small",ink,"mt")
                    elif side==1:
                        line([(xp,yp),(xp,yp-sz(.003))],ink,thin)
                        txt(xp,yp-sz(.020),deg(v,axis),"small",ink,"mb")
                    # East/west side geographic labels are inward near the
                    # border, so don't overlap full northing metre numbers.
                    elif side==2:
                        line([(xp,yp),(xp+sz(.003),yp)],ink,thin)
                        txt(xp+sz(.004),yp-sz(.007),deg(v,axis),"small",ink,"lt",thin)
                    else:
                        line([(xp,yp),(xp-sz(.003),yp)],ink,thin)
                        txt(xp-sz(.004),yp-sz(.007),deg(v,axis),"small",ink,"rt",thin)
                    break
                prev,gprev=cur,gv
    for axis in (0,1):
        for i in range(math.ceil(gb[axis]/gstep),math.floor(gb[axis+2]/gstep)+1):
            crossing(axis,i*gstep)
    rect((mx,my,mx+mw,my+mh),None,ink,thick)
    if quadpoly:
        line(quadpoly+[quadpoly[0]],ink,thick)
        # Outer decorative neatline follows the actual geographic quadrangle.
        cx,cy=mx+mw/2,my+mh/2;factor=1+2*sz(.0015)/min(mw,mh)
        outer=[(cx+(x-cx)*factor,cy+(y-cy)*factor) for x,y in quadpoly]
        line(outer+[outer[0]],ink,thin)
    else:
        gap=sz(.0015);rect((mx-gap,my-gap,mx+mw+gap,my+mh+gap),None,ink,thin)
    # Actual quadrangle corners: anchor inward, use a pale halo, and suppress
    # duplicate corner text if an adjacent tick already occupies the lane.
    if p["quad"]:
        qa,qb,qc,qd=p["quad"]
        for x,y,anchor,dx,dy in ((qa,qb,"lb",1,-1),(qc,qb,"rb",-1,-1),(qc,qd,"rt",-1,1),(qa,qd,"lt",1,1)):
            xp,yp=to_px(*transform(geo_to_proj,x,y))
            txt(xp+dx*sz(.005),yp+dy*sz(.005),deg(x,0)+" "+deg(y,1),"small",ink,anchor,thin)
    # Actual civil collar. Each template uses its own arrangement; optional
    # source/contour/magnetic fields are omitted entirely when absent.
    orient=orientation(p);mag=orient["magnetic"]
    provenance=req.get("source_provenance") or {}
    stamp=provenance.get("replication_timestamp")
    if stamp:
        try:datetime.fromisoformat(stamp.replace("Z","+00:00"))
        except (ValueError,TypeError):stamp=None
    records=req.get("contours") or []
    intervals=sorted({r["interval_m"] for r in records if isinstance(r.get("interval_m"),(int,float)) and 1<=r["interval_m"]<=1000})
    declared_datums={r.get("vertical_datum") for r in records}
    datum=next(iter(declared_datums)) if len(declared_datums)==1 and None not in declared_datums else None
    scale_text=f"1 : {p['scale']:,}".replace(","," ")
    foot=int(n*.875)
    def row(x,y,text,width=.26,font="footnote",fill=ink,anchor="lt"):
        return txt(n*x,n*y,fit(text,font,n*width),font,fill,anchor)
    def heading(x,text,width=.26):
        row(x,.875,text,width,"heading",accent)
    def angle(v):
        return f"{v:+.2f}°"
    def metric_limit(width):
        m=max(.001,min(p["ground_width_m"]/3,n*width*mpp))
        return max((k*10**power for power in range(-3,9) for k in (1,2,5) if k*10**power<=m),default=m)
    def scale_bar(x,y,length_m,label,maxwidth=.24):
        width=length_m/mpp
        # exact length in projected metres; never stretch to match a design.
        if width>n*maxwidth+1e-6:return
        left=n*x;top=n*y;h=max(3,n*.0048)
        for i in range(4):rect((left+i*width/4,top,left+(i+1)*width/4,top+h),ink if i%2==0 else paper,ink,thin)
        txt(left,top+h+sz(.003),"0","micro",ink,"mt")
        txt(left+width,top+h+sz(.003),label,"micro",ink,"mt")
    def metric_bar(x,y,width=.23):
        length=metric_limit(width)
        label=f"{length/1000:g} км" if length>=1000 and sov else (f"{length/1000:g} km" if length>=1000 else f"{length:g} "+("м" if sov else "m"))
        scale_bar(x,y,length,label,width)
    def imperial_bar(x,y,width=.23):
        limit=n*width*mpp
        if limit>=1609.344:
            v=max(k*10**power for power in range(-2,6) for k in (1,2,5) if k*10**power*1609.344<=limit)
            scale_bar(x,y,v*1609.344,f"{v:g} mi",width)
        else:
            v=max(k*10**power for power in range(-2,8) for k in (1,2,5) if k*10**power*.3048<=limit)
            scale_bar(x,y,v*.3048,f"{v:g} ft",width)
    def arrow(cx,cy,angle_deg,colour,dashed=False,length=None):
        a=math.radians(angle_deg);length=length or n*.041
        dx,dy=math.sin(a)*length,-math.cos(a)*length
        t=(cx+dx,cy+dy)
        if dashed:
            for i in range(4):
                first=i/4;last=first+.15
                line([(cx+dx*first,cy+dy*first),(cx+dx*last,cy+dy*last)],colour,thin)
        else:line([(cx,cy),t],colour,thick)
        h=n*.006;w=n*.003
        back=(t[0]-h*math.sin(a),t[1]+h*math.cos(a))
        line([(back[0]-w*math.cos(a),back[1]-w*math.sin(a)),t,(back[0]+w*math.cos(a),back[1]+w*math.sin(a))],colour,thin)
    def north_panel(x,diagram_x,rus=False):
        heading(x,"Ориентирование" if rus else "North directions",.21)
        row(x,.891,("Сближение γ " if rus else "Grid convergence γ ")+angle(orient["convergence_deg"]),.215)
        if mag["available"]:
            row(x,.904,("Склонение δ " if rus else "Magnetic decl. δ ")+angle(mag["declination_deg"])+f" ±{mag['uncertainty_deg']:.2f}°",.215)
            if mag["next_year_change_deg"] is not None:row(x,.916,("Прогноз Δδ / год " if rus else "Next year Δδ ")+angle(mag["next_year_change_deg"]),.215)
            row(x,.928,f"WMM2025 • {mag['date']}",.215)
            row(x,.940,("h=0 м WGS84, эллипсоид" if rus else "h=0 m WGS84 ellipsoid"),.215,"micro")
        else:
            row(x,.904,("Истинный север: " if rus else "True north from grid: ")+angle(orient["true_north_clockwise_from_grid_deg"]),.215)
        # Actual centre used for convergence and model; not a claimed survey.
        wl,wa=orient["center_wgs84"]
        row(x,.952 if mag["available"] else .918,f"{wa:.4f}°, {wl:.4f}° WGS84",.215,"micro")
        cx=n*diagram_x
        wide=mag["available"] and abs(mag["grid_direction_deg"])>45
        cy=n*(.927 if wide else .949);length=n*(.022 if wide else .041)
        arrow(cx,cy,0,(90,90,90),True,length)
        arrow(cx,cy,orient["true_north_clockwise_from_grid_deg"],ink,False,length)
        if mag["available"]:arrow(cx,cy,mag["grid_direction_deg"],accent,False,length)
        row(diagram_x-.031,.892,"И" if rus else "TN",.026,"micro",ink,"mt")
        row(diagram_x,.892,"С" if rus else "GN",.026,"micro",(90,90,90),"mt")
        if mag["available"]:row(diagram_x+.031,.892,"М" if rus else "MN",.026,"micro",accent,"mt")
    def source_panel(x,width=.25,y=.875):
        # Only the actual verified source vintage is printed. Digest,
        # importer/backend details and catalogue aliases stay in metadata.
        if not stamp:return
        heading_text="Сведения об источнике" if sov else ("Map source" if usa else "Source cartographique")
        row(x,y,heading_text,width,"heading",accent)
        dt=datetime.fromisoformat(stamp.replace("Z","+00:00"))
        vintage=dt.strftime("%Y-%m-%d %H:%M UTC")
        row(x,y+.017,("Снимок данных: " if sov else "Data snapshot: ")+vintage,width,"footnote")
        return y+.030
    def contour_rows(x,y,width=.25):
        # Only actual uniform source metadata; omit unknown datum completely.
        if intervals:
            values=", ".join(f"{i:g}" for i in intervals)
            row(x,y,("Сечение горизонталей: " if sov else "Contour interval: ")+values+(" м" if sov else " m"),width,"micro")
            y+=.012
        if datum:
            row(x,y,("Высоты: " if sov else "Vertical datum: ")+datum,width,"micro")
    def slope_chart(x,y,width=.23,height=.035):
        if len(intervals)!=1:return
        # Horizontal spacing d=interval/tan(slope) in metres, not terrain
        # slope measurements. Axis is logarithmic so the small chart remains
        # legible at the selected paper resolution.
        interval=intervals[0];angles=(1,2,3,5,10,20)
        distances=[interval/math.tan(math.radians(v)) for v in angles]
        left,top=n*x,n*y;ww,hh=n*width,n*height
        lo,hi=math.log10(distances[-1]),math.log10(distances[0])
        coords=[(left+i*ww/(len(angles)-1),top+hh*(1-(math.log10(d)-lo)/(hi-lo))) for i,d in enumerate(distances)]
        line([(left,top),(left,top+hh),(left+ww,top+hh)],ink,thin);line(coords,accent,thick)
        for i,v in enumerate(angles):txt(left+i*ww/(len(angles)-1),top+hh+sz(.002),str(v)+"°","micro",ink,"mt")
        txt(left+ww/2,top-sz(.002),fit("Заложения, м (лог.)" if sov else "Contour spacing m (log)","micro",ww),"micro",ink,"mb")
    def adjacent_diagram(x,y):
        if not p["quad"]:return
        qa,qb,qc,qd=p["quad"];dx=qc-qa;dy=qd-qb
        left,top=n*x,n*y;side=n*.017
        for r in range(3):
            for col in range(3):
                rect((left+col*side,top+r*side,left+(col+1)*side,top+(r+1)*side),
                     (214,226,217) if (r,col)==(1,1) else paper,ink,thin)
        row(x+.061,y,"Adjoining geographic cells",.18,"micro")
        # Cell centre coordinates are actual indexing, not fabricated names.
        row(x+.061,y+.014,deg((qa+qc)/2,0)+", "+deg((qb+qd)/2,1),.16,"micro")
    if sov:
        north_panel(.055,.302,True)
        centre=.50 if stamp or intervals else .67
        row(centre,.875,scale_text,.28,"heading",accent,"mt")
        row(centre,.892,f"В 1 см {p['scale']/100:g} м",.28,"footnote",ink,"mt")
        metric_bar(centre-.115,.910,.23)
        contour_rows(centre-.115,.936,.24)
        source_panel(.69,.26)
        if len(intervals)==1:slope_chart(.72,.920,.18,.026)
    elif usa:
        north_panel(.055,.302)
        centre=.50 if stamp or p["quad"] or intervals else .67
        row(centre,.875,scale_text,.28,"heading",accent,"mt")
        metric_bar(centre-.115,.894,.23);imperial_bar(centre-.115,.921,.23);contour_rows(centre-.115,.946,.24)
        ry=source_panel(.69,.27)
        if p["quad"]:adjacent_diagram(.70,.923 if ry else .900)
    else:
        heading(.055,"Échelle / Scale",.25)
        row(.055,.892,scale_text,.25,"heading",accent)
        row(.055,.913,f"1 cm = {p['scale']/100:g} m",.25,"footnote")
        metric_bar(.055,.931,.23)
        north_panel(.37 if stamp or intervals else .50,.617 if stamp or intervals else .747)
        source_panel(.72,.25)
        contour_rows(.72,.938,.25)
    notice="Гражданское оформление · не официальное издание" if sov else ("US-inspired civilian collar · not an official USGS product" if usa else "IGN-inspired metric collar · not an official national sheet")
    if p["warning"]:notice+=" • geographic adaptation"
    txt(n//2,int(n*.977),fit(notice,"micro",n*.94),"micro",ink,"mb")
    source=req.get("attribution")
    if source:
        # Preserve the complete attribution in metadata; the known example
        # does not need to print its non-data relief status in the collar.
        displayed=source.removesuffix(" Рельеф не подключён.")
        txt(n//2,int(n*.994),fit(displayed,"micro",n*.96),"micro",ink,"mb")
    if req.get("output_format")=="pdf":
        write_sheet_pdf(p,req,d,ops,grid_ops,quadpoly,fonts,metrics,paper,grid,ink,accent,label,thin)
        d=None
        return
    # Each strip contains at most 64×10000×4 bytes for image data.
    with open("sheet.png","wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n")
        png_chunk(f,b"IHDR",struct.pack(">IIBBBBB",n,n,8,2,0,0,0))
        ppm=round(p["dpi"]/.0254);png_chunk(f,b"pHYs",struct.pack(">IIB",ppm,ppm,1))
        meta=dict(p,legend=req["legend"],attribution=req.get("attribution"),title=label,
                  notes="Civilian layout. No elevation data implied. Map scale is projected, not uniform geodesic scale.",
                  orientation=orient,source_provenance=req.get("source_provenance"),contours=records,
                  contour_interval_m=intervals[0] if len(intervals)==1 else None,vertical_datum=datum,
                  layout_text_boxes=text_boxes,layout_texts=text_lines,layout_labels_omitted=omitted)
        png_chunk(f,b"iTXt",b"Map sheet\0\0\0\0\0"+json.dumps(meta,ensure_ascii=False,separators=(",",":")).encode())
        compressor=zlib.compressobj(5)
        for sy in range(0,n,64):
            sh=min(64,n-sy); im=Image.new("RGB",(n,sh),paper)
            top=max(sy,my); bottom=min(sy+sh,my+mh)
            if bottom>top:
                raw=d.ReadRaster(0,top-my,mw,bottom-top,buf_type=gdal.GDT_Byte,band_list=[1,2,3,4],buf_pixel_space=4,buf_line_space=4*mw,buf_band_space=1)
                m=Image.frombytes("RGBA",(mw,bottom-top),bytes(raw))
                im.paste(m,(mx,top-sy),m.getchannel("A"))
                layer=Image.new("RGBA",(n,sh),(0,0,0,0)); draw=ImageDraw.Draw(layer)
                for a,b in grid_ops:draw.line([(a[0],a[1]-sy),(b[0],b[1]-sy)],fill=grid,width=thin)
                mask=Image.new("L",(n,sh),0); md=ImageDraw.Draw(mask)
                if quadpoly:md.polygon([(x,y-sy) for x,y in quadpoly],fill=255)
                else:md.rectangle((mx,my-sy,mx+mw-1,my+mh-1-sy),fill=255)
                im=Image.composite(Image.alpha_composite(im.convert("RGBA"),layer).convert("RGB"),Image.new("RGB",(n,sh),paper),mask)
            dr=ImageDraw.Draw(im)
            for op in ops:
                if op[0]=="line":
                    _,pts,c,w=op
                    if min(y for x,y in pts)-w<=sy+sh and max(y for x,y in pts)+w>=sy:dr.line([(x,y-sy) for x,y in pts],fill=c,width=w)
                elif op[0]=="rect":
                    _,(a,b,c,e),fill,outline,w=op
                    if b-w<=sy+sh and e+w>=sy:dr.rectangle((a,b-sy,c,e-sy),fill=fill,outline=outline,width=w)
                else:
                    _,x,y,t,fo,c,anchor,halo=op
                    if y-fonts[fo].size*2<=sy+sh and y+fonts[fo].size*2>=sy:dr.text((x,y-sy),t,font=fonts[fo],fill=c,anchor=anchor,stroke_width=halo,stroke_fill=paper)
            # Filter 0 keeps the same PNG bytes without allocating per-row
            # copies of the bounded RGB strip.
            chunk=compressor.compress(png_filter0_rows(im.tobytes(),n*3,sh))
            if chunk:png_chunk(f,b"IDAT",chunk)
        chunk=compressor.flush()
        if chunk:png_chunk(f,b"IDAT",chunk)
        png_chunk(f,b"IEND",b"")
    d=None

def write_wms(req):
    # The VRT contains final native composite tiles; no map collar, no
    # geodetic reprojection/axis change. GDAL maps requested BBOX to exact
    # output pixel centres; the source has an extra one-pixel crop gutter.
    p=req["plan"];vrt(p)
    _,_,w,h=p["map_rect"];d=gdal.Open("map.tif")
    with open("map.png","wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n")
        png_chunk(f,b"IHDR",struct.pack(">IIBBBBB",w,h,8,6,0,0,0))
        meta=dict(crs=p["crs"],bbox=p["projected_bbox"],width=w,height=h,
                  source_zoom=p["source_zoom"],tile_count=req["tile_count"],scale_denominator=req["scale"])
        png_chunk(f,b"iTXt",b"WMS extent\0\0\0\0\0"+json.dumps(meta,separators=(",",":")).encode())
        compressor=zlib.compressobj(5)
        for sy in range(0,h,64):
            sh=min(64,h-sy)
            raw=d.ReadRaster(0,sy,w,sh,buf_type=gdal.GDT_Byte,band_list=[1,2,3,4],buf_pixel_space=4,buf_line_space=4*w,buf_band_space=1)
            if req["transparent"]:
                # GDAL already returned interleaved RGBA8. Preserve all four
                # channels (including hidden RGB) without a Pillow round-trip.
                chunk=compressor.compress(png_filter0_rows(raw,w*4,sh))
            else:
                im=Image.frombytes("RGBA",(w,sh),bytes(raw))
                im=Image.alpha_composite(Image.new("RGBA",(w,sh),tuple(req["background"])+(255,)),im)
                data=im.tobytes();stride=w*4
                chunk=compressor.compress(b"".join(b"\0"+data[i:i+stride] for i in range(0,len(data),stride)))
            if chunk:png_chunk(f,b"IDAT",chunk)
        chunk=compressor.flush()
        if chunk:png_chunk(f,b"IDAT",chunk)
        png_chunk(f,b"IEND",b"")
    d=None

if __name__=="__main__":
    try:
        mode=sys.argv[1]
        if mode=="check":print("ok")
        elif mode=="check_pdf":
            import cairo
            if not cairo.HAS_PDF_SURFACE:raise ValueError("PDF backend unavailable")
            print("ok")
        elif mode=="orientation_check":orientation_selftest()
        elif mode=="plan":print(json.dumps(plan(json.load(sys.stdin)),ensure_ascii=False))
        elif mode=="registry":print(json.dumps(registry(),ensure_ascii=False))
        elif mode=="wms_plan":print(json.dumps(wms_plan(json.load(sys.stdin)),ensure_ascii=False))
        elif mode=="projected_info":
            req=json.load(sys.stdin);code=parse_crs(req["crs"]);bb=req["bbox"]
            plan=native_projection_plan(code,bb,req["width"],req["height"])
            x,y=req["point"];dx,dy=req["resolution"]
            if not bb[0]<=x<=bb[2] or not bb[1]<=y<=bb[3]:raise ValueError("Pixel is outside map")
            t=tx(srs(code),srs(3857));p=transform(t,x,y)
            # Local output-pixel resolution for geometry tolerance; projected
            # map location itself is exact, not a Mercator BBOX approximation.
            q=transform(t,x+(dx if x+dx<=bb[2] else -dx),y);r=transform(t,x,y+(dy if y+dy<=bb[3] else -dy))
            a=math.hypot(q[0]-p[0],q[1]-p[1]);b=math.hypot(r[0]-p[0],r[1]-p[1]);print(json.dumps(dict(plan=plan,point=p,resolution=[a,b])))
        elif mode=="projected_plan":
            req=json.load(sys.stdin);print(json.dumps(native_projection_plan(parse_crs(req["crs"]),req["bbox"],req["width"],req["height"]),ensure_ascii=False))
        elif mode=="render":
            req=json.load(sys.stdin);write_sheet(req["plan"],req)
        elif mode=="wms":write_wms(json.load(sys.stdin))
        else:raise ValueError("Invalid mode")
    except (ValueError,RuntimeError) as e:
        print(str(e)[:500],file=sys.stderr);sys.exit(2)
