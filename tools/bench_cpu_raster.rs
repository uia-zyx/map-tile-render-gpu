//! Standalone optimized benchmark of the exact CPU raster source, without
//! compiling the unrelated wgpu/network dependency graph twice in CI.
mod geometry {
    #[derive(Clone, Copy)]
    pub struct Vertex {
        pub pos: [f32; 2],
        pub color: [f32; 4],
        pub inside_color: [u8; 4],
        pub mask_id: u32,
    }
}
mod spatial_mask {
    pub type Coverage = std::sync::Arc<[u8]>;
}
mod tile {
    pub const SIZE: u32 = 256;
}
#[path = "../src/engine/cpu_raster.rs"]
mod cpu_raster;
