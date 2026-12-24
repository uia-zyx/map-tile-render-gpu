//! Shared, bounded GDAL shaded-relief controls. No paths or arbitrary CLI arguments
//! may be supplied by a project/request. See gdaldem documentation.
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};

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
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HillshadeSettings {
    pub mode: HillshadeMode,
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
