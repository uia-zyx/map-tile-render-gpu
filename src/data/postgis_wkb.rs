//! Bounded independent ISO two-dimensional WKB decoder for PostGIS rendering.
//! SQL supplies bytea, not hex or base64. Only standard GeoJSON-compatible
//! geometry types are accepted; all other types use the established path.
use anyhow::{anyhow,ensure,Result};
use geojson::{Geometry,Value};

const MAX_VERTICES:usize=4_000_000;
const MAX_COMPONENTS:usize=100_000;
const MAX_DEPTH:usize=16;

struct Decoder<'a>{bytes:&'a [u8],at:usize,vertices:usize,components:usize,preserve_precision:bool}
impl<'a> Decoder<'a>{
    fn take<const N:usize>(&mut self)->Result<[u8;N]>{
        let end=self.at.checked_add(N).ok_or_else(||anyhow!("WKB bounds"))?;
        let data=self.bytes.get(self.at..end).ok_or_else(||anyhow!("WKB truncated"))?;
        self.at=end;Ok(data.try_into().expect("fixed length"))
    }
    fn count(&mut self,le:bool,min_bytes:usize)->Result<usize>{
        let raw=self.take::<4>()?;
        let n=(if le{u32::from_le_bytes(raw)}else{u32::from_be_bytes(raw)}) as usize;
        ensure!(n<=self.bytes.len().saturating_sub(self.at)/min_bytes,"WKB count outside payload");
        Ok(n)
    }
    fn point(&mut self,le:bool)->Result<Vec<f64>>{
        self.vertices=self.vertices.checked_add(1).ok_or_else(||anyhow!("WKB vertex budget"))?;
        ensure!(self.vertices<=MAX_VERTICES,"WKB vertex budget");
        let mut p=Vec::with_capacity(2);
        for bound in [180.,90.]{
            let raw=self.take::<8>()?;
            let v=if le{f64::from_le_bytes(raw)}else{f64::from_be_bytes(raw)};
            ensure!(v.is_finite()&&v.abs()<=bound,"WKB coordinate outside WGS84");
            p.push(if self.preserve_precision{v}else{round_geojson(v)});
        }
        Ok(p)
    }
    fn line(&mut self,le:bool)->Result<Vec<Vec<f64>>>{
        let n=self.count(le,16)?;
        ensure!(n<=MAX_VERTICES-self.vertices,"WKB vertex budget");
        (0..n).map(|_|self.point(le)).collect()
    }
    fn polygon(&mut self,le:bool)->Result<Vec<Vec<Vec<f64>>>>{
        let n=self.count(le,4)?;
        ensure!(n<=MAX_COMPONENTS-self.components,"WKB ring budget");self.components+=n;
        (0..n).map(|_|self.line(le)).collect()
    }
    fn shape(&mut self,depth:usize)->Result<Value>{
        ensure!(depth<=MAX_DEPTH&&self.components<MAX_COMPONENTS,"WKB component budget");self.components+=1;
        let le=match self.take::<1>()?[0]{0=>false,1=>true,_=>return Err(anyhow!("WKB byte order"))};
        let raw=self.take::<4>()?;
        let typ=if le{u32::from_le_bytes(raw)}else{u32::from_be_bytes(raw)};
        Ok(match typ {
            1=>Value::Point(self.point(le)?),
            2=>Value::LineString(self.line(le)?),
            3=>Value::Polygon(self.polygon(le)?),
            4..=7=>{
                let n=self.count(le,5)?;
                ensure!(n<=MAX_COMPONENTS-self.components,"WKB component budget");
                match typ {
                    4=>Value::MultiPoint((0..n).map(|_|match self.shape(depth+1)?{Value::Point(p)=>Ok(p),_=>Err(anyhow!("WKB multipoint member"))}).collect::<Result<_>>()?),
                    5=>Value::MultiLineString((0..n).map(|_|match self.shape(depth+1)?{Value::LineString(p)=>Ok(p),_=>Err(anyhow!("WKB multiline member"))}).collect::<Result<_>>()?),
                    6=>Value::MultiPolygon((0..n).map(|_|match self.shape(depth+1)?{Value::Polygon(p)=>Ok(p),_=>Err(anyhow!("WKB multipolygon member"))}).collect::<Result<_>>()?),
                    _=>Value::GeometryCollection((0..n).map(|_|Ok(Geometry::new(self.shape(depth+1)?))).collect::<Result<_>>()?),
                }
            },
            _=>return Err(anyhow!("unsupported WKB geometry")),
        })
    }
}
/// Parse the shortest round-tripping decimal representation, independently
/// of the binary multiplication used in the ordinary fast path.
fn shortest_parts(v:f64)->Option<(u64,i32,usize)>{
    let text=format!("{:e}",v.abs());
    let (mantissa,exponent)=text.split_once('e')?;
    let digits=mantissa.replace('.',"");
    Some((digits.parse().ok()?,exponent.parse().ok()?,digits.len()))
}
fn rounded_div(value:u64,divisor:u64)->u64{
    let q=value/divisor;let r=value%divisor;
    if r>divisor-r || (r==divisor-r&&q%2!=0){q+1}else{q}
}
/// Match PostGIS lwprint_double(...,9): fixed decimal precision in the
/// ordinary range, but scientific mantissa precision for |v|<=1e-8.
/// Resolve decimal half-way values from the shortest decimal digits rather
/// than the binary product; both formats use nearest, ties-to-even.
fn round_geojson(v:f64)->f64{
    if v==0.{return 0.;}
    if v.abs()<=1e-8{
        if let Some((digits,exp,len))=shortest_parts(v){
            if len<=10{return v;}
            let n=rounded_div(digits,10u64.pow((len-10) as u32));
            let scaled=format!("{n}e{}",exp-9).parse::<f64>().unwrap_or(v.abs());
            return scaled.copysign(v);
        }
        return v;
    }
    let scaled=v*1_000_000_000.;
    let n=if (scaled.abs().fract()-0.5).abs()<0.0001{
        if let Some((digits,exp,len))=shortest_parts(v){
            let shift=exp-len as i32+10;
            let integer=if shift>=0{digits*10u64.pow(shift as u32)}else{rounded_div(digits,10u64.pow((-shift) as u32))};
            (integer as f64/1_000_000_000.).copysign(v)
        }else{scaled.round_ties_even()/1_000_000_000.}
    }else{scaled.round_ties_even()/1_000_000_000.};
    if n==0.{0.}else{n}
}
pub(crate) fn decode(bytes:&[u8])->Result<(Geometry,usize,usize)>{
    let mut d=Decoder{bytes,at:0,vertices:0,components:0,preserve_precision:false};
    let geom=Geometry::new(d.shape(1)?);
    ensure!(d.at==bytes.len(),"WKB trailing bytes");
    Ok((geom,d.vertices,d.components))
}

