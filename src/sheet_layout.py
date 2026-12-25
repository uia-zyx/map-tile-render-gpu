"""Civil map-sheet projection/layout helper. Invoked by the Rust operator API,
not as an exposed CGI. Only fixed EPSG IDs and relative temporary files.
A disk-backed GDAL VRT + warped TIFF and short Pillow strips keep 100MP
exports from requiring a full-page RGBA allocation."""
import json, math, sys, struct, zlib, binascii, os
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

def in_area(s, lon, lat):
    a = s.GetAreaOfUse()
    return a and a.west_lon_degree <= lon <= a.east_lon_degree and a.south_lat_degree <= lat <= a.north_lat_degree

def choose_crs(template, lon, lat):
    zone = min(60, max(1, int((lon+180)//6)+1))
    wgs = (32600 if lat >= 0 else 32700) + zone
    if template == "soviet":
        z = int(lon//6)+1
        if not 1 <= z <= 32:
            raise ValueError("SK-42 Gauss-Kruger zone is unavailable here")
        code = 28400+z
        if not in_area(srs(code), lon, lat):
            raise ValueError("Centre lies outside the EPSG area of the SK-42 zone")
        return code, ""
    if template == "european":
        if lat >= 0 and 1 <= zone <= 60:
            try:
                code = 25800+zone
                if in_area(srs(code), lon, lat):
                    return code, ""
            except Exception:
                pass
        return wgs, "European metric layout adapted to WGS 84 / UTM outside registered ETRS89 coverage."
    if template == "american":
        if -168 <= lon <= -52 and 15 <= lat <= 72:
            try:
                code = 26900+zone
                if in_area(srs(code), lon, lat):
                    return code, "Civilian 7.5-minute sheet inspired by USGS; not an official USGS map."
            except Exception:
                pass
        return wgs, "7.5-minute format adapted to WGS 84 / UTM outside NAD83 coverage; not an official USGS map."
    raise ValueError("Unknown template")

def edge_samples(bbox, steps=32):
    x0,y0,x1,y1=bbox
    return [(x0+(x1-x0)*i/steps,y) for i in range(steps+1) for y in (y0,y1)]+[(x,y0+(y1-y0)*i/steps) for i in range(1,steps) for x in (x0,x1)]

def ring(bbox, steps=64):
    x0,y0,x1,y1=bbox
    return [(x0+(x1-x0)*i/steps,y0) for i in range(steps)]+[(x1,y0+(y1-y0)*i/steps) for i in range(steps)]+[(x1-(x1-x0)*i/steps,y1) for i in range(steps)]+[(x0,y1-(y1-y0)*i/steps) for i in range(steps)]

def bounds(points):
    return [min(p[0] for p in points),min(p[1] for p in points),max(p[0] for p in points),max(p[1] for p in points)]

def plan(req):
    lon, lat = req["center"]
    n, dpi, scale = req["pixels"], req["dpi"], req["scale"]
    code, warning = choose_crs(req["template"],lon,lat)
    target=srs(code); geo=target.CloneGeogCS(); geo.SetAxisMappingStrategy(osr.OAMS_TRADITIONAL_GIS_ORDER)
    merc=srs(3857); wgs=srs(4326)
    wgs_to_proj=tx(wgs,target); proj_to_merc=tx(target,merc); proj_to_wgs=tx(target,wgs)
    gx,gy=transform(wgs_to_proj,lon,lat)
    mpp=scale*.0254/dpi
    # Pixel dimensions preserve exact physical scale, no stretching. After a
    # quadrangle fit, extra paper remains outside the map, never as stretched pixels.
    maxw, maxh=int(n*.84),int(n*.72)
    quad=None
    if req["template"]=="american":
        glon,glat=transform(tx(wgs,geo),lon,lat)
        a,b=math.floor(glon*8)/8,math.floor(glat*8)/8
        quad=[a,b,a+.125,b+.125]
        qp=[transform(tx(geo,target),x,y) for x,y in ring(quad)]
        qbox=bounds(qp)
        gx,gy=(qbox[0]+qbox[2])/2,(qbox[1]+qbox[3])/2
        w,h=math.ceil((qbox[2]-qbox[0])/mpp),math.ceil((qbox[3]-qbox[1])/mpp)
        if w>maxw or h>maxh:
            raise ValueError("7.5-minute quadrangle does not fit the page at selected scale/DPI; increase pixels or lower DPI")
    else:
        w,h=maxw,maxh
    bb=[gx-w*mpp/2,gy-h*mpp/2,gx+w*mpp/2,gy+h*mpp/2]
    corners=[transform(proj_to_wgs,x,y) for x,y in edge_samples(bb)]
    if not all(-179.999 < x < 179.999 and -80 < y < 83.99 for x,y in corners):
        raise ValueError("Sheet crosses the dateline or supported Mercator latitude")
    if max(x for x,y in corners)-min(x for x,y in corners)>30:
        raise ValueError("Sheet crosses an unsupported discontinuity")
    # Refuse extrapolation beyond EPSG area. The registry bounding box is
    # necessary but not a claim of national coverage or surveying accuracy.
    if not all(in_area(target,x,y) for x,y in corners):
        raise ValueError("Sheet crosses the registered projection extent; select a smaller extent or a different centre")
    mercbb=bounds([transform(proj_to_merc,x,y) for x,y in edge_samples(bb)])
    # Sample the local Jacobian over the complete map. The minimum singular
    # value bounds source pixels needed per projected target pixel under local
    # rotation/scale; use a safety cushion. Never intentionally upscale.
    minimum=float("inf")
    for i in range(9):
        for j in range(9):
            x=bb[0]+(bb[2]-bb[0])*i/8
            y=bb[1]+(bb[3]-bb[1])*j/8
            p=transform(proj_to_merc,x,y); q=transform(proj_to_merc,x+mpp,y); r=transform(proj_to_merc,x,y+mpp)
            a,b=q[0]-p[0],r[0]-p[0]; c,d=q[1]-p[1],r[1]-p[1]
            t=a*a+b*b+c*c+d*d; det=(a*d-b*c)**2
            sigma=math.sqrt(max(0,(t-math.sqrt(max(0,t*t-4*det)))/2))
            minimum=min(minimum,sigma)
    z=max(0,math.ceil(math.log2(2*ORIGIN/(256*minimum*.995))-1e-10))
    if z>MAX_ZOOM:
        raise ValueError("Required source resolution exceeds maximum XYZ zoom")
    span=2*ORIGIN/(2**z); res=span/256
    x0=math.floor((mercbb[0]+ORIGIN)/span-res/span*2)
    x1=math.floor((mercbb[2]+ORIGIN)/span+res/span*2)
    y0=math.floor((ORIGIN-mercbb[3])/span-res/span*2)
    y1=math.floor((ORIGIN-mercbb[1])/span+res/span*2)
    if min(x0,y0)<0 or max(x1,y1)>=2**z:
        raise ValueError("Sheet exceeds valid XYZ coverage")
    count=(x1-x0+1)*(y1-y0+1)
    if count>MAX_TILES:
        raise ValueError(f"Native source needs {count} tiles, limit {MAX_TILES}; choose a smaller sheet")
    rect=[(n-w)//2,int(n*.12)+(maxh-h)//2,w,h]
    return dict(template=req["template"],crs=f"EPSG:{code}",projection=target.GetName(),scale=scale,dpi=dpi,pixels=n,
                map_rect=rect,projected_bbox=bb,ground_width_m=w*mpp,ground_height_m=h*mpp,
                source_zoom=z,tile_count=count,tile_range=[x0,y0,x1,y1],warning=warning,quad=quad,
                grid_units="metres",geographic_crs=geo.GetName(),mpp=mpp,source_mercator_mpp=res)

def vrt(p):
    z=p["source_zoom"]; x0,y0,x1,y1=p["tile_range"]
    span=2*ORIGIN/(2**z); res=span/256
    w,h=(x1-x0+1)*256,(y1-y0+1)*256
    parts=[f'<VRTDataset rasterXSize="{w}" rasterYSize="{h}"><SRS>EPSG:3857</SRS><GeoTransform>{-ORIGIN+x0*span},{res},0,{ORIGIN-y0*span},0,{-res}</GeoTransform>']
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
        ("title",serif if sov else bold_path,.034),("heading",bold_path,.018),("body",font_path,.012),
        ("small",font_path,.009),("tick",font_path,.010)]}
    # Layout instructions retained as ordinary drawing operations, re-evaluated
    # against each strip. Grid sits over actual reprojected pixels, not on a
    # pretending-to-be-geographic background.
    ops=[]
    def line(points,fill=ink,width=1): ops.append(("line",points,fill,width))
    def rect(b,fill=None,outline=ink,width=1): ops.append(("rect",b,fill,outline,width))
    def txt(x,y,text,font="body",fill=ink,anchor="lt"): ops.append(("text",x,y,str(text),font,fill,anchor))
    thick=max(1,n//1800); thin=max(1,n//3500)
    label=req.get("title") or ("Гражданский топографический лист" if sov else ("European metric topographic sheet" if not usa else "Civil topographic quadrangle"))
    display_label=label
    while display_label and fonts["title"].getlength(display_label)>n*.84:display_label=display_label[:-1]
    txt(n//2,int(n*.031),display_label,"title",accent,"mt")
    txt(n//2,int(n*.073),f"1 : {p['scale']:,}".replace(","," ")+"  •  "+p["projection"],"heading",ink,"mt")
    txt(n//2,int(n*.095),p["crs"]+"  |  "+p["geographic_crs"]+"  |  "+str(p["dpi"])+" dpi","small",ink,"mt")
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
    gb=bounds([transform(proj_to_geo,x,y) for x,y in edge_samples(p["projected_bbox"])])
    gstep=next(k for k in (1/60,2/60,5/60,10/60,.25,.5,1,2,5,10) if k>=max(gb[2]-gb[0],gb[3]-gb[1])/8)
    def deg(v,axis): return f"{abs(v):.4f}°"+(("E" if v>=0 else "W") if axis==0 else ("N" if v>=0 else "S"))
    def crossing(axis,v):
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
                    elif side==2: txt(xp+sz(.004),yp-sz(.007),deg(v,axis),"small",ink,"lt")
                    else: txt(xp-sz(.004),yp-sz(.007),deg(v,axis),"small",ink,"rt")
                    break
                prev,gprev=cur,gv
    for axis in (0,1):
        for i in range(math.ceil(gb[axis]/gstep),math.floor(gb[axis+2]/gstep)+1):
            crossing(axis,i*gstep)
    rect((mx,my,mx+mw,my+mh),None,ink,thick)
    if quadpoly:line(quadpoly+[quadpoly[0]],ink,thick)
    # Label the actual quadrangle vertices (geographic datum is printed).
    if p["quad"]:
        for x,y in ((p["quad"][0],p["quad"][1]),(p["quad"][2],p["quad"][1]),(p["quad"][2],p["quad"][3]),(p["quad"][0],p["quad"][3])):
            xp,yp=to_px(*transform(geo_to_proj,x,y))
            txt(xp,yp,deg(x,0)+" "+deg(y,1),"small",ink,"mm")
    foot=int(n*.887)
    txt(n*.08,foot,"Масштаб по проекции" if sov else "Projected scale", "heading",accent)
    bar_step=nice_step(p["ground_width_m"]/3)
    bar=bar_step/mpp; left=n*.08; top=foot+sz(.029)
    for i in range(4):rect((left+i*bar/4,top,left+(i+1)*bar/4,top+sz(.008)),ink if i%2==0 else paper,ink,thin)
    txt(left,top+sz(.012),"0","small",ink,"mt");txt(left+bar,top+sz(.012),f"{bar_step/1000:g} km","small",ink,"mt")
    txt(n*.08,foot+sz(.061),f"Grid {step:g} m | native XYZ z{p['source_zoom']}","small")
    # North arrow explicitly grid north; true north can differ.
    nx=n*.44; ny=foot+sz(.058)
    line([(nx,ny),(nx,ny-sz(.043)),(nx-sz(.008),ny-sz(.030))],accent,thick)
    line([(nx,ny-sz(.043)),(nx+sz(.008),ny-sz(.030))],accent,thick)
    txt(nx,ny+sz(.006),"Grid N","small",accent,"mt")
    txt(n*.51,foot,"Слои" if sov else "Map layers","heading",accent)
    # Legend is literal selected configured layer titles, not invented symbols
    # or unverified feature counts. Show swatches from configured styles.
    layers=req["legend"]
    for i,layer in enumerate(layers):
        col=i//6; row=i%6
        if col>=3: break
        lx=n*.51+col*n*.142; ly=foot+sz(.023)+row*sz(.012)
        marker=layer.get("feature_fill") or {}
        values=list(marker.get("categories",{}).values())
        # Categorical style sample: all configured colors in metadata; up to
        # six swatches in the small printed layer key. No claim of occurrence.
        if values:
            vals=values[:6]; sw=sz(.008)/len(vals)
            for k,rgba in enumerate(vals):
                alpha=rgba[3]*layer.get("opacity",1)
                rgb=tuple(round(255*(1-alpha)+255*rgba[c]*alpha) for c in range(3))
                rect((lx+k*sw,ly+sz(.001),lx+(k+1)*sw,ly+sz(.008)),rgb,ink,thin)
        elif any(k in layer["id"] for k in ("road","stream","rail","line","path","barrier","boundary")) and "stroke" in layer:
            rgba=layer["stroke"];alpha=rgba[3]*layer.get("opacity",1)
            rgb=tuple(round(255*(1-alpha)+255*rgba[c]*alpha) for c in range(3))
            line([(lx,ly+sz(.005)),(lx+sz(.008),ly+sz(.005))],rgb,thick)
        else:
            rgba=layer["color"]; rgb=tuple(round(255*(1-rgba[3])+255*rgba[c]*rgba[3]) for c in range(3))
            rect((lx,ly+sz(.001),lx+sz(.008),ly+sz(.008)),rgb,ink,thin)
        title=layer["title"]
        limit=n*.128
        while title and fonts["small"].getlength(title)>limit:title=title[:-1]
        txt(lx+sz(.010),ly,title,"small")
    if len(layers)>18:txt(n*.51,foot+sz(.096),f"+ {len(layers)-18} more layers (full metadata in PNG)","small")
    source=req.get("attribution") or "Source attribution not configured"
    while source and fonts["small"].getlength(source)>n*.84:source=source[:-1]
    txt(n//2,int(n*.984),source,"small",ink,"mb")
    notice="Civilian inspired layout • not an official/historical product"
    if p["warning"]:notice+=" • geographic adaptation"
    txt(n//2,int(n*.969),notice,"small",ink,"mb")
    # Each strip contains at most 64×10000×4 bytes for image data.
    with open("sheet.png","wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n")
        png_chunk(f,b"IHDR",struct.pack(">IIBBBBB",n,n,8,2,0,0,0))
        ppm=round(p["dpi"]/.0254);png_chunk(f,b"pHYs",struct.pack(">IIB",ppm,ppm,1))
        meta=dict(p,legend=req["legend"],attribution=req.get("attribution"),title=label,
                  notes="Civilian layout. No elevation data implied. Map scale is projected, not uniform geodesic scale.")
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
                    _,x,y,t,fo,c,anchor=op
                    if y-fonts[fo].size*2<=sy+sh and y+fonts[fo].size*2>=sy:dr.text((x,y-sy),t,font=fonts[fo],fill=c,anchor=anchor)
            # Numpy isn't needed; use the C implementation of byte slicing
            # plus compress raw rows. Filter 0 avoids slow per-byte Python.
            data=im.tobytes(); stride=n*3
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
        elif mode=="plan":print(json.dumps(plan(json.load(sys.stdin)),ensure_ascii=False))
        elif mode=="render":
            req=json.load(sys.stdin);write_sheet(req["plan"],req)
        else:raise ValueError("Invalid mode")
    except (ValueError,RuntimeError) as e:
        print(str(e)[:500],file=sys.stderr);sys.exit(2)
