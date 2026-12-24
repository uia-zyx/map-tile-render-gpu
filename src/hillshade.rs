//! Shared, bounded GDAL shaded-relief controls. No paths or arbitrary CLI arguments
//! may be supplied by a project/request. See gdaldem documentation.
use anyhow::{ensure, Result};
use image::{DynamicImage, ImageFormat, Rgba};
use serde::{Deserialize, Serialize};
use std::io::Cursor;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HillshadeMode {
    Regular,
    Combined,
    #[default]
    Multidirectional,
    Igor,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GradientAlgorithm {
    #[default]
    Horn,
    ZevenbergenThorne,
}
/// Transparent light/shadow for compositing over a colored map; grayscale is legacy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HillshadeBlend {
    #[default]
    Grayscale,
    Overlay,
}
impl HillshadeBlend {
    fn is_default(&self) -> bool {
        *self == Self::Grayscale
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HillshadeSettings {
    pub mode: HillshadeMode,
    #[serde(skip_serializing_if = "HillshadeBlend::is_default")]
    pub blend: HillshadeBlend,
    pub algorithm: GradientAlgorithm,
    // Optional values preserve GDAL defaults and allow invalid mode combinations
    // to be rejected rather than silently ignored.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub azimuth: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub altitude: Option<f64>,
    pub z_factor: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scale: Option<f64>,
    pub compute_edges: bool,
}
impl Default for HillshadeSettings {
    // Preserve legacy live tiles exactly: multilight, interpolation at edges,
    // and GDAL's existing scale/default sun values. One-pixel halo is independent.
    fn default() -> Self {
        Self {
            mode: HillshadeMode::Multidirectional,
            blend: HillshadeBlend::Grayscale,
            algorithm: GradientAlgorithm::Horn,
            azimuth: None,
            altitude: None,
            z_factor: 1.0,
            scale: None,
            compute_edges: true,
        }
    }
}
impl HillshadeSettings {
    // The full-resolution registered UTM DEM tool previously used regular shading,
    // no edge interpolation and -s 1. Keep this default independent from tiles.
    pub fn derive_default() -> Self {
        Self {
            mode: HillshadeMode::Regular,
            scale: Some(1.0),
            compute_edges: false,
            ..Self::default()
        }
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.z_factor.is_finite() && (0.01..=100.0).contains(&self.z_factor),
            "hillshade z_factor must be 0.01..100"
        );
        ensure!(
            self.scale
                .is_none_or(|x| x.is_finite() && (0.01..=1000.0).contains(&x)),
            "hillshade scale must be 0.01..1000"
        );
        ensure!(
            self.azimuth
                .is_none_or(|x| x.is_finite() && (0.0..=360.0).contains(&x)),
            "hillshade azimuth must be 0..360 degrees"
        );
        ensure!(
            self.altitude
                .is_none_or(|x| x.is_finite() && (0.0..=90.0).contains(&x)),
            "hillshade altitude must be 0..90 degrees"
        );
        ensure!(
            self.mode != HillshadeMode::Multidirectional || self.azimuth.is_none(),
            "multidirectional hillshade has fixed illumination azimuths"
        );
        ensure!(
            self.mode != HillshadeMode::Igor || self.altitude.is_none(),
            "Igor hillshade does not accept a light altitude"
        );
        Ok(())
    }
    /// List only validated flags, without shell interpolation. Geometry,
    /// georeferencing, output path, byte and time limits stay with the caller.
    pub fn flags(&self) -> Result<Vec<String>> {
        self.validate()?;
        let mut flags = Vec::new();
        if self.compute_edges {
            flags.push("-compute_edges".into());
        }
        match self.mode {
            HillshadeMode::Regular => {}
            HillshadeMode::Combined => flags.push("-combined".into()),
            HillshadeMode::Multidirectional => flags.push("-multidirectional".into()),
            HillshadeMode::Igor => flags.push("-igor".into()),
        }
        if self.algorithm == GradientAlgorithm::ZevenbergenThorne {
            flags.extend(["-alg".into(), "ZevenbergenThorne".into()]);
        }
        if let Some(value) = self.azimuth {
            flags.extend(["-az".into(), value.to_string()]);
        }
        if let Some(value) = self.altitude {
            flags.extend(["-alt".into(), value.to_string()]);
        }
        if self.z_factor != 1.0 {
            flags.extend(["-z".into(), self.z_factor.to_string()]);
        }
        if let Some(value) = self.scale {
            flags.extend(["-s".into(), value.to_string()]);
        }
        Ok(flags)
    }
}

// A flat surface is neutral. Shadows darken the map, while highlights retain
// its color (instead of drawing an opaque gray rectangle over it).
pub fn shade_pixel(gray: u8, mask: u8, neutral: f64) -> Rgba<u8> {
    if mask == 0 || gray == 0 {
        return Rgba([0, 0, 0, 0]);
    }
    let difference = gray as f64 - neutral;
    if difference.abs() <= 1.0 {
        return Rgba([0, 0, 0, 0]);
    }
    if difference < 0.0 {
        let alpha = (-difference / neutral.max(1.0) * 190.0 * mask as f64 / 255.0).round() as u8;
        Rgba([0, 0, 0, alpha])
    } else {
        let alpha =
            (difference / (255.0 - neutral).max(1.0) * 105.0 * mask as f64 / 255.0).round() as u8;
        Rgba([255, 255, 255, alpha])
    }
}
pub fn neutral_shade(settings: &HillshadeSettings) -> f64 {
    match settings.mode {
        HillshadeMode::Combined | HillshadeMode::Igor => 255.0,
        _ => (1.0 + 254.0 * settings.altitude.unwrap_or(45.0).to_radians().sin()).round(),
    }
}
/// Convert a bounded GDAL grayscale PNG into a neutral, transparent overlay.
pub fn overlay_png(
    raw: &[u8],
    dimensions: (u32, u32),
    settings: &HillshadeSettings,
) -> Result<Vec<u8>> {
    let mut image = image::load_from_memory_with_format(raw, ImageFormat::Png)?.to_rgba8();
    ensure!(
        image.dimensions() == dimensions,
        "unexpected hillshade dimensions"
    );
    let neutral = neutral_shade(settings);
    for p in image.pixels_mut() {
        *p = shade_pixel(p[0], p[3], neutral);
    }
    let mut bytes = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image).write_to(&mut bytes, ImageFormat::Png)?;
    Ok(bytes.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_defaults_are_distinct_and_exact() {
        assert_eq!(
            HillshadeSettings::default().flags().unwrap(),
            ["-compute_edges", "-multidirectional"]
        );
        assert_eq!(
            HillshadeSettings::derive_default().flags().unwrap(),
            ["-s", "1"]
        );
    }

    #[test]
    fn validates_mode_and_numeric_bounds_without_ignored_flags() {
        let options: HillshadeSettings = serde_json::from_str(r#"{"mode":"combined","algorithm":"zevenbergen_thorne","azimuth":0,"altitude":30,"z_factor":2,"scale":3.28084,"compute_edges":false}"#).unwrap();
        assert_eq!(
            options.flags().unwrap(),
            [
                "-combined",
                "-alg",
                "ZevenbergenThorne",
                "-az",
                "0",
                "-alt",
                "30",
                "-z",
                "2",
                "-s",
                "3.28084"
            ]
        );
        for payload in [
            r#"{"mode":"multidirectional","azimuth":315}"#,
            r#"{"mode":"igor","altitude":45}"#,
            r#"{"z_factor":0}"#,
            r#"{"z_factor":100.1}"#,
            r#"{"azimuth":361}"#,
            r#"{"altitude":-1}"#,
            r#"{"scale":1000.1}"#,
        ] {
            assert!(
                serde_json::from_str::<HillshadeSettings>(payload)
                    .unwrap()
                    .flags()
                    .is_err(),
                "{payload}"
            );
        }
        assert!(serde_json::from_str::<HillshadeSettings>(r#"{"args":["-q"]}"#).is_err());
        assert!(HillshadeSettings {
            z_factor: f64::INFINITY,
            ..Default::default()
        }
        .flags()
        .is_err());
        assert!(HillshadeSettings {
            scale: Some(f64::NAN),
            ..Default::default()
        }
        .flags()
        .is_err());
        assert_eq!(
            HillshadeSettings {
                mode: HillshadeMode::Igor,
                azimuth: Some(90.),
                ..Default::default()
            }
            .flags()
            .unwrap(),
            ["-compute_edges", "-igor", "-az", "90"]
        );
    }
}