use crate::{mvt_decode::{MvtGeometryKind,MAX_PROJECT_DECODED_BYTES},tile::Tile};
use anyhow::Context;
use serde_json::{Map,Value as Json};
use sha2::{Sha256,Digest};
use base64::{engine::general_purpose::STANDARD,Engine};
use std::collections::BTreeMap;
pub const ORIGINAL_WKB_FIELD:&str="__rms_full_geometry";
const CHUNK_BYTES:usize=1400;
const HEADER_BYTES:usize=60;
pub(crate) const LEGACY_ORIGINAL_FEATURE_WKB:usize=65536;
/// Keep the previous immutable manifest's explicit limit readable. New
/// managed generations may admit one 2 MiB complete feature, whose 8x
/// reconstruction charge is at most half the existing 32 MiB group/project
/// allowance. The ordinary and paged wire, packet, vertex, aggregate and
/// global concurrent memory ceilings are unchanged. This covers the observed
/// Caucasus 1.46 MiB page without truncating or simplifying its polygons.
pub(crate) const PREVIOUS_ORIGINAL_FEATURE_WKB:usize=1024*1024;
pub(crate) const MAX_ORIGINAL_FEATURE_WKB:usize=MAX_PROJECT_DECODED_BYTES/16;
pub(crate) fn decode_exact(bytes:&[u8])->Result<(Geometry,usize,usize)>{
    let mut d=Decoder{bytes,at:0,vertices:0,components:0,preserve_precision:true};
    let geometry=Geometry::new(d.shape(1)?);ensure!(d.at==bytes.len(),"WKB trailing bytes");Ok((geometry,d.vertices,d.components))
}
struct PacketGroup{total:usize,sha:[u8;32],chunks:Vec<Option<Vec<u8>>>,props:Option<Map<String,Json>>}
fn bbox_min(g:&Geometry)->[f64;2]{
    let mut lo=[f64::INFINITY;2];
    fn p(v:&[f64],lo:&mut [f64;2]){for i in 0..2{lo[i]=lo[i].min(v[i]);}}
    match &g.value{
        Value::Point(v)=>p(v,&mut lo),Value::MultiPoint(v)|Value::LineString(v)=>for x in v{p(x,&mut lo)},
        Value::MultiLineString(v)|Value::Polygon(v)=>for a in v{for x in a{p(x,&mut lo)}},
        Value::MultiPolygon(v)=>for a in v{for b in a{for x in b{p(x,&mut lo)}}},
        Value::GeometryCollection(_)=>{},
    }lo
}
pub(crate) fn assemble_original_packets(anchor:Tile,rows:Vec<geojson::Feature>,packet_estimate:usize,limit:usize,kind:Option<MvtGeometryKind>,feature_limit:usize,exact:bool,mut admit:impl FnMut(usize)->Result<()>)->Result<(geojson::GeoJson,usize,Vec<[u8;16]>,usize)>{
    ensure!(packet_estimate<=limit&&limit<=MAX_PROJECT_DECODED_BYTES&&matches!(feature_limit,LEGACY_ORIGINAL_FEATURE_WKB|PREVIOUS_ORIGINAL_FEATURE_WKB|MAX_ORIGINAL_FEATURE_WKB),"original packet admission exceeded");
    let n=(1u64<<anchor.z)as f64;let x=(anchor.x as f64+0.5)/n;let y=(anchor.y as f64+0.5)/n;
    let marker=Value::Point(vec![x*360.-180.,(std::f64::consts::PI*(1.-2.*y)).sinh().atan().to_degrees()]);
    let mut estimated=packet_estimate;let mut groups:BTreeMap<[u8;16],PacketGroup>=BTreeMap::new();
    for f in rows{
        ensure!(f.geometry.as_ref().is_some_and(|g|g.value==marker),"invalid original packet placeholder");
        let mut props=f.properties.context("missing original packet props")?;
        let packet=props.remove(ORIGINAL_WKB_FIELD).context("missing original geometry packet")?;
        let packet=packet.as_str().context("invalid original geometry scalar")?;
        ensure!(packet.len()<=2048,"original geometry scalar exceeds limit");let raw=STANDARD.decode(packet.strip_prefix("rmsw1:").context("invalid original geometry version")?)?;
        ensure!(raw.len()>=HEADER_BYTES&&STANDARD.encode(&raw)==packet[6..],"invalid canonical original geometry packet");
        let id:[u8;16]=raw[..16].try_into().unwrap();
        let seq=u32::from_be_bytes(raw[16..20].try_into().unwrap())as usize;
        let count=u32::from_be_bytes(raw[20..24].try_into().unwrap())as usize;
        let total=u32::from_be_bytes(raw[24..28].try_into().unwrap())as usize;
        let sha:[u8;32]=raw[28..60].try_into().unwrap();
        ensure!((1..=feature_limit).contains(&total)&&count==total.div_ceil(CHUNK_BYTES)&&seq<count,"invalid original geometry packet bounds");
        let payload=&raw[HEADER_BYTES..];
        ensure!(payload.len()==CHUNK_BYTES.min(total-seq*CHUNK_BYTES),"invalid original geometry chunk length");
        ensure!(seq==0||props.is_empty(),"original geometry attributes outside first packet");
        let group=match groups.entry(id){
            std::collections::btree_map::Entry::Occupied(e)=>e.into_mut(),
            std::collections::btree_map::Entry::Vacant(e)=>{
                // Bound complete WKB reconstruction plus the checked
                // decoder's allocated coordinate/container estimate,
                // before allocating chunk slots or output features.
                estimated=estimated.checked_add(total.checked_mul(8).context("original geometry budget overflow")?).and_then(|v|v.checked_add(512)).context("original geometry budget overflow")?;
                ensure!(estimated<=limit,"original geometry aggregate admission exceeded");admit(estimated)?;
                e.insert(PacketGroup{total,sha,chunks:vec![None;count],props:None})
            }
        };
        ensure!(group.total==total&&group.sha==sha&&group.chunks.len()==count,"conflicting original geometry packet identity");
        ensure!(group.chunks[seq].is_none(),"duplicate original geometry chunk");
        group.chunks[seq]=Some(payload.to_vec());
        if seq==0{ensure!(group.props.is_none(),"duplicate original geometry attributes");group.props=Some(props);}
    }
    let mut features=Vec::new();let mut vertices=0usize;let mut wkb_bytes=0usize;
    for (id,g) in groups{
        wkb_bytes=wkb_bytes.checked_add(g.total).context("original geometry WKB total overflow")?;let mut bytes=Vec::with_capacity(g.total);
        for p in g.chunks{bytes.extend(p.context("incomplete original geometry packet")?);}
        ensure!(bytes.len()==g.total&&Sha256::digest(&bytes).as_slice()==&g.sha[..],"original geometry packet digest mismatch");
        let (geometry,n,_)=if exact{decode_exact(&bytes)?}else{decode(&bytes)?};
        // Actual production groups bind their original geometry kind.
        // This independent synthetic proof includes all four types.
        let actual=match &geometry.value{Value::LineString(_)|Value::MultiLineString(_)=>MvtGeometryKind::Line,Value::Polygon(_)|Value::MultiPolygon(_)=>MvtGeometryKind::Polygon,_=>anyhow::bail!("unexpected original source geometry")};ensure!(kind.is_none_or(|v|v==actual),"original geometry kind differs from manifest");
        vertices=vertices.checked_add(n).context("original geometry vertex overflow")?;
        ensure!(vertices<=250_000,"original geometry vertex admission exceeded");
        let lo=bbox_min(&geometry);ensure!(lo.iter().all(|v|v.is_finite()),"empty original geometry");
        features.push((lo,id,geojson::Feature{geometry:Some(geometry),properties:Some(g.props.context("missing original geometry attributes")?),..Default::default()}));
    }
    // Canonical complete-feature order, independent of parallel packet
    // delivery. Original SQL oracle uses minX/minY/source identity.
    features.sort_by(|a,b|a.0[0].total_cmp(&b.0[0]).then_with(||a.0[1].total_cmp(&b.0[1])).then_with(||a.1.cmp(&b.1)));
    let ids=features.iter().map(|(_,id,_)|*id).collect();Ok((geojson::GeoJson::FeatureCollection(geojson::FeatureCollection{bbox:None,features:features.into_iter().map(|(_,_,f)|f).collect(),foreign_members:None}),estimated-packet_estimate,ids,wkb_bytes))
}

