//! Native clipped standard MVT 2.1 using geozero's ready encoder and the
//! existing system GEOS C API. No GDAL CLI, temp dataset or helper process.
use anyhow::{bail,ensure,Context,Result};
use geojson::{GeoJson,Geometry,Value};
use geozero::{ColumnValue,FeatureProcessor,GeomProcessor,PropertyProcessor,mvt::{MvtWriter,Message,Tile as MvtTile,tile}};
use libloading::Library;
use map_tile_render_gpu::tile::Tile;
use std::{ffi::{c_char,c_int,c_void,CStr,CString},ptr,sync::OnceLock,time::Instant};

const EXTENT:u32=4096;
const BUFFER:i64=1024;
pub(super) const MAX_FEATURES:usize=20_000;
pub(super) const MAX_VERTICES:usize=250_000;
pub(super) const MAX_OUTPUT:usize=map_tile_render_gpu::mvt_decode::MAX_EXPANDED_BYTES;
const MAX_INPUT_BYTES:usize=16*1024*1024;
type Handle=*mut c_void;
struct Api{
    _lib:Library,
    init:unsafe extern "C" fn()->Handle,
    finish:unsafe extern "C" fn(Handle),
    reader:unsafe extern "C" fn(Handle)->Handle,
    reader_free:unsafe extern "C" fn(Handle,Handle),
    read:unsafe extern "C" fn(Handle,Handle,*const c_char)->Handle,
    writer:unsafe extern "C" fn(Handle)->Handle,
    writer_free:unsafe extern "C" fn(Handle,Handle),
    write:unsafe extern "C" fn(Handle,Handle,Handle,c_int)->*mut c_char,
    free_text:unsafe extern "C" fn(Handle,*mut c_void),
    rect:unsafe extern "C" fn(Handle,f64,f64,f64,f64)->Handle,
    intersection:unsafe extern "C" fn(Handle,Handle,Handle)->Handle,
    geom_free:unsafe extern "C" fn(Handle,Handle),
    valid:unsafe extern "C" fn(Handle,Handle)->c_char,
    empty:unsafe extern "C" fn(Handle,Handle)->c_char,
}
impl Api{
    fn load()->Option<Self>{unsafe{
        #[cfg(target_os="linux")]const NAME:&str="libgeos_c.so.1";
        #[cfg(target_os="macos")]const NAME:&str="libgeos_c.dylib";
        #[cfg(target_os="windows")]const NAME:&str="geos_c.dll";
        #[cfg(not(any(target_os="linux",target_os="macos",target_os="windows")))]const NAME:&str="libgeos_c.so";
        let lib=Library::new(NAME).ok()?;
        let version=*lib.get::<unsafe extern "C" fn()->*const c_char>(b"GEOSversion\0").ok()?;
        let p=version();if p.is_null(){return None;}
        let text=CStr::from_ptr(p).to_str().ok()?;let mut v=text.split('.');
        if v.next()?!="3"||!(11..=15).contains(&v.next()?.parse::<u32>().ok()?){return None;}
        macro_rules! sym{($n:literal)=>{*lib.get(concat!($n,"\0").as_bytes()).ok()?}}
        Some(Self{init:sym!("GEOS_init_r"),finish:sym!("GEOS_finish_r"),reader:sym!("GEOSGeoJSONReader_create_r"),reader_free:sym!("GEOSGeoJSONReader_destroy_r"),read:sym!("GEOSGeoJSONReader_readGeometry_r"),writer:sym!("GEOSGeoJSONWriter_create_r"),writer_free:sym!("GEOSGeoJSONWriter_destroy_r"),write:sym!("GEOSGeoJSONWriter_writeGeometry_r"),free_text:sym!("GEOSFree_r"),rect:sym!("GEOSGeom_createRectangle_r"),intersection:sym!("GEOSIntersection_r"),geom_free:sym!("GEOSGeom_destroy_r"),valid:sym!("GEOSisValid_r"),empty:sym!("GEOSisEmpty_r"),_lib:lib})
    }}
}
static API:OnceLock<Option<Api>>=OnceLock::new();
fn api()->Option<&'static Api>{API.get_or_init(Api::load).as_ref()}
pub(super) fn available()->bool{api().is_some()}
struct Clip{a:&'static Api,ctx:Handle,reader:Handle,writer:Handle,rect:Handle}
struct Geom<'a>{clip:&'a Clip,p:Handle}
impl Drop for Geom<'_>{fn drop(&mut self){unsafe{(self.clip.a.geom_free)(self.clip.ctx,self.p);}}}
impl Drop for Clip{fn drop(&mut self){unsafe{
    if !self.rect.is_null(){(self.a.geom_free)(self.ctx,self.rect);}
    if !self.reader.is_null(){(self.a.reader_free)(self.ctx,self.reader);}
    if !self.writer.is_null(){(self.a.writer_free)(self.ctx,self.writer);}
    (self.a.finish)(self.ctx);
}}}
impl Clip{
    fn new(bounds:[f64;4])->Result<Self>{
        let a=api().context("native GEOS MVT clipping unavailable")?;
        unsafe{
            let ctx=(a.init)();ensure!(!ctx.is_null(),"GEOS context unavailable");
            let mut c=Self{a,ctx,reader:ptr::null_mut(),writer:ptr::null_mut(),rect:ptr::null_mut()};
            c.reader=(a.reader)(ctx);c.writer=(a.writer)(ctx);c.rect=(a.rect)(ctx,bounds[0],bounds[1],bounds[2],bounds[3]);
            ensure!(!c.reader.is_null()&&!c.writer.is_null()&&!c.rect.is_null(),"GEOS MVT clipping unavailable");Ok(c)
        }
    }
    fn read(&self,g:&Geometry)->Result<Geom<'_>>{
        let bytes=serde_json::to_vec(g)?;ensure!(bytes.len()<=MAX_INPUT_BYTES,"MVT clipping geometry exceeds byte budget");
        let text=CString::new(bytes)?;
        let p=unsafe{(self.a.read)(self.ctx,self.reader,text.as_ptr())};ensure!(!p.is_null(),"invalid MVT clipping geometry");
        Ok(Geom{clip:self,p})
    }
    fn valid(&self,g:&Geometry)->Result<()>{
        let g=self.read(g)?;
        ensure!(unsafe{(self.a.valid)(self.ctx,g.p)}==1,"MVT polygon topology invalid after quantization");
        Ok(())
    }
    fn intersect(&self,g:&Geometry)->Result<Option<Geometry>>{
        let original=self.read(g)?;
        ensure!(unsafe{(self.a.valid)(self.ctx,original.p)}==1,"invalid source MVT geometry");
        let p=unsafe{(self.a.intersection)(self.ctx,original.p,self.rect)};ensure!(!p.is_null(),"MVT clipping failed");
        let g=Geom{clip:self,p};
        match unsafe{(self.a.empty)(self.ctx,p)}{1=>return Ok(None),0=>{},_=>bail!("MVT clipping geometry invalid")}
        let text=unsafe{(self.a.write)(self.ctx,self.writer,p,-1)};ensure!(!text.is_null(),"MVT clipping output failed");
        let result=unsafe{
            let b=CStr::from_ptr(text).to_bytes();
            let result=if b.len()>MAX_INPUT_BYTES{Err(anyhow::anyhow!("MVT clipped geometry exceeds byte limit"))}else{serde_json::from_slice::<Geometry>(b).map_err(Into::into)};
            (self.a.free_text)(self.ctx,text.cast());result
        };
        drop(g);result.map(Some)
    }
}
#[derive(Default)]
pub(super) struct Budget{vertices:usize,output_vertices:usize,features:usize,attributes:usize,output:usize}
impl Budget{
    fn input(&mut self,n:usize)->Result<()>{
        self.vertices=self.vertices.checked_add(n).context("MVT coordinate count overflow")?;
        ensure!(self.vertices<=MAX_VERTICES,"aggregate MVT input coordinate budget exceeded");Ok(())
    }
    fn feature(&mut self,geometry_count:usize)->Result<()>{
        self.features+=1;self.output_vertices=self.output_vertices.checked_add(geometry_count).context("MVT output coordinate overflow")?;ensure!(self.features<=MAX_FEATURES&&self.output_vertices<=MAX_VERTICES,"aggregate MVT feature/geometry budget exceeded");Ok(())
    }
    fn attribute(&mut self,k:&str,v:&serde_json::Value)->Result<()>{
        self.attributes=self.attributes.checked_add(k.len()+v.to_string().len()+32).context("MVT attribute budget overflow")?;
        ensure!(self.attributes<=2*1024*1024,"aggregate MVT attribute byte budget exceeded");Ok(())
    }
    pub(super) fn layer(&mut self,l:&tile::Layer)->Result<()>{
        self.output=self.output.checked_add(l.encoded_len()+16).context("MVT output budget overflow")?;
        ensure!(self.output<=MAX_OUTPUT,"aggregate MVT output byte budget exceeded");Ok(())
    }
}
fn coords_count(v:&Value)->usize{match v{
    Value::Point(_)=>1,Value::MultiPoint(p)|Value::LineString(p)=>p.len(),
    Value::MultiLineString(p)|Value::Polygon(p)=>p.iter().map(Vec::len).sum(),
    Value::MultiPolygon(p)=>p.iter().flatten().map(Vec::len).sum(),
    Value::GeometryCollection(gs)=>gs.iter().map(|g|coords_count(&g.value)).sum(),
}}
fn in_bbox(v:&Value,b:[f64;4])->bool{
    let inside=|p:&Vec<f64>|p.len()==2&&p.iter().all(|v|v.is_finite())&&p[0]>=b[0]&&p[0]<=b[2]&&p[1]>=b[1]&&p[1]<=b[3];
    match v{
        Value::Point(p)=>inside(p),Value::MultiPoint(p)|Value::LineString(p)=>p.iter().all(inside),
        Value::MultiLineString(p)|Value::Polygon(p)=>p.iter().flatten().all(inside),
        Value::MultiPolygon(p)=>p.iter().flatten().flatten().all(inside),
        Value::GeometryCollection(gs)=>gs.iter().all(|g|in_bbox(&g.value,b))
    }
}
fn quantize(p:&[f64],tile:[f64;4])->Result<Vec<f64>>{
    ensure!(p.len()==2&&p.iter().all(|x|x.is_finite()),"invalid MVT coordinate");
    let scale=f64::from(EXTENT)/(tile[2]-tile[0]);
    let x=((p[0]-tile[0])*scale).round();let y=((tile[3]-p[1])*scale).round();
    let lo=-(BUFFER as f64);let hi=f64::from(EXTENT)+BUFFER as f64;
    ensure!(x>=lo&&x<=hi&&y>=lo&&y<=hi,"clipped MVT coordinate outside buffer");Ok(vec![x,y])
}
fn line(p:&[Vec<f64>],tile:[f64;4])->Result<Vec<Vec<f64>>>{
    let mut result=Vec::new();for p in p{let q=quantize(p,tile)?;if result.last()!=Some(&q){result.push(q);}}
    ensure!(result.len()>=2,"MVT line collapsed at quantization");Ok(result)
}
fn ring(p:&[Vec<f64>],tile:[f64;4],exterior:bool)->Result<Vec<Vec<f64>>>{
    let mut r=line(p,tile)?;if r.first()!=r.last(){r.push(r[0].clone());}
    ensure!(r.len()>=4,"MVT ring collapsed at quantization");
    let area:f64=r.windows(2).map(|p|p[0][0]*p[1][1]-p[1][0]*p[0][1]).sum();
    ensure!(area!=0.,"MVT ring collapsed at quantization");if (area>0.)!=exterior{r.reverse();}Ok(r)
}
fn polygon(p:&[Vec<Vec<f64>>],tile:[f64;4])->Result<Vec<Vec<Vec<f64>>>>{
    ensure!(!p.is_empty(),"MVT polygon missing exterior");
    p.iter().enumerate().map(|(i,r)|ring(r,tile,i==0)).collect()
}
fn flatten(v:Value,kind:u8,out:&mut Vec<Value>)->Result<()>{
    match v{
        Value::GeometryCollection(gs)=>for g in gs{flatten(g.value,kind,out)?;},
        Value::Point(p) if kind==1=>out.push(Value::Point(p)),
        Value::MultiPoint(p) if kind==1=>out.extend(p.into_iter().map(Value::Point)),
        Value::LineString(p) if kind==2=>out.push(Value::LineString(p)),
        Value::MultiLineString(p) if kind==2=>out.extend(p.into_iter().map(Value::LineString)),
        Value::Polygon(p) if kind==3=>out.push(Value::Polygon(p)),
        Value::MultiPolygon(p) if kind==3=>out.extend(p.into_iter().map(Value::Polygon)),
        // GEOS can report only a tangency point/edge on the outer buffer.
        // Lower-dimensional clipping artifacts do not paint the tile.
        Value::Point(_)|Value::MultiPoint(_) if kind>1=>{},
        Value::LineString(_)|Value::MultiLineString(_) if kind>2=>{},
        _=>bail!("unexpected MVT clipped geometry dimension")
    }Ok(())
}
fn emit_line(w:&mut MvtWriter,points:&[Vec<f64>],tagged:bool,index:usize)->Result<()>{
    w.linestring_begin(tagged,points.len(),index)?;
    for (i,p) in points.iter().enumerate(){w.xy(p[0],p[1],i)?;}
    w.linestring_end(tagged,index)?;Ok(())
}
fn emit_polygon(w:&mut MvtWriter,rings:&[Vec<Vec<f64>>])->Result<()>{
    w.polygon_begin(true,rings.len(),0)?;
    for (i,p) in rings.iter().enumerate(){emit_line(w,p,false,i)?;}
    w.polygon_end(true,0)?;Ok(())
}
fn geometry(w:&mut MvtWriter,v:&Value)->Result<()>{
    w.geometry_begin()?;
    match v{
        Value::Point(p)=>{w.point_begin(0)?;w.xy(p[0],p[1],0)?;w.point_end(0)?;},
        Value::LineString(p)=>emit_line(w,p,true,0)?,
        Value::Polygon(p)=>emit_polygon(w,p)?,
        _=>bail!("unexpected quantized MVT part")
    }
    w.geometry_end()?;Ok(())
}
fn properties(w:&mut MvtWriter,props:Option<&geojson::JsonObject>,budget:&mut Budget)->Result<()>{
    w.properties_begin()?;
    if let Some(p)=props{
        for (i,(k,v)) in p.iter().enumerate(){
            use serde_json::Value as J;
            let col=match v{
                J::Null=>continue,
                J::Bool(v)=>ColumnValue::Bool(*v),
                J::String(v)=>{ensure!(v.len()<=2048&&!v.chars().any(char::is_control),"MVT attribute string exceeds budget or contains control characters");ColumnValue::String(v)},
                J::Number(n)=>{if let Some(v)=n.as_i64(){ensure!(v.unsigned_abs()<=9_007_199_254_740_991,"MVT attribute exceeds exact JavaScript integer range");ColumnValue::Long(v)}
                    else if let Some(v)=n.as_u64(){ensure!(v<=9_007_199_254_740_991,"MVT attribute exceeds exact JavaScript integer range");ColumnValue::ULong(v)}
                    else{let v=n.as_f64().filter(|v|v.is_finite()&&v.abs()<=9_007_199_254_740_991.).context("invalid MVT numeric attribute")?;ColumnValue::Double(if v==0.{0.}else{v})}},
                _=>bail!("selected MVT attributes must be scalar")
            };
            budget.attribute(k,v)?;w.property(i,k,&col)?;
        }
    }
    w.properties_end()?;Ok(())
}
pub(super) fn encode_layer(name:&str,t:Tile,g:GeoJson,budget:&mut Budget,deadline:Instant)->Result<tile::Layer>{
    let GeoJson::FeatureCollection(fc)=g else{bail!("MVT requires a feature collection");};
    let tile=t.bounds();let padded=t.padded_bounds(map_tile_render_gpu::sources::MVT_BUFFER_PX);
    let clip=Clip::new(padded)?;
    let mut writer=MvtWriter::new_unscaled(EXTENT)?;writer.dataset_begin(Some(name))?;
    let mut index=0u64;
    for f in fc.features{
        ensure!(Instant::now()<deadline,"aggregate MVT encode exceeded deadline");
        let geom=f.geometry.context("missing MVT geometry")?;let kind=match &geom.value{Value::Point(_)=>1,Value::LineString(_)=>2,Value::Polygon(_)=>3,_=>bail!("unsupported MVT geometry part")};
        budget.input(coords_count(&geom.value))?;
        let value=if in_bbox(&geom.value,padded){geom.value}else{
            let Some(clipped)=clip.intersect(&geom)?else{continue;};clipped.value
        };
        let mut parts=Vec::new();flatten(value,kind,&mut parts)?;
        for part in parts{
            let part=match part{
                Value::Point(p)=>Value::Point(quantize(&p,tile)?),
                Value::LineString(p)=>Value::LineString(line(&p,tile)?),
                Value::Polygon(p)=>{let value=Value::Polygon(polygon(&p,tile)?);clip.valid(&Geometry::new(value.clone()))?;value},
                _=>bail!("unsupported MVT quantized part")
            };
            budget.feature(coords_count(&part))?;writer.feature_begin(index)?;properties(&mut writer,f.properties.as_ref(),budget)?;geometry(&mut writer,&part)?;writer.feature_end(index)?;index+=1;
        }
    }
    writer.dataset_end()?;let layer=writer.layer(name);budget.layer(&layer)?;Ok(layer)
}
pub(super) fn encode_tile(layers:Vec<tile::Layer>)->Result<Vec<u8>>{
    let tile=MvtTile{layers};ensure!(tile.encoded_len()<=MAX_OUTPUT,"aggregate MVT output byte budget exceeded");
    Ok(tile.encode_to_vec())
}
#[cfg(test)]mod tests{
    use super::*;
    #[test]fn ready_codec_typed_props_clipped_hole_and_line(){
        if !available(){return;}
        let t=Tile::new(0,0,0).unwrap();let [x0,y0,x1,y1]=t.bounds();
        let data=serde_json::json!({"type":"FeatureCollection","features":[
            {"type":"Feature","properties":{"name":"A","rank":7,"active":true,"height":3.5},"geometry":{"type":"LineString","coordinates":[[x0*2.,0.],[x1*2.,0.]]}},
            {"type":"Feature","properties":{},"geometry":{"type":"Polygon","coordinates":[[[x0/2.,y0/2.],[x1/2.,y0/2.],[x1/2.,y1/2.],[x0/2.,y1/2.],[x0/2.,y0/2.]],[[x0/4.,y0/4.],[x0/4.,y1/4.],[x1/4.,y1/4.],[x1/4.,y0/4.],[x0/4.,y0/4.]]]}}
        ]});
        let mut budget=Budget::default();
        let l=encode_layer("l_61",t,serde_json::from_value(data).unwrap(),&mut budget,Instant::now()+std::time::Duration::from_secs(5)).unwrap();
        assert_eq!(l.version,2);assert_eq!(l.extent,Some(4096));assert_eq!(l.features.len(),2);assert_eq!(l.keys.len(),4);assert!(l.values.iter().any(|v|v.bool_value==Some(true)));assert!(l.features.iter().all(|f|f.id.is_none()));
        let bytes=encode_tile(vec![l]).unwrap();assert_eq!(MvtTile::decode(&*bytes).unwrap().layers.len(),1);
    }
}
