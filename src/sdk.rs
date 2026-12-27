//! Embeddable single-vector-layer renderer. No HTTP server, database, or UI is
//! started. For project assets, source queries, composite recovery or WMS,
//! use the deployed Studio HTTP API instead.
use anyhow::{ensure, Result};
pub use crate::{geometry::Style, tile::Tile};
use crate::{geometry::Scene, gpu, cuda::CudaRaster};

/// Explicit backend selection. There is no silent GPU-to-CPU substitution.
pub enum Backend<'a> {
    Cpu,
    Vulkan(&'a mut gpu::Gpu),
    Cuda(&'a mut CudaRaster),
}

/// Parsed and indexed WGS84 GeoJSON, reusable across tiles and styles.
pub struct VectorScene {
    scene: Scene,
}
impl VectorScene {
    pub fn from_geojson(json: &str) -> Result<Self> {
        ensure!(json.len() <= 32 * 1024 * 1024, "SDK GeoJSON exceeds 32 MiB");
        Self::new(json.parse()?)
    }

    pub fn new(json: geojson::GeoJson) -> Result<Self> {
        Ok(Self { scene: Scene::new(json)? })
    }

    pub fn metadata(&self) -> crate::geometry::SceneMetadata {
        self.scene.metadata()
    }

    /// Render straight RGBA8 through the native renderer. Only ordinary
    /// 256x256 XYZ tiles are supported by this facade. The underlying engine
    /// retains its geometry budgets and style validation.
    pub fn render_rgba(&self, tile: Tile, style: &Style, backend: Backend<'_>) -> Result<Vec<u8>> {
        ensure!(Tile::new(tile.z, tile.x, tile.y)? == tile, "SDK expects ordinary XYZ tile");
        style.validate()?;
        ensure!(style.spatial_mask.is_none() && style.pattern.is_none() && style.point_asset.is_none(),
            "SDK local vector facade does not resolve project masks or image assets");
        let vertices = self.scene.vertices(tile, style)?;
        let mut pixels = match backend {
            Backend::Cpu => gpu::cpu(&vertices),
            Backend::Vulkan(device) => device.render(&vertices)?,
            Backend::Cuda(device) => device.render_masked(&vertices, &[])?,
        };
        self.scene.paint_civil_symbols(tile, style, &mut pixels)?;
        self.scene.paint_labels(tile, style, &mut pixels)?;
        Ok(pixels)
    }

    /// PNG bytes; no file is created by the SDK.
    pub fn render_png(&self, tile: Tile, style: &Style, backend: Backend<'_>) -> Result<Vec<u8>> {
        gpu::png(&self.render_rgba(tile, style, backend)?)
    }
}