#[cfg(test)]
mod tests{
    use super::*;
    fn point(x:f64,y:f64,le:bool)->Vec<u8>{
        let mut b=vec![u8::from(le)];
        b.extend(if le{1u32.to_le_bytes()}else{1u32.to_be_bytes()});
        for p in [x,y]{b.extend(if le{p.to_le_bytes()}else{p.to_be_bytes()});}b
    }
    #[test]fn exact_precision_and_endian(){
        for le in [false,true]{
            let (g,n,c)=decode(&point(37.1234567894,-55.1234567897,le)).unwrap();
            assert_eq!(g.value,Value::Point(vec![37.123456789,-55.123456790]));assert_eq!((n,c),(1,1));
        }
    }
    #[test]fn scientific_precision_and_decimal_ties(){
        let (g,_,_)=decode(&point(4e-10,-6e-10,true)).unwrap();
        assert_eq!(g.value,Value::Point(vec![4e-10,-6e-10]));
        assert_eq!(round_geojson(1.234567890123e-9),1.234567890e-9);
        assert_eq!(round_geojson(-9.876543210987e-9),-9.876543211e-9);
        assert_eq!(round_geojson(37.1234567895),37.123456790);
        assert_eq!(round_geojson(-55.1234567885),-55.123456788);
        assert_eq!(round_geojson(-0.).to_bits(),0f64.to_bits());
    }
    #[test]fn rejects_truncation_overflow_nested_type_and_invalid_coordinate(){
        let mut bad=point(0.,0.,true);bad.pop();assert!(decode(&bad).is_err());
        let mut bad=vec![1];bad.extend(2u32.to_le_bytes());bad.extend(u32::MAX.to_le_bytes());assert!(decode(&bad).is_err());
        let mut bad=vec![1];bad.extend(5u32.to_le_bytes());bad.extend(1u32.to_le_bytes());bad.extend(point(1.,2.,true));assert!(decode(&bad).is_err());
        assert!(decode(&point(f64::NAN,0.,true)).is_err());
        assert!(decode(&point(181.,0.,true)).is_err());
        let mut z=point(0.,0.,true);z[1..5].copy_from_slice(&1001u32.to_le_bytes());assert!(decode(&z).is_err());
    }
    #[test]fn polygon_and_multi_preserve_parts(){
        let mut p=vec![1];p.extend(3u32.to_le_bytes());p.extend(1u32.to_le_bytes());p.extend(4u32.to_le_bytes());
        for (x,y) in [(0f64,0f64),(1.,0.),(1.,1.),(0.,0.)]{p.extend(x.to_le_bytes());p.extend(y.to_le_bytes());}
        let mut m=vec![1];m.extend(6u32.to_le_bytes());m.extend(1u32.to_le_bytes());m.extend(p.clone());
        let (g,n,_)=decode(&m).unwrap();assert_eq!(n,4);
        let Value::MultiPolygon(parts)=g.value else{panic!("multipolygon")};assert_eq!(parts.len(),1);assert_eq!(parts[0][0].len(),4);
        assert!(decode(&p).is_ok());
    }
}

