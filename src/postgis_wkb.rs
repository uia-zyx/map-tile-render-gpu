//! Bounded independent ISO two-dimensional WKB decoder for PostGIS rendering.
//! SQL supplies bytea, not hex or base64. Only standard GeoJSON-compatible
//! geometry types are accepted; all other types use the established path.
use anyhow::{anyhow,ensure,Result};
use geojson::{Geometry,Value};

const MAX_VERTICES:usize=4_000_000;
const MAX_COMPONENTS:usize=100_000;
const MAX_DEPTH:usize=16;

struct Decoder<'a>{bytes:&'a [u8],at:usize,vertices:usize,components:usize}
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
            p.push(round_geojson(v));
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
/// Match the established ST_AsGeoJSON(...,9) precision. Multiplication is
/// exact enough away from decimal half-way points; use the standard decimal
/// formatter in the narrow ambiguous interval to avoid binary double rounding.
fn round_geojson(v:f64)->f64{
    let scaled=v*1_000_000_000.;
    let n=if (scaled.abs().fract()-0.5).abs()<0.0001{
        format!("{v:.9}").parse::<f64>().unwrap_or(v)
    }else{scaled.round_ties_even()/1_000_000_000.};
    if n==0.{0.}else{n}
}
pub(crate) fn decode(bytes:&[u8])->Result<(Geometry,usize,usize)>{
    let mut d=Decoder{bytes,at:0,vertices:0,components:0};
    let geom=Geometry::new(d.shape(1)?);
    ensure!(d.at==bytes.len(),"WKB trailing bytes");
    Ok((geom,d.vertices,d.components))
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
