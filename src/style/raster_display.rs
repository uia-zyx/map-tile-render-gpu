//! Optional raster-only display styling, independent of the raw source window.
use anyhow::{ensure, Result};
use image::{DynamicImage, ImageFormat};
use serde::{Deserialize, Serialize};
use std::io::Cursor;

fn white() -> f64 { 255.0 }
fn one() -> f64 { 1.0 }

/// The selected data bands are 1-based GDAL band numbers, not alpha/mask bands.
/// In automatic mode the normal GDAL PNG display is used and range is 0..255.
/// A selected-band range is an explicit physical sample range before Byte conversion.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct RasterDisplaySettings {
    #[serde(skip_serializing_if="Option::is_none")]
    pub bands: Option<[u8; 3]>,
    pub black: f64,
    #[serde(default="white")]
    pub white: f64,
    #[serde(default="one")]
    pub gamma: f64,
    /// A final display RGB match is transparent. Existing GDAL alpha is never increased.
    #[serde(skip_serializing_if="Option::is_none")]
    pub transparent_rgb: Option<[u8; 3]>,
}
impl Default for RasterDisplaySettings {
    fn default() -> Self { Self { bands:None, black:0.0, white:white(), gamma:one(), transparent_rgb:None } }
}
impl RasterDisplaySettings {
    pub fn validate(&self)->Result<()> {
        let (lo, hi)=if self.bands.is_some(){(-1e12,1e12)}else{(0.0,255.0)};
        ensure!(self.black.is_finite()&&self.white.is_finite()&&self.black>=lo&&self.white<=hi&&self.white-self.black>=1e-6,"invalid raster display range");
        ensure!(self.gamma.is_finite()&&(0.1..=10.0).contains(&self.gamma),"invalid raster display gamma");
        ensure!(self.bands.is_none_or(|b|b.iter().all(|n|(1..=64).contains(n))),"raster data bands must be 1..64");
        Ok(())
    }
    pub fn identity(&self)->bool { self==&Self::default() }
    pub fn transform_png(&self, raw:&[u8], size:u32)->Result<Vec<u8>> {
        self.validate()?;
        if self.identity(){return Ok(raw.to_vec());}
        let mut img=image::load_from_memory_with_format(raw,ImageFormat::Png)?.to_rgba8();
        ensure!(img.dimensions()==(size,size),"unexpected raster display dimensions");
        // Selected GDAL bands have already been range-scaled before Byte conversion.
        let (black,white)=if self.bands.is_some(){(0.0,255.0)}else{(self.black,self.white)};
        let lut: [u8;256]=std::array::from_fn(|i| (255.0*((i as f64-black)/(white-black)).clamp(0.0,1.0).powf(1.0/self.gamma)).round() as u8);
        for p in img.pixels_mut(){
            // Fixed source-independent mapping: no tile histogram adaptation or seam.
            for i in 0..3{p[i]=lut[p[i] as usize];}
            if self.transparent_rgb.is_some_and(|v|p.0[..3]==v){p[3]=0;}
        }
        let mut output=Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(img).write_to(&mut output,ImageFormat::Png)?;
        Ok(output.into_inner())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn limits_and_defaults() {
        let s:RasterDisplaySettings=serde_json::from_str("{}").unwrap();
        assert!(s.identity()); assert!(s.validate().is_ok());
        for bad in [r#"{"bands":[0,1,2]}"#,r#"{"bands":[1,2,65]}"#,r#"{"black":100,"white":10}"#,r#"{"gamma":0}"#,r#"{"black":-1}"#]{
            assert!(serde_json::from_str::<RasterDisplaySettings>(bad).unwrap().validate().is_err());
        }
        let selected:RasterDisplaySettings=serde_json::from_str(r#"{"bands":[4,3,2],"black":-100,"white":10000}"#).unwrap();
        selected.validate().unwrap();
        assert!(serde_json::from_str::<RasterDisplaySettings>(r#"{"unknown":true}"#).is_err());
    }
    #[test]
    fn stretch_gamma_key_and_mask() {
        let rgb=image::RgbaImage::from_raw(2,2,vec![64,128,255,255,64,128,255,0,128,64,0,77,0,0,0,255]).unwrap();
        let mut buf=Cursor::new(Vec::new());DynamicImage::ImageRgba8(rgb).write_to(&mut buf,ImageFormat::Png).unwrap();
        let s=RasterDisplaySettings{black:64.,white:192.,gamma:1.,transparent_rgb:Some([0,128,255]),..Default::default()};
        let rendered=s.transform_png(buf.get_ref(),2).unwrap();
        let img=image::load_from_memory(&rendered).unwrap().to_rgba8();
        assert_eq!(img.get_pixel(0,0).0,[0,128,255,0]);assert_eq!(img.get_pixel(1,0).0,[0,128,255,0]);
        assert_eq!(img.get_pixel(0,1).0,[128,0,0,77]);assert_eq!(img.get_pixel(1,1).0,[0,0,0,255]);
        let brighter=RasterDisplaySettings{black:64.,white:192.,gamma:2.,..Default::default()};
        let img=image::load_from_memory(&brighter.transform_png(buf.get_ref(),2).unwrap()).unwrap().to_rgba8();
        assert!(img.get_pixel(0,0)[1]>128); assert_eq!(img.get_pixel(0,0)[3],255);
    }
}