#[cfg(test)]
mod original_packet_proof{
    use super::*;
    use crate::{mvt_decode::{MvtLayerSpec,MvtGeometryKind,ProjectMvtLayerSpec,validate_project_bytes,MAX_PROJECT_DECODED_BYTES},sdk::{Backend,Style,Tile,VectorScene}};
    use anyhow::Context;
    use serde_json::{Map,Value as Json};
    use sha2::{Sha256,Digest};
    use base64::{engine::general_purpose::STANDARD,Engine};
    use std::collections::BTreeMap;
    const FIELD:&str="__rms_full_geometry";
    const CHUNK_BYTES:usize=1400;
    const HEADER_BYTES:usize=60;
    const MAX_FEATURE_WKB:usize=65536;
    fn checked_rows(anchor:Tile,bytes:&[u8])->Result<(Vec<geojson::Feature>,usize)>{
        let fields=BTreeMap::from([(FIELD.into(),"String".into()),("category".into(),"String".into()),("rank".into(),"Number".into()),("active".into(),"Boolean".into()),("nullable".into(),"String".into())]);
        ensure!(fields.len()<=32,"original source selected field budget");
        let spec=ProjectMvtLayerSpec{layer:MvtLayerSpec{name:"original_geometry".into(),fields,filter:None},geometry_kind:MvtGeometryKind::Point};
        let decoded=validate_project_bytes(anchor,bytes,&[spec])?;
        let estimate=decoded.decoded_budget_bytes();
        let geojson::GeoJson::FeatureCollection(fc)=decoded.into_layers().pop().unwrap().into_json()else{anyhow::bail!("expected original packet collection")};
        Ok((fc.features,estimate))
    }
    fn assemble(anchor:Tile,rows:Vec<geojson::Feature>,packet_estimate:usize,limit:usize,exact:bool)->Result<geojson::GeoJson>{let (mut json,_,_,_)=assemble_original_packets(anchor,rows,packet_estimate,limit,None,LEGACY_ORIGINAL_FEATURE_WKB,exact,|_|Ok(()))?;if let geojson::GeoJson::FeatureCollection(fc)=&mut json{for feature in &mut fc.features{feature.properties.as_mut().unwrap().entry("nullable").or_insert(Json::Null);}}Ok(json)}
    #[test]
    fn new_dense_feature_profile_reconstructs_observed_large_geometry_without_weakening_aggregate()->Result<()>{
        let anchor=Tile::new(10,647,377)?;
        let n=(1u64<<anchor.z) as f64;
        let x=(anchor.x as f64+0.5)/n;
        let y=(anchor.y as f64+0.5)/n;
        let marker=Geometry::new(Value::Point(vec![x*360.-180.,(std::f64::consts::PI*(1.-2.*y)).sinh().atan().to_degrees()]));
        // 90,001 original vertices = 1,440,029 WKB bytes. This is close to
        // the failing Caucasus 1,467,938 B complete page, with no lossy split.
        let points=(0..90_001).map(|i|vec![47.1+i as f64/1e7,43.2+(i%13) as f64/1e6]).collect::<Vec<_>>();
        let mut bytes=vec![1];bytes.extend(2u32.to_le_bytes());bytes.extend((points.len() as u32).to_le_bytes());
        for p in &points{bytes.extend(p[0].to_le_bytes());bytes.extend(p[1].to_le_bytes());}
        assert!(bytes.len()>PREVIOUS_ORIGINAL_FEATURE_WKB&&bytes.len()<MAX_ORIGINAL_FEATURE_WKB);
        let digest=Sha256::digest(&bytes);let count=bytes.len().div_ceil(CHUNK_BYTES);
        let rows=bytes.chunks(CHUNK_BYTES).enumerate().map(|(i,part)|{
            let mut raw=vec![63;16];raw.extend((i as u32).to_be_bytes());raw.extend((count as u32).to_be_bytes());raw.extend((bytes.len() as u32).to_be_bytes());raw.extend(digest.as_slice());raw.extend(part);
            let mut properties=Map::new();properties.insert(FIELD.into(),Json::String(format!("rmsw1:{}",STANDARD.encode(raw))));
            if i==0{properties.insert("rank".into(),Json::from(7));}
            geojson::Feature{geometry:Some(marker.clone()),properties:Some(properties),..Default::default()}
        }).collect::<Vec<_>>();
        let estimate=bytes.len()*2;let charge=bytes.len()*8+512;
        let restore=|rows,cap,allowance|assemble_original_packets(anchor,rows,estimate,allowance,Some(MvtGeometryKind::Line),cap,true,|_|Ok(()));
        assert!(restore(rows.clone(),PREVIOUS_ORIGINAL_FEATURE_WKB,MAX_PROJECT_DECODED_BYTES).is_err());
        assert!(restore(rows.clone(),MAX_ORIGINAL_FEATURE_WKB,estimate+charge-1).is_err(),"pre-allocation aggregate fence remains mandatory");
        let (json,actual_charge,ids,wkb)=restore(rows,MAX_ORIGINAL_FEATURE_WKB,MAX_PROJECT_DECODED_BYTES)?;
        assert_eq!((actual_charge,wkb,ids.len()),(charge,bytes.len(),1));
        let geojson::GeoJson::FeatureCollection(fc)=json else{panic!("expected collection")};
        assert_eq!(fc.features[0].geometry.as_ref().unwrap().value,Value::LineString(points));
        assert_eq!(fc.features[0].properties.as_ref().unwrap()["rank"],Json::from(7));
        Ok(())
    }
    #[test]
    fn actual_postgis_original_packets_match_native_full_geometry_and_reject_incomplete()->Result<()>{
        let anchor=Tile::new(14,5000,5000)?;
        let bytes=STANDARD.decode(include_str!("../../tests/fixtures/tegola-original-packet.b64").trim())?;
        let overflow=STANDARD.decode(include_str!("../../tests/fixtures/tegola-original-packet-overflow.b64").trim())?;
        let (rows,estimate)=checked_rows(anchor,&bytes)?;assert_eq!(rows.len(),9);
        let original9:geojson::GeoJson=include_str!("../../tests/fixtures/tegola-original-packet-oracle9.geojson").parse()?;
        let original15:geojson::GeoJson=include_str!("../../tests/fixtures/tegola-original-packet-oracle15.geojson").parse()?;
        let got9=assemble(anchor,rows.clone(),estimate,MAX_PROJECT_DECODED_BYTES,false)?;
        assert_eq!(got9,original9,"legacy rounded WKB exact original geometry and typed properties");
        let exact=assemble(anchor,rows.clone(),estimate,MAX_PROJECT_DECODED_BYTES,true)?;
        let actual=VectorScene::new(exact)?;
        let reference=VectorScene::new(original15)?;
        let mut style=Style::default();style.generalize=true;style.fill=[0.35,0.65,0.25,1.];style.stroke=[0.2,0.15,0.1,1.];style.width=2.;style.point=[0.;4];
        style.label=Some(crate::labels::LabelStyle{field:"category".into(),repeat_distance:0.,size:12.,..Default::default()});
        let expected=reference.render_rgba(anchor,&style,Backend::Cpu)?;let got=actual.render_rgba(anchor,&style,Backend::Cpu)?;
        assert_eq!(got,expected,"exact WKB complete geometry native generalization/label paint");
        assert!(got.chunks_exact(4).any(|p|p[3]>0));
        // A missing interior chunk must fail. Entire-source-row completeness
        // is independently the SQL generation/publication proof contract.
        let mut missing=rows.clone();let index=missing.iter().position(|f|{let v=f.properties.as_ref().unwrap()[FIELD].as_str().unwrap();let b=STANDARD.decode(&v[6..]).unwrap();u32::from_be_bytes(b[20..24].try_into().unwrap())>1&&u32::from_be_bytes(b[16..20].try_into().unwrap())>0}).unwrap();
        missing.remove(index);assert!(assemble(anchor,missing,estimate,MAX_PROJECT_DECODED_BYTES,true).is_err());
        let mut duplicate=rows.clone();duplicate.push(rows[0].clone());assert!(assemble(anchor,duplicate,estimate,MAX_PROJECT_DECODED_BYTES,true).is_err());
        let mut corrupt=rows.clone();let p=corrupt[0].properties.as_mut().unwrap();let scalar=p[FIELD].as_str().unwrap();let mut packet=STANDARD.decode(&scalar[6..])?;*packet.last_mut().unwrap()^=1;
        p.insert(FIELD.into(),Json::String(format!("rmsw1:{}",STANDARD.encode(packet))));assert!(assemble(anchor,corrupt,estimate,MAX_PROJECT_DECODED_BYTES,true).is_err());
        let (overflow_rows,overflow_estimate)=checked_rows(anchor,&overflow)?;
        assert_eq!(overflow_rows.len(),4);assert!(assemble(anchor,overflow_rows,overflow_estimate,MAX_PROJECT_DECODED_BYTES,true).is_err());
        assert!(assemble(anchor,rows,estimate,estimate+1024,true).is_err(),"reconstructed allocation must be charged before joining");
        println!("ACTUAL_POSTGIS_ORIGINAL_PACKET_NATIVE_FULL_GEOMETRY_RGBA_PASS");
        Ok(())
    }
}
