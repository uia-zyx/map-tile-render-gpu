pub mod aggregation;
pub mod blend;
pub mod declutter;
pub mod generalization;
pub mod geometry;
pub(crate) mod cpu_raster;
pub mod gpu;
pub mod hillshade;
pub mod tile;
pub mod shared_overlay;
pub mod spatial_mask;
pub mod render_failure;
pub mod cuda;

pub mod oblique_raster;
pub mod oblique_raytrace;
pub mod oblique_terrain;
pub mod live_scene;
pub mod oblique_scene;

pub mod oblique_pbr;

pub mod oblique_sensor;
pub mod oblique_imagery;
pub mod oblique_gpu_imagery;
pub mod oblique_lighting;
pub mod oblique_water;
pub mod oblique_weather;
mod material_assets;
pub mod scene_assets;

pub mod building_appearance;

pub mod oblique_road;
pub mod building_material;

pub mod building_compound;

pub mod oblique_displacement;
