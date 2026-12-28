//! Review-only typed SVG symbol design. No raw markup from the model enters
//! an SVG document; the existing strict native decoder is the second gate.
use base64::{engine::general_purpose::STANDARD,Engine};
use image::ImageEncoder;
use serde::Deserialize;
use serde_json::{json,Value};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Draft { title:String, shapes:Vec<Shape> }
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Paint { fill:String, stroke:String, stroke_width:f64 }
#[derive(Deserialize)]
#[serde(tag="kind",rename_all="snake_case",deny_unknown_fields)]
enum Shape {
    Rect{x:f64,y:f64,width:f64,height:f64,paint:Paint},
    Circle{cx:f64,cy:f64,r:f64,paint:Paint},
    Ellipse{cx:f64,cy:f64,rx:f64,ry:f64,paint:Paint},
    Line{x1:f64,y1:f64,x2:f64,y2:f64,paint:Paint},
    Polygon{points:Vec<[f64;2]>,paint:Paint},
    Polyline{points:Vec<[f64;2]>,paint:Paint},
    Path{d:String,paint:Paint},
}
fn coord(v:f64)->bool{v.is_finite()&&(0. ..=64.).contains(&v)}
fn extent(v:f64)->bool{coord(v)&&v>0.}
fn color(v:&str)->bool{v=="none"||v.starts_with('#')&&matches!(v.len(),4|7|9)&&v[1..].bytes().all(|b|b.is_ascii_hexdigit())}
fn paint(p:&Paint)->Result<String,&'static str>{
    if !color(&p.fill)||!color(&p.stroke)||!p.stroke_width.is_finite()||!(0. ..=12.).contains(&p.stroke_width){return Err("invalid symbol paint");}
    Ok(format!(r#"fill="{}" stroke="{}" stroke-width="{}" stroke-linecap="round" stroke-linejoin="round""#,p.fill,p.stroke,p.stroke_width))
}
fn point_string(points:&[[f64;2]],min:usize)->Result<String,&'static str>{
    if !(min..=64).contains(&points.len())||!points.iter().flatten().all(|v|coord(*v)){return Err("invalid symbol points");}
    Ok(points.iter().map(|p|format!("{},{}",p[0],p[1])).collect::<Vec<_>>().join(" "))
}
fn fragment(s:&Shape)->Result<String,&'static str>{
    let x=match s{
        Shape::Rect{x,y,width,height,paint:p} if coord(*x)&&coord(*y)&&extent(*width)&&extent(*height)=>format!(r#"<rect x="{x}" y="{y}" width="{width}" height="{height}" {}/>"#,paint(p)?),
        Shape::Circle{cx,cy,r,paint:p} if coord(*cx)&&coord(*cy)&&extent(*r)=>format!(r#"<circle cx="{cx}" cy="{cy}" r="{r}" {}/>"#,paint(p)?),
        Shape::Ellipse{cx,cy,rx,ry,paint:p} if coord(*cx)&&coord(*cy)&&extent(*rx)&&extent(*ry)=>format!(r#"<ellipse cx="{cx}" cy="{cy}" rx="{rx}" ry="{ry}" {}/>"#,paint(p)?),
        Shape::Line{x1,y1,x2,y2,paint:p} if [x1,y1,x2,y2].into_iter().all(|v|coord(*v))=>format!(r#"<line x1="{x1}" y1="{y1}" x2="{x2}" y2="{y2}" {}/>"#,paint(p)?),
        Shape::Polygon{points,paint:p}=>format!(r#"<polygon points="{}" {}/>"#,point_string(points,3)?,paint(p)?),
        Shape::Polyline{points,paint:p}=>format!(r#"<polyline points="{}" {}/>"#,point_string(points,2)?,paint(p)?),
        Shape::Path{d,paint:p} if !d.is_empty()&&d.len()<=1024&&d.bytes().all(|b|b.is_ascii_digit()||b" ,.-+\n\r\tMmLlHhVvCcSsQqTtAaZz".contains(&b))=>format!(r#"<path d="{d}" {}/>"#,paint(p)?),
        _=>return Err("invalid symbol geometry"),
    };
    Ok(x)
}
/// The result is only delivered to the reviewing browser; PNG/markup is
/// stripped from tool observations sent to the external provider.
pub(super) fn validate_draft(raw:&str)->Result<Value,&'static str>{
    if raw.len()>16*1024{return Err("symbol proposal too large");}
    let d:Draft=serde_json::from_str(raw).map_err(|_|"invalid typed symbol proposal")?;
    if d.title.trim().is_empty()||d.title.chars().count()>80||d.title.chars().any(|c|c.is_control())||!(1..=32).contains(&d.shapes.len()){return Err("invalid symbol title or complexity");}
    let mut svg=String::from(r#"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" viewBox="0 0 64 64">"#);
    for shape in &d.shapes{svg.push_str(&fragment(shape)?);}
    svg.push_str("</svg>");
    let image=map_tile_render_gpu::pattern::render_svg_preview(svg.as_bytes()).map_err(|_|"symbol rejected by native SVG validator")?;
    if !image.pixels().any(|p|p[3]>0){return Err("symbol preview is empty");}
    let (width,height)=image.dimensions();let mut png=Vec::new();
    image::codecs::png::PngEncoder::new(&mut png).write_image(image.as_raw(),width,height,image::ExtendedColorType::Rgba8).map_err(|_|"symbol preview encoding failed")?;
    if png.len()>128*1024{return Err("symbol preview byte limit");}
    Ok(json!({"title":d.title.trim(),"svg":svg,"preview_png":format!("data:image/png;base64,{}",STANDARD.encode(png)),"width":width,"height":height,"shape_count":d.shapes.len(),"review_only":true}))
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn generated_svg_renders_and_rejects_untrusted_fields(){
        let good=json!({"title":"Point symbol","shapes":[{"kind":"circle","cx":32,"cy":32,"r":19,"paint":{"fill":"#1a8cd8","stroke":"#001122","stroke_width":2}},{"kind":"path","d":"M 10 32 L 54 32","paint":{"fill":"none","stroke":"#ffffff","stroke_width":3}}]});
        let result=validate_draft(&good.to_string()).unwrap();assert_eq!(result["width"],256);assert_eq!(result["height"],256);assert!(result["preview_png"].as_str().unwrap().starts_with("data:image/png;base64,iVBOR"));
        let mut bad=good.clone();bad["shapes"][0]["paint"]["fill"]=json!("url(https://evil.invalid)");assert!(validate_draft(&bad.to_string()).is_err());
        let mut bad=good.clone();bad["shapes"][0]["onload"]=json!("alert(1)");assert!(validate_draft(&bad.to_string()).is_err());
        let mut bad=good.clone();bad["shapes"][1]["d"]=json!("M 1 1\" href=\"https://evil.invalid");assert!(validate_draft(&bad.to_string()).is_err());
        let mut bad=good.clone();bad["shapes"][0]["cx"]=json!(999999);assert!(validate_draft(&bad.to_string()).is_err());
    }
}
