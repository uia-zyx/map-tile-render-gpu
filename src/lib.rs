//! RustMap Studio public engine library. The grouped modules are canonical;
//! legacy root module paths remain supported for downstream Rust callers.
pub mod engine;
pub mod style;
pub mod data;
pub mod project;
pub mod infra;

pub use engine::{aggregation, blend, cuda, declutter, generalization, geometry, gpu, hillshade, render_failure, shared_overlay, spatial_mask, tile};
pub(crate) use engine::cpu_raster;
pub use style::{civil_symbols, labels, marker, pattern, raster_display, scale_visibility, style_expr};
pub use data::{catalog, manual_query, mvt_decode, tegola_project_cache, raster_cache, source_failure, sources};
pub(crate) use data::{pg_pool, postgis_wkb};
pub(crate) use project::project_upload;
pub use infra::observability;
pub use pg_pool::{configure as configure_postgis_pool, pressure as postgis_pool_pressure, snapshot as postgis_pool_snapshot, Pressure as PostgisPoolPressure};

/// High-level, in-process rendering SDK.
pub mod sdk;

/// Versioned in-process C ABI used by foreign-language bindings.
pub mod ffi;

mod sdk_raster;

mod sdk_postgis;
