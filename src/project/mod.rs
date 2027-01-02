//! Opt-in server-owned project drafts and style templates. No execution/reload,
//! Legacy drafts are read-only with respect to assets; active project uploads are
//! bounded local datasets, never arbitrary filesystem or network access.
pub(crate) mod project_upload;
mod cog_jobs;
mod online_data;
mod shared_store;
mod shared_store_upload;
pub use shared_store::{SharedFileIdentity,physical_mbtiles as shared_store_physical_mbtiles};
pub fn resolve_shared_store_file(token:&str)->Result<PathBuf>{shared_store::resolve(token)}
pub fn resolve_shared_store_layer(token:&str)->Result<PathBuf>{shared_store::resolve_ready(token)}
pub(crate) fn shared_store_physical_tiff(path:&Path)->bool{shared_store::physical_input(path)}

use crate::{blend::BlendMode, catalog::FilterExpr, geometry::Style, hillshade::HillshadeSettings};
use anyhow::{anyhow, ensure, Context, Result};
use axum::{
    extract::{DefaultBodyLimit, Path as AxPath, Query, Request, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post, put},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tokio::sync::Semaphore;

#[path = "project_history.rs"]
mod history;
pub use history::{expected_header,valid_revision,RevisionConflict};
pub fn project_history_enabled()->bool{history::enabled()}

const BODY_LIMIT: usize = 256 * 1024;
const MAX_PROJECTS: usize = 128;
const MAX_STYLES: usize = 128;
const MAX_ASSETS: usize = 512;
const MAX_SCAN: usize = 4096;
const MAX_NODES: usize = 128;
const MAX_DEPTH: usize = 8;
const MAX_TITLE: usize = 256;
const MAX_LINKED_STYLES: usize = 64;
const MAX_PALETTES: usize = 32;
const MAX_PALETTE_COLORS: usize = 32;
type Reply<T> = std::result::Result<Json<T>, ApiError>;
#[derive(Debug)]
struct ApiError(StatusCode, &'static str);
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error": self.1}))).into_response()
    }
}
fn invalid() -> ApiError {
    ApiError(
        StatusCode::BAD_REQUEST,
        "invalid project, identifier, style, asset reference or draft",
    )
}
fn missing() -> ApiError {
    ApiError(StatusCode::NOT_FOUND, "project or style not found")
}
fn disabled() -> ApiError {
    ApiError(
        StatusCode::SERVICE_UNAVAILABLE,
        "project storage is disabled",
    )
}
fn failed(_e: anyhow::Error) -> ApiError {
    // Never return local paths, private environment values, SQL or file contents.
    tracing::warn!("project storage operation failed");
    ApiError(
        StatusCode::INTERNAL_SERVER_ERROR,
        "project storage operation failed",
    )
}
fn id(s: &str) -> Result<()> {
    ensure!(
        !s.is_empty()
            && s.len() <= 80
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'),
        "invalid id"
    );
    Ok(())
}
fn project_id(s: &str) -> Result<()> {
    id(s)?;
    ensure!(s != "status", "reserved project id");
    Ok(())
}
fn title(s: &str) -> Result<()> {
    ensure!(
        !s.trim().is_empty() && s.len() <= MAX_TITLE && !s.chars().any(|c| c.is_control()),
        "invalid title"
    );
    Ok(())
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StyleTemplate {
    pub title: String,
    pub style: Style,
}
impl StyleTemplate {
    fn validate(&self) -> Result<()> {
        title(&self.title)?;
        self.style.validate()
    }
}
/// A reusable project-local vector appearance. Definitions never reference
/// definitions or carry layer-specific geometry/mask dependencies.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinkedStyle {
    pub id: String,
    pub title: String,
    pub style: Style,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectPalette {
    pub id: String,
    pub title: String,
    pub colors: Vec<[f32;4]>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectDraft {
    pub title: String,
    /// Explicit live SQL/no-cache mode. Missing/false preserves the existing Tegola policy.
    #[serde(default, skip_serializing_if = "is_false")]
    pub direct_sql: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<ProjectView>,
    /// Explicit shared physical elevation; never inferred from raster type/name.
    #[serde(default,skip_serializing_if="Option::is_none")]
    pub shared_dem:Option<SharedDem>,
    #[serde(default)]
    pub sources: Vec<ProjectSource>,
    #[serde(default)]
    pub nodes: Vec<ProjectNode>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub style_library: Vec<LinkedStyle>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub palettes: Vec<ProjectPalette>,
}
#[derive(Clone,Debug,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SharedDem{
    pub path:String,
    pub units:String,
    pub surface_kind:crate::engine::oblique_terrain::SurfaceKind,
    #[serde(default,skip_serializing_if="is_false")]
    pub allow_approximate_grounding:bool,
}
impl SharedDem{
    pub fn validate(&self)->Result<()>{
        use crate::engine::oblique_terrain::SurfaceKind;
        shared_store::validate(&self.path)?;
        let ext=self.path.to_ascii_lowercase();
        ensure!((ext.ends_with(".tif")||ext.ends_with(".tiff"))&&self.units=="metres"&&self.surface_kind!=SurfaceKind::Unknown&&(!self.allow_approximate_grounding||self.surface_kind==SurfaceKind::Dsm),"shared DEM requires explicit metres and DTM/DSM semantics");
        Ok(())
    }
    pub fn resolve(&self)->Result<PathBuf>{self.validate()?;shared_store::resolve_ready(&self.path)}
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectView {
    pub lon: f64,
    pub lat: f64,
    pub zoom: u8,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DrawingGeometry { Point, Line, Polygon }
pub fn valid_drawing_id(id:&str)->bool{
    id.strip_prefix("draw-").is_some_and(|s|s.len()==16 && s.bytes().all(|b|b.is_ascii_digit()||matches!(b,b'a'..=b'f')))
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ProjectSource {
    /// Immutable layer alias declared by the server operator.
    Configured {
        id: String,
        layer_id: String,
    },
    Asset {
        id: String,
        path: String,
        /// An explicitly declared shared physical elevation, rendered as hillshade.
        #[serde(default,skip_serializing_if="Option::is_none")]
        elevation: Option<SharedDem>,
        /// Explicit sublayer of an authorized shared native vector tile archive.
        #[serde(default,skip_serializing_if="Option::is_none")]
        vector_layer: Option<String>,
    },
    Drawing { id:String, geometry:DrawingGeometry, revision:u32, #[serde(default,skip_serializing_if="Option::is_none")] host_layer_id:Option<String> },
    Catalog {
        id: String,
        source_id: String,
        table_id: String,
    },
    /// A private authorized, read-only spatial SELECT. Fingerprint and
    /// data revision are stamped by the server after metadata verification.
    Query {
        id:String,
        source_id:String,
        sql:String,
        geometry:crate::data::saved_select::GeometryContract,
        #[serde(default,skip_serializing_if="Option::is_none")]
        source_fingerprint:Option<String>,
        #[serde(default,skip_serializing_if="Option::is_none")]
        data_revision:Option<String>,
    },
}
impl ProjectSource {
    fn id(&self) -> &str {
        match self {
            Self::Asset { id, .. } | Self::Catalog { id, .. } | Self::Configured { id, .. } | Self::Drawing { id, .. } | Self::Query { id,.. }=>id,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ProjectNode {
    Group {
        id: String,
        title: String,
        /// Optional shared, catalog-bound source. Descendants retain the same
        /// explicit source alias for backwards-compatible moves out of a group.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        query_source_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        filter: Option<FilterExpr>,
        /// Optional project-local zoom gate inherited by every descendant.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min_zoom: Option<u8>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_zoom: Option<u8>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min_scale_denominator: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_scale_denominator: Option<f64>,
        children: Vec<ProjectNode>,
    },
    Layer {
        id: String,
        title: String,
        source_id: String,
        style: Style,
        /// Materialized style snapshot must equal its referenced definition.
        /// This allows older render paths to keep reading ordinary Style.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        style_ref: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hillshade: Option<HillshadeSettings>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        raster_display:Option<crate::raster_display::RasterDisplaySettings>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        filter: Option<FilterExpr>,
        #[serde(default = "yes")]
        visible: bool,
        #[serde(default = "one")]
        opacity: f32,
        #[serde(default, skip_serializing_if = "BlendMode::is_normal")]
        blend_mode: BlendMode,
        #[serde(default)]
        min_zoom: u8,
        #[serde(default = "max_zoom")]
        max_zoom: u8,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min_scale_denominator: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_scale_denominator: Option<f64>,
    },
}
fn yes() -> bool {
    true
}
fn one() -> f32 {
    1.
}
fn max_zoom() -> u8 {
    crate::tile::MAX_ZOOM
}
fn asset_ref(s: &str) -> Result<()> {
    ensure!(s.len() <= 240 && !s.contains('\\'), "invalid asset path");
    let parts: Vec<&str> = s.split('/').collect();
    ensure!(
        (2..=6).contains(&parts.len()) && matches!(parts[0], "data" | "images" | "config"),
        "invalid asset root"
    );
    for p in &parts[1..] {
        ensure!(
            !p.is_empty()
                && !p.starts_with('.')
                && p.len() <= 120
                && p.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.')),
            "invalid asset component"
        );
    }
    let ext = parts
        .last()
        .and_then(|p| p.rsplit_once('.'))
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    let allowed = match parts[0] {
        "data" => matches!(
            ext.as_str(),
            "geojson"
                | "json"
                | "gpkg"
                | "shp"
                | "shx"
                | "dbf"
                | "prj"
                | "tif"
                | "tiff"
                | "kml"
                | "gpx"
        ),
        "images" => matches!(
            ext.as_str(),
            "png" | "jpg" | "jpeg" | "webp" | "tif" | "tiff" | "mbtiles"
        ),
        "config" => ext == "json",
        _ => false,
    };
    ensure!(allowed, "asset extension not permitted");
    Ok(())
}
fn is_false(value: &bool) -> bool { !*value }
impl ProjectDraft {
    pub fn validate(&self) -> Result<()> {
        title(&self.title)?;
        let uses_shared=self.shared_dem.is_some()||self.sources.iter().any(|s|matches!(s,ProjectSource::Asset{path,..} if path.starts_with("store:")));
        ensure!(!uses_shared||std::env::var("MAP_PUBLIC_VIEWER").as_deref()!=Ok("1"),"shared datasets are operator-only");
        if let Some(dem)=&self.shared_dem{dem.validate()?;}
        ensure!(self.sources.len() <= MAX_NODES, "too many sources");
        ensure!(self.style_library.len() <= MAX_LINKED_STYLES, "too many linked style definitions");
        ensure!(self.palettes.len() <= MAX_PALETTES, "too many project palettes");
        let mut definitions: HashMap<&str, Value> = HashMap::new();
        for entry in &self.style_library {
            id(&entry.id)?;
            title(&entry.title)?;
            entry.style.validate()?;
            ensure!(entry.style.spatial_mask.is_none(), "linked style definitions cannot contain layer-specific spatial masks");
            ensure!(definitions.insert(&entry.id, serde_json::to_value(&entry.style)?).is_none(), "duplicate linked style id");
        }
        let mut palette_ids = HashSet::new();
        for palette in &self.palettes {
            id(&palette.id)?;
            title(&palette.title)?;
            ensure!(palette_ids.insert(&palette.id), "duplicate project palette id");
            ensure!((1..=MAX_PALETTE_COLORS).contains(&palette.colors.len())
                && palette.colors.iter().flatten().all(|v| (0.0..=1.0).contains(v)),
                "project palette requires 1..32 valid RGBA colors");
        }
        if let Some(v) = &self.view {
            ensure!(
                v.lon.is_finite()
                    && (-180.0..=180.0).contains(&v.lon)
                    && v.lat.is_finite()
                    && (-85.051129..=85.051129).contains(&v.lat)
                    && v.zoom <= max_zoom(),
                "invalid project view"
            );
        }
        let mut sources = HashSet::new();
        for src in &self.sources {
            id(src.id())?;
            ensure!(sources.insert(src.id()), "duplicate source");
            match src {
                ProjectSource::Drawing { id, revision, host_layer_id, .. } => { ensure!(valid_drawing_id(id) && *revision<=500,"invalid drawing source"); if let Some(host)=host_layer_id { ensure!(!host.is_empty() && host.len()<=80 && host.bytes().all(|c|c.is_ascii_alphanumeric()||matches!(c,b'-'|b'_')), "invalid drawing host layer"); } }
                ProjectSource::Asset { path, elevation, vector_layer, .. } => {
                    if let Some(layer)=vector_layer{ensure!(elevation.is_none()&&path.starts_with("store:")&&path.to_ascii_lowercase().ends_with(".mbtiles")&&!layer.is_empty()&&layer.len()<=128&&!layer.chars().any(char::is_control),"invalid shared vector MBTiles selection");}
                    if let Some(dem)=elevation{dem.validate()?;ensure!(dem.path==*path,"shared elevation declaration must match the source file");}
                    if path.starts_with("store:"){shared_store::validate(path)?;continue;}
                    asset_ref(path)?;
                    ensure!(
                        path.starts_with("data/") || path.starts_with("images/"),
                        "config is metadata only, not a layer source"
                    );
                }
                ProjectSource::Configured { layer_id, .. } => {
                    id(layer_id)?;
                }
                ProjectSource::Query{source_id,sql,geometry,source_fingerprint,data_revision,..}=>{
                    id(source_id)?;
                    ensure!(!sql.is_empty()&&sql.len()<=16*1024,"saved SELECT text exceeds profile");
                    geometry.validate()?;
                    ensure!(source_fingerprint.as_ref().is_none_or(|v|v.len()==64&&v.bytes().all(|b|b.is_ascii_hexdigit())),"invalid saved SELECT fingerprint");
                    ensure!(data_revision.as_ref().is_none_or(|v|!v.is_empty()&&v.len()<=128&&v.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'_'|b'-'|b'.'|b':'))),"invalid saved SELECT revision");
                }
                ProjectSource::Catalog {
                    source_id,
                    table_id,
                    ..
                } => {
                    id(source_id)?;
                    id(table_id)?;
                }
            }
        }
        fn visit<'a>(
            nodes: &'a [ProjectNode],
            depth: usize,
            count: &mut usize,
            ids: &mut HashSet<&'a str>,
            sources: &HashSet<&str>,
            definitions: &HashMap<&str, Value>,
            query_source: Option<&str>,
        ) -> Result<()> {
            ensure!(depth <= MAX_DEPTH, "draft group depth exceeded");
            for n in nodes {
                *count += 1;
                ensure!(*count <= MAX_NODES, "too many layers/groups");
                match n {
                    ProjectNode::Group {
                        id: name,
                        title: name_title,
                        query_source_id,
                        filter,
                        min_zoom,
                        max_zoom,
                        min_scale_denominator,
                        max_scale_denominator,
                        children,
                    } => {
                        id(name)?;
                        title(name_title)?;
                        ensure!(ids.insert(name), "duplicate node id");
                        if let Some(f) = filter {
                            f.validate()?;
                        }
                        ensure!(min_zoom.unwrap_or(0)<=max_zoom.unwrap_or(crate::tile::MAX_ZOOM)
                            && max_zoom.unwrap_or(crate::tile::MAX_ZOOM)<=crate::tile::MAX_ZOOM,
                            "invalid group zoom range");
                        ensure!(
                            crate::scale_visibility::ScaleRange::new(
                                *min_scale_denominator,
                                *max_scale_denominator
                            )
                            .valid(),
                            "invalid group scale denominator range"
                        );
                        if let Some(alias)=query_source_id {
                            ensure!(query_source.is_none(), "query groups cannot be nested");
                            ensure!(sources.contains(alias.as_str()), "unknown query group source");
                        }
                        visit(children, depth + 1, count, ids, sources, definitions, query_source_id.as_deref().or(query_source))?;
                    }
                    ProjectNode::Layer {
                        id: name,
                        title: name_title,
                        source_id,
                        style,
                        style_ref,
                        hillshade,
                        raster_display,
                        filter,
                        opacity,
                        min_zoom,
                        max_zoom,
                        min_scale_denominator,
                        max_scale_denominator,
                        ..
                    } => {
                        id(name)?;
                        title(name_title)?;
                        ensure!(ids.insert(name), "duplicate node id");
                        ensure!(sources.contains(source_id.as_str()), "unknown draft source");
                        ensure!(query_source.is_none_or(|alias|alias==source_id.as_str()),"query group children must use its source");
                        ensure!(
                            crate::scale_visibility::ScaleRange::new(
                                *min_scale_denominator,
                                *max_scale_denominator
                            )
                            .valid(),
                            "invalid layer scale denominator range"
                        );
                        style.validate()?;
                        if let Some(reference) = style_ref {
                            id(reference)?;
                            let definition=definitions.get(reference.as_str()).context("linked style definition not found")?;
                            // Compare the typed canonical values, including defaults,
                            // rather than raw JSON ordering. A stale per-layer edit
                            // cannot silently change any other layer's appearance.
                            ensure!(definition==&serde_json::to_value(style)?,"linked style snapshot differs from its definition; update every linked layer or unlink first");
                            ensure!(hillshade.is_none(),"linked vector styles cannot be combined with hillshade options");
                        }
                        if let Some(settings)=raster_display{settings.validate()?;ensure!(style_ref.is_none(),"raster display requires an independent raster layer");}
                        if let Some(settings) = hillshade {
                            settings.validate()?;
                        }
                        if let Some(f) = filter {
                            f.validate()?;
                        }
                        ensure!(
                            opacity.is_finite()
                                && (0.0..=1.0).contains(opacity)
                                && min_zoom <= max_zoom
                                && *max_zoom <= crate::tile::MAX_ZOOM,
                            "invalid layer visibility range"
                        );
                    }
                }
            }
            Ok(())
        }
        visit(&self.nodes, 1, &mut 0, &mut HashSet::new(), &sources, &definitions, None)?;
        // A hosted drawing is private to one existing node; it is not a second
        // paint layer or a reusable source. An orphan is retained for history.
        let mut hosts=HashSet::new();
        let private:HashSet<&str>=self.sources.iter().filter_map(|s|match s{ProjectSource::Drawing{id,host_layer_id:Some(_),..}=>Some(id.as_str()),_=>None}).collect();
        for source in &self.sources { if let ProjectSource::Drawing{host_layer_id:Some(host),..}=source {ensure!(hosts.insert(host.as_str()),"one drawing overlay per layer");} }
        fn check_host(nodes:&[ProjectNode],sources:&[ProjectSource],hosts:&HashSet<&str>,private:&HashSet<&str>,filtered:bool)->Result<()> {
          for n in nodes {match n {
            ProjectNode::Group{children,filter,..}=>check_host(children,sources,hosts,private,filtered||filter.is_some())?,
            ProjectNode::Layer{id,source_id,filter,style,..}=>{
                ensure!(!private.contains(source_id.as_str()),"hosted drawing cannot be a separate layer");
                if hosts.contains(id.as_str()) {ensure!(!filtered && filter.is_none() && style.spatial_mask.is_none(),"local additions do not support layer filters or spatial masks");ensure!(sources.iter().any(|s|s.id()==source_id.as_str() && matches!(s,ProjectSource::Configured{..}|ProjectSource::Catalog{..})),"local additions require a configured vector source");}
                if let Some(mask)=&style.spatial_mask {ensure!(mask.sources.iter().all(|m|!hosts.contains(m.layer_id.as_str())),"local additions cannot be spatial mask sources");}
            }
          }} Ok(())
        }
        check_host(&self.nodes,&self.sources,&hosts,&private,false)?;

        if !self.style_library.is_empty() || !self.palettes.is_empty() {
            ensure!(serde_json::to_vec_pretty(self)?.len() <= BODY_LIMIT, "project style library document exceeds storage budget");
        }
        Ok(())
    }

    /// Reject mismatches before copying canonical definitions. Callers must
    /// update every reference explicitly in a single document replacement.
    pub fn materialize_linked_styles(&mut self) -> Result<()> {
        self.validate()?;
        let definitions: HashMap<&str,&Style> = self.style_library.iter().map(|e|(e.id.as_str(),&e.style)).collect();
        fn visit(nodes:&mut [ProjectNode], definitions:&HashMap<&str,&Style>) -> Result<()> {
            for node in nodes {
                match node {
                    ProjectNode::Group{children,..}=>visit(children,definitions)?,
                    ProjectNode::Layer{style,style_ref:Some(reference),..}=>{
                        *style=(**definitions.get(reference.as_str()).context("linked style definition not found")?).clone();
                    }
                    ProjectNode::Layer{..}=>{}
                }
            }
            Ok(())
        }
        visit(&mut self.nodes,&definitions)
    }

    fn library_has_assets(&self) -> bool {
        self.style_library.iter().any(|e|e.style.pattern.is_some() || e.style.point_asset.is_some())
    }
    /// Validate every definition, including currently unused styles, in the
    /// existing project's symbol store. No global-store or other-project fallback.
    pub fn validate_library_assets(&self, patterns:&crate::pattern::PatternStore) -> Result<()> {
        let mut ids=HashSet::new();
        for entry in &self.style_library {
            if let Some(p)=&entry.style.pattern {ids.insert(p.asset_id.as_str());}
            if let Some(p)=&entry.style.point_asset {ids.insert(p.asset_id.as_str());}
        }
        for id in ids {
            patterns.get(id).context("linked style project symbol asset unavailable")?;
        }
        Ok(())
    }
}
/// Opaque validated derived raster/vector output; only the ordinary
/// project uploader can construct it.
pub struct PreparedTerrainAsset {
    path: String,
    bytes: axum::body::Bytes,
    metadata: Value,
}
#[derive(Clone)]
pub struct ProjectStore {
    inner: Arc<Inner>,
}
struct Inner {
    root: Option<PathBuf>,
    writer: Mutex<()>,
    permits: Arc<Semaphore>,
    upload_permits: Arc<Semaphore>,
    cog_jobs:cog_jobs::CogJobs,
    online_jobs:online_data::OnlineJobs,
}
impl ProjectStore {
    pub fn from_env() -> Result<Self> {
        match std::env::var("MAP_PROJECTS_DIR") {
            Ok(p) if !p.trim().is_empty() => Self::new(Some(PathBuf::from(p))),
            Ok(_) | Err(std::env::VarError::NotPresent) => Self::new(None),
            Err(e) => Err(e.into()),
        }
    }
    pub fn new(root: Option<PathBuf>) -> Result<Self> {
        let root = match root {
            Some(p) => {
                ensure!(p.is_absolute(), "MAP_PROJECTS_DIR must be absolute");
                fs::create_dir_all(&p)?;
                ensure!(
                    fs::symlink_metadata(&p)?.is_dir(),
                    "project root must be a real directory"
                );
                Some(fs::canonicalize(p)?)
            }
            None => None,
        };
        Ok(Self {
            inner: Arc::new(Inner {
                root,
                writer: Mutex::new(()),
                permits: Arc::new(Semaphore::new(4)),
                upload_permits: Arc::new(Semaphore::new(2)),
                cog_jobs:cog_jobs::CogJobs::default(),
                online_jobs:online_data::OnlineJobs::default(),
            }),
        })
    }
    pub fn enabled(&self) -> bool {
        self.inner.root.is_some()
    }
    fn root(&self) -> Result<&Path> {
        self.inner
            .root
            .as_deref()
            .context("project storage disabled")
    }
    fn project(&self, key: &str, create: bool) -> Result<Option<PathBuf>> {
        project_id(key)?;
        let root = self.root()?;
        let p = root.join(key);
        if !exists(&p)? {
            if !create {
                return Ok(None);
            }
            ensure!(
                list_dirs(root, MAX_PROJECTS)?.len() < MAX_PROJECTS,
                "project limit reached"
            );
            fs::create_dir(&p)?;
        }
        checked_dir(root, &p)?;
        Ok(Some(p))
    }
    fn styles(&self, project: &Path, create: bool) -> Result<Option<PathBuf>> {
        let p = project.join("styles");
        if !exists(&p)? {
            if !create {
                return Ok(None);
            }
            fs::create_dir(&p)?;
        }
        checked_dir(self.root()?, &p)?;
        Ok(Some(p))
    }

    /// Resolve only a regular asset within this project (installed or imported).
    /// No client-provided absolute paths or symlinks are accepted.
    pub fn resolve_asset(&self, key: &str, path: &str) -> Result<PathBuf> {
        if path.starts_with("store:"){return shared_store::resolve_ready(path);}
        asset_ref(path)?;
        let project = self.project(key, false)?.context("missing project")?;
        let root = self.root()?;
        let mut p = project.join("assets");
        checked_dir(root, &p)?;
        let parts: Vec<_> = path.split('/').collect();
        for part in &parts[..parts.len() - 1] {
            p.push(part);
            checked_dir(root, &p)?;
        }
        p.push(parts.last().unwrap());
        checked_file(root, &p)?;
        Ok(p)
    }
    /// Only the server-owned package in an existing active project.
    pub fn drawing_path(&self,key:&str,create:bool)->Result<PathBuf>{
        let _lock=self.inner.writer.lock().map_err(|_|anyhow!("storage lock poisoned"))?;
        ensure!(self.read_active(key)?.is_some(),"missing active project");
        let project=self.project(key,false)?.context("missing project")?;
        let path=project.join("drawings.gpkg");
        if !exists(&path)? {
            ensure!(create,"missing drawing package");
            std::fs::OpenOptions::new().write(true).create_new(true).open(&path)?.sync_all()?;
        }
        checked_file(self.root()?,&path)?;
        for suffix in ["drawings.gpkg-journal","drawings.gpkg-wal","drawings.gpkg-shm"]{
            let side=project.join(suffix);
            if exists(&side)?{checked_file(self.root()?,&side)?;}
        }
        Ok(path)
    }
    /// Enumerate existing project-owned DEM asset identifiers, never file paths.
    pub fn dem_asset_ids(&self,key:&str)->Result<Vec<String>>{
        let Some(p)=self.project(key,false)? else{return Ok(vec![])};
        Ok(assets(self.root()?,&p)?.into_iter().filter(|a|a.path.starts_with("images/dem/")&&a.path.ends_with(".tif")).map(|a|a.path).collect())
    }

    /// Raw elevation assets must retain their imported content-addressed
    /// identity; ordinary imagery cannot be relabeled as a DEM by a draft.
    pub fn resolve_dem_asset(&self, key: &str, path: &str) -> Result<PathBuf> {
        use sha2::{Digest, Sha256};
        let filename=path.strip_prefix("images/dem/").context("not a project DEM asset")?;
        ensure!(!filename.contains('/'), "invalid project DEM namespace");
        let (stem, hash)=filename.strip_suffix(".tif").and_then(|v|v.rsplit_once('-')).context("invalid project DEM asset name")?;
        ensure!(!stem.is_empty() && hash.len()==16 && hash.bytes().all(|v|v.is_ascii_hexdigit() && !v.is_ascii_uppercase()), "invalid project DEM content address");
        let file=self.resolve_asset(key,path)?;
        let mut reader=File::open(&file)?;
        let size=reader.metadata()?.len();
        ensure!((4..=crate::project_upload::RASTER_BYTES as u64).contains(&size),"project DEM size limit exceeded");
        let mut magic=[0u8;4];
        reader.read_exact(&mut magic)?;
        ensure!([b"II*\0", b"MM\0*", b"II+\0", b"MM\0+"].iter().any(|m|magic==**m),"not a physical GeoTIFF");
        let mut digest=Sha256::new();
        digest.update(magic);
        let mut buffer=[0u8;64*1024];
        let mut remaining=size-4;
        while remaining>0 {
            let count=reader.read(&mut buffer[..remaining.min(64*1024) as usize])?;
            ensure!(count>0,"project DEM changed during read");
            digest.update(&buffer[..count]);
            remaining-=count as u64;
        }
        let mut extra=[0u8;1];
        ensure!(reader.read(&mut extra)?==0,"project DEM changed during read");
        let actual=digest.finalize().iter().take(8).map(|b|format!("{b:02x}")).collect::<String>();
        ensure!(actual==hash,"project DEM content address does not match");
        Ok(file)
    }

    /// Only generated content-addressed paths are accepted. User names never
    /// control directories; the existing project writer serializes quota checks
    /// and publication. Existing files are never replaced.
    fn persist_upload(&self, key: &str, path: &str, data: &[u8]) -> Result<bool> {
        use crate::project_upload::{PROJECT_BYTES, PROJECT_FILES};
        asset_ref(path)?;
        ensure!(
            path.starts_with("data/uploads/") || path.starts_with("images/uploads/") || path.starts_with("images/dem/"),
            "invalid upload path"
        );
        let _guard = self
            .inner
            .writer
            .lock()
            .map_err(|_| anyhow!("storage lock poisoned"))?;
        ensure!(self.read_active(key)?.is_some(), "missing active project");
        let project = self.project(key, false)?.context("missing project")?;
        let root = self.root()?;
        let parts: Vec<_> = path.split('/').collect();
        ensure!(parts.len() == 3, "invalid upload path");
        let mut dir = project.join("assets");
        for part in [None, Some(parts[0]), Some(parts[1])] {
            if let Some(part) = part {
                dir.push(part);
            }
            if !exists(&dir)? {
                fs::create_dir(&dir)?;
            }
            checked_dir(root, &dir)?;
        }
        let target = dir.join(parts[2]);
        if exists(&target)? {
            let md = checked_file(root, &target)?;
            ensure!(
                md.len() == data.len() as u64,
                "upload conflicts with existing asset"
            );
            let mut existing = Vec::new();
            File::open(&target)?
                .take(data.len() as u64 + 1)
                .read_to_end(&mut existing)?;
            ensure!(existing == data, "upload conflicts with existing asset");
            return Ok(false);
        }
        let all = assets(root, &project)?;
        let uploaded = all.iter().filter(|a| {
            a.path.starts_with("data/uploads/") || a.path.starts_with("images/uploads/") || a.path.starts_with("images/dem/")
        });
        let (count, bytes) = uploaded.fold((0, 0u64), |(n, b), a| {
            (n + 1, b.saturating_add(a.size_bytes))
        });
        ensure!(
            all.len() < MAX_ASSETS
                && count < PROJECT_FILES
                && bytes.saturating_add(data.len() as u64) <= PROJECT_BYTES,
            "project upload quota exceeded"
        );
        let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
        tmp.write_all(data)?;
        tmp.as_file().sync_all()?;
        tmp.persist_noclobber(target).map_err(|e| e.error)?;
        Ok(true)
    }
    /// Raw DEM writes are only called by the native terrain service after its
    /// strict physical elevation validation. The storage layer constructs the
    /// content-addressed path and applies the same project upload quota.
    pub fn persist_dem_upload(&self, key: &str, name: &str, data: &[u8]) -> Result<(String, bool)> {
        let path = crate::project_upload::Format::dem_asset_path(name, data)?;
        let created = self.persist_upload(key, &path, data)?;
        Ok((path, created))
    }
    pub fn validate_dem_filename(name: &str) -> Result<()> {
        ensure!(crate::project_upload::Format::from_name(name)? == crate::project_upload::Format::Geotiff,
            "DEM requires a GeoTIFF filename");
        Ok(())
    }
    /// Prepare a terrain result with the ordinary project vector/image
    /// validator, including its geometry, raster and byte budgets.
    pub async fn prepare_terrain_result(name: &str, bytes: Vec<u8>) -> Result<PreparedTerrainAsset> {
        let format = crate::project_upload::Format::from_name(name)?;
        let (bytes, metadata) = crate::project_upload::validate(format, bytes.into()).await?;
        let path = format.asset_path(name, &bytes);
        Ok(PreparedTerrainAsset {path, bytes, metadata: serde_json::to_value(metadata)?})
    }
    /// Publish only a validated result, using the same serialized writer as
    /// ordinary uploads. This never updates the active project document.
    pub fn persist_terrain_result(&self, key: &str, asset: PreparedTerrainAsset) -> Result<Value> {
        let created = self.persist_upload(key, &asset.path, &asset.bytes)?;
        Ok(json!({"path":asset.path,"size_bytes":asset.bytes.len(),"created":created,"metadata":asset.metadata}))
    }

    /// Private namespace for project pattern assets. Callers must select an
    /// existing validated project; this never resolves user-controlled paths.
    pub fn pattern_root(&self, key: &str) -> Result<PathBuf> {
        self.optional_pattern_root(key)?.context("missing project")
    }
    pub fn optional_pattern_root(&self, key: &str) -> Result<Option<PathBuf>> {
        let Some(project) = self.project(key, false)? else {
            return Ok(None);
        };
        let path = project.join(".patterns");
        if exists(&path)? {
            checked_dir(self.root()?, &path)?;
        }
        Ok(Some(path))
    }
    // Only called after a new active document has passed validation; creating
    // this dedicated directory cannot make an invalid document active.
    pub fn prepare_pattern_root(&self, key: &str) -> Result<PathBuf> {
        let _guard = self
            .inner
            .writer
            .lock()
            .map_err(|_| anyhow!("project writer poisoned"))?;
        self.project(key, true)?.context("missing project")?;
        self.pattern_root(key)
    }
    pub fn read_active(&self, key: &str) -> Result<Option<ProjectDraft>> {
        let Some(p) = self.project(key, false)? else {
            return Ok(None);
        };
        let p = p.join("active.json");
        if !exists(&p)? {
            return Ok(None);
        }
        let draft: ProjectDraft = read_json(self.root()?, &p)?;
        draft.validate()?;
        Ok(Some(draft))
    }
    /// Local server-owned one-time migration marker. No client path is used.
    /// This keeps a later explicit user selection of tangent labels intact.
    pub fn stock_curve_upgrade_done(&self,key:&str)->Result<bool>{
        let p=self.project(key,false)?.context("missing project")?.join("stock-curved-labels-v1.json");
        if !exists(&p)?{return Ok(false);}
        read_json(self.root()?,&p)
    }
    pub fn mark_stock_curve_upgrade(&self,key:&str)->Result<()>{
        let _lock=self.inner.writer.lock().map_err(|_|anyhow!("storage lock poisoned"))?;
        let p=self.project(key,false)?.context("missing project")?.join("stock-curved-labels-v1.json");
        write_json(self.root()?,&p,&true)
    }
    /// Last repository-owned template, separate from the data/import generation.
    /// Never contains user edits: it is the baseline for a three-way paint refresh.
    pub fn builtin_style_baseline(&self,key:&str)->Result<Option<ProjectDraft>>{
        let p=self.project(key,false)?.context("missing project")?.join("builtin-style-baseline.json");
        if !exists(&p)?{return Ok(None);}
        read_json(self.root()?,&p).map(Some)
    }
    pub fn write_builtin_style_baseline(&self,key:&str,draft:&ProjectDraft)->Result<()>{
        let _lock=self.inner.writer.lock().map_err(|_|anyhow!("storage lock poisoned"))?;
        let p=self.project(key,false)?.context("missing project")?.join("builtin-style-baseline.json");
        write_json(self.root()?,&p,draft)
    }
    pub fn active_projects(&self) -> Result<Vec<(String, String)>> {
        let mut out = vec![];
        for key in list_dirs(self.root()?, MAX_PROJECTS)? {
            if let Some(active) = self.read_active(&key)? {
                out.push((key, active.title));
            }
        }
        Ok(out)
    }
    /// Store only configurations already fully validated by the live runtime.
    /// Existing draft.json remains a separate, non-executable editing surface.
    pub fn write_active(&self,key:&str,draft:&ProjectDraft)->Result<()>{
        self.write_active_versioned(key,draft,None,None).map(|_|())
    }
    pub fn write_active_versioned(&self,key:&str,draft:&ProjectDraft,expected:Option<&str>,rollback:Option<&str>)->Result<Option<String>>{
        draft.validate()?;
        let _lock=self.inner.writer.lock().map_err(|_|anyhow!("storage lock poisoned"))?;
        let assets=draft.sources.iter().any(|s|matches!(s,ProjectSource::Asset{path,..} if !path.starts_with("store:")));
        let p=self.project(key,!assets)?.context("missing project assets")?;
        self.validate_assets(&p,draft)?;
        // Reject an oversized active draft before preparing a journal entry.
        ensure!(serde_json::to_vec_pretty(draft)?.len()<=BODY_LIMIT,"stored document exceeds limit");
        if !history::enabled(){
            ensure!(expected.is_none()&&rollback.is_none(),"revision history disabled");
            write_json(self.root()?,&p.join("active.json"),draft)?;
            return Ok(None);
        }
        let active=self.read_active(key)?;
        let mut journal=history::Journal::load(self.root()?,&p,active.as_ref())?;
        journal.require(expected)?;
        let reason=if rollback.is_some(){"rollback"}else if active.is_some(){"save"}else{"initial"};
        let revision=journal.prepare(self.root()?,&p,draft,reason,rollback)?;
        write_json(self.root()?,&p.join("active.json"),draft)?;
        #[cfg(unix)]
        if let Err(_e)=File::open(&p).and_then(|f|f.sync_all()){
            tracing::warn!("revision directory sync failed after active replacement");
        }
        Ok(Some(revision))
    }
    fn history_read<T,F>(&self,key:&str,f:F)->Result<Option<T>> where F:FnOnce(history::Journal)->Result<T>{
        if !history::enabled(){return Ok(None);}
        let _lock=self.inner.writer.lock().map_err(|_|anyhow!("storage lock poisoned"))?;
        let Some(project)=self.project(key,false)? else{return Ok(None);};
        let Some(active)=self.read_active(key)? else{return Ok(None);};
        let journal=history::Journal::load(self.root()?,&project,Some(&active))?;
        f(journal).map(Some)
    }
    pub fn active_revision(&self,key:&str)->Result<Option<String>>{
        self.history_read(key,|h|Ok(h.head())).map(|v|v.flatten())
    }
    pub fn read_active_revision(&self,key:&str)->Result<Option<(ProjectDraft,Option<String>)>> {
        let _lock=self.inner.writer.lock().map_err(|_|anyhow!("storage lock poisoned"))?;
        let Some(active)=self.read_active(key)? else{return Ok(None);};
        let revision=if history::enabled(){
            let p=self.project(key,false)?.context("missing project")?;
            // A damaged history file never prevents reading/rendering the active project.
            history::Journal::load(self.root()?,&p,Some(&active)).ok().and_then(|h|h.head())
        }else{None};
        Ok(Some((active,revision)))
    }
    pub fn revision_list(&self,key:&str)->Result<Option<Value>>{self.history_read(key,|h|Ok(h.list()))}
    pub fn revision_diff(&self,key:&str,id:&str)->Result<Option<Value>>{
        self.history_read(key,|h|h.diff(id)).map(|v|v.flatten())
    }
    pub fn revision_draft(&self,key:&str,id:&str)->Result<Option<ProjectDraft>>{
        self.history_read(key,|h|h.draft(id)).map(|v|v.flatten())
    }
    fn validate_assets(&self, project: &Path, draft: &ProjectDraft) -> Result<()> {
        if let Some(dem)=&draft.shared_dem{dem.resolve()?;}
        for src in &draft.sources {
            if let ProjectSource::Asset { path, .. } = src {
                if path.starts_with("store:"){shared_store::resolve_ready(path)?;continue;}
                let mut p = project.join("assets");
                checked_dir(self.root()?, &p)?;
                let parts: Vec<&str> = path.split('/').collect();
                for part in &parts[..parts.len() - 1] {
                    p.push(part);
                    checked_dir(self.root()?, &p)?;
                }
                p.push(parts.last().unwrap());
                checked_file(self.root()?, &p)?;
            }
        }
        Ok(())
    }
}
fn exists(p: &Path) -> Result<bool> {
    match fs::symlink_metadata(p) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}
fn checked_dir(root: &Path, p: &Path) -> Result<()> {
    ensure!(
        fs::symlink_metadata(p)?.is_dir() && fs::canonicalize(p)?.starts_with(root),
        "unsafe directory"
    );
    Ok(())
}
fn checked_file(root: &Path, p: &Path) -> Result<fs::Metadata> {
    let md = fs::symlink_metadata(p)?;
    ensure!(
        md.is_file() && fs::canonicalize(p)?.starts_with(root),
        "unsafe file"
    );
    Ok(md)
}
fn list_dirs(root: &Path, cap: usize) -> Result<Vec<String>> {
    let mut names = Vec::new();
    for (i, e) in fs::read_dir(root)?.enumerate() {
        ensure!(i < MAX_SCAN, "directory scan limit");
        let e = e?;
        let n = e.file_name().to_string_lossy().into_owned();
        if e.file_type()?.is_dir() && project_id(&n).is_ok() {
            names.push(n);
            ensure!(names.len() <= cap, "directory entry limit");
        }
    }
    names.sort();
    Ok(names)
}
fn json_ids(root: &Path, cap: usize) -> Result<Vec<String>> {
    let mut names = Vec::new();
    for (i, e) in fs::read_dir(root)?.enumerate() {
        ensure!(i < MAX_SCAN, "directory scan limit");
        let e = e?;
        let n = e.file_name().to_string_lossy().into_owned();
        if let Some(k) = n.strip_suffix(".json") {
            if e.file_type()?.is_file() && id(k).is_ok() {
                names.push(k.into());
                ensure!(names.len() <= cap, "style limit");
            }
        }
    }
    names.sort();
    Ok(names)
}
fn read_json<T: serde::de::DeserializeOwned>(root: &Path, p: &Path) -> Result<T> {
    let md = checked_file(root, p)?;
    ensure!(md.len() <= BODY_LIMIT as u64, "stored JSON exceeds limit");
    let mut data = Vec::new();
    File::open(p)?
        .take(BODY_LIMIT as u64 + 1)
        .read_to_end(&mut data)?;
    ensure!(data.len() <= BODY_LIMIT, "stored JSON exceeds limit");
    Ok(serde_json::from_slice(&data)?)
}
fn write_json<T: Serialize>(root: &Path, p: &Path, value: &T) -> Result<()> {
    let parent = p.parent().context("missing storage directory")?;
    checked_dir(root, parent)?;
    if exists(p)? {
        checked_file(root, p)?;
    }
    let data = serde_json::to_vec_pretty(value)?;
    ensure!(data.len() <= BODY_LIMIT, "stored document exceeds limit");
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.write_all(&data)?;
    tmp.as_file().sync_all()?;
    tmp.persist(p).map_err(|e| e.error)?;
    Ok(())
}
#[derive(Serialize)]
struct ProjectSummary {
    id: String,
    title: String,
    has_draft: bool,
}
#[derive(Serialize)]
struct StyleSummary {
    id: String,
    title: String,
}
#[derive(Serialize)]
struct AssetMetadata {
    path: String,
    size_bytes: u64,
}
fn assets(root: &Path, project: &Path) -> Result<Vec<AssetMetadata>> {
    let base = project.join("assets");
    if !exists(&base)? {
        return Ok(vec![]);
    }
    checked_dir(root, &base)?;
    fn walk(
        root: &Path,
        dir: &Path,
        prefix: &str,
        depth: usize,
        scanned: &mut usize,
        out: &mut Vec<AssetMetadata>,
    ) -> Result<()> {
        ensure!(depth <= 5, "asset directory depth exceeded");
        for e in fs::read_dir(dir)? {
            *scanned += 1;
            ensure!(*scanned <= MAX_SCAN, "asset scan budget exceeded");
            let e = e?;
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.')
                || name.len() > 120
                || !name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
            {
                continue;
            }
            let key = format!("{prefix}/{name}");
            let ft = e.file_type()?;
            if ft.is_dir() && depth < 5 {
                checked_dir(root, &e.path())?;
                walk(root, &e.path(), &key, depth + 1, scanned, out)?;
            } else if ft.is_file() && asset_ref(&key).is_ok() {
                let md = checked_file(root, &e.path())?;
                ensure!(out.len() < MAX_ASSETS, "asset count limit reached");
                out.push(AssetMetadata {
                    path: key,
                    size_bytes: md.len(),
                });
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    let mut scanned = 0;
    for prefix in ["data", "images", "config"] {
        let p = base.join(prefix);
        if exists(&p)? && fs::symlink_metadata(&p)?.is_dir() {
            checked_dir(root, &p)?;
            walk(root, &p, prefix, 1, &mut scanned, &mut out)?;
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}
async fn blocking<T: Send + 'static, F>(store: ProjectStore, f: F) -> Reply<T>
where
    F: FnOnce(ProjectStore) -> std::result::Result<T, ApiError> + Send + 'static,
{
    if !store.enabled() {
        return Err(disabled());
    }
    let permit = store
        .inner
        .permits
        .clone()
        .try_acquire_owned()
        .map_err(|_| ApiError(StatusCode::TOO_MANY_REQUESTS, "project storage busy"))?;
    let result = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        f(store)
    })
    .await
    .map_err(|_| ApiError(StatusCode::INTERNAL_SERVER_ERROR, "storage task failed"))??;
    Ok(Json(result))
}
async fn status(State(s): State<ProjectStore>) -> Json<Value> {
    Json(json!({"enabled":s.enabled(),"draft_only":true,"uploads":false,"live_reload":false}))
}
async fn list(State(s): State<ProjectStore>) -> Reply<Value> {
    blocking(s, |s| {
        let root = s.root().map_err(failed)?;
        let mut projects = Vec::new();
        for key in list_dirs(root, MAX_PROJECTS).map_err(failed)? {
            let p = root.join(&key).join("draft.json");
            let has = exists(&p).map_err(failed)?;
            let t = if has {
                let draft: ProjectDraft = read_json(root, &p).map_err(failed)?;
                draft.validate().map_err(failed)?;
                draft.title
            } else {
                key.clone()
            };
            projects.push(ProjectSummary {
                id: key,
                title: t,
                has_draft: has,
            });
        }
        Ok(json!({"projects":projects}))
    })
    .await
}
async fn get_project(State(s): State<ProjectStore>, AxPath(key): AxPath<String>) -> Reply<Value> {
    project_id(&key).map_err(|_| invalid())?;
    blocking(s, move |s| {
        let project = s
            .project(&key, false)
            .map_err(failed)?
            .ok_or_else(missing)?;
        let p = project.join("draft.json");
        let draft: Option<ProjectDraft> = if exists(&p).map_err(failed)? {
            let d: ProjectDraft = read_json(s.root().map_err(failed)?, &p).map_err(failed)?;
            d.validate().map_err(failed)?;
            Some(d)
        } else {
            None
        };
        Ok(json!({"id":key,"draft":draft,"applied":false}))
    })
    .await
}
async fn save_draft(
    State(s): State<ProjectStore>,
    AxPath(key): AxPath<String>,
    Json(mut draft): Json<ProjectDraft>,
) -> Reply<Value> {
    project_id(&key).map_err(|_| invalid())?;
    draft.materialize_linked_styles().map_err(|_| invalid())?;
    blocking(s, move |s| {
        let _lock = s
            .inner
            .writer
            .lock()
            .map_err(|_| ApiError(StatusCode::INTERNAL_SERVER_ERROR, "storage lock failed"))?;
        // Drafts that reference assets must refer to an existing project and its
        // actual whitelisted regular files; do not create an empty dir on invalid input.
        let requires_assets = draft
            .sources
            .iter()
            .any(|src| matches!(src, ProjectSource::Asset { path,.. } if !path.starts_with("store:"))) || draft.library_has_assets();
        let project = s
            .project(&key, !requires_assets)
            .map_err(failed)?
            .ok_or_else(invalid)?;
        s.validate_assets(&project, &draft).map_err(|_| invalid())?;
        if draft.library_has_assets(){
            let root=project.join(".patterns");
            checked_dir(s.root().map_err(failed)?,&root).map_err(|_|invalid())?;
            let patterns=crate::pattern::PatternStore::at(&root).map_err(|_|invalid())?;
            draft.validate_library_assets(&patterns).map_err(|_|invalid())?;
        }
        write_json(
            s.root().map_err(failed)?,
            &project.join("draft.json"),
            &draft,
        )
        .map_err(failed)?;
        Ok(json!({"id":key,"draft":draft,"applied":false}))
    })
    .await
}
async fn list_styles(State(s): State<ProjectStore>, AxPath(key): AxPath<String>) -> Reply<Value> {
    project_id(&key).map_err(|_| invalid())?;
    blocking(s, move |s| {
        // A newly started UI project does not create storage until explicit save.
        let Some(p) = s.project(&key, false).map_err(failed)? else {
            return Ok(json!({"styles":[]}));
        };
        let Some(p) = s.styles(&p, false).map_err(failed)? else {
            return Ok(json!({"styles":[]}));
        };
        let mut styles = Vec::new();
        for name in json_ids(&p, MAX_STYLES).map_err(failed)? {
            let value: StyleTemplate =
                read_json(s.root().map_err(failed)?, &p.join(format!("{name}.json")))
                    .map_err(failed)?;
            value.validate().map_err(failed)?;
            styles.push(StyleSummary {
                id: name,
                title: value.title,
            });
        }
        Ok(json!({"styles":styles}))
    })
    .await
}
async fn get_style(
    State(s): State<ProjectStore>,
    AxPath((key, name)): AxPath<(String, String)>,
) -> Reply<Value> {
    project_id(&key).map_err(|_| invalid())?;
    id(&name).map_err(|_| invalid())?;
    blocking(s, move |s| {
        let p = s
            .project(&key, false)
            .map_err(failed)?
            .ok_or_else(missing)?;
        let p = s
            .styles(&p, false)
            .map_err(failed)?
            .ok_or_else(missing)?
            .join(format!("{name}.json"));
        if !exists(&p).map_err(failed)? {
            return Err(missing());
        }
        let value: StyleTemplate = read_json(s.root().map_err(failed)?, &p).map_err(failed)?;
        value.validate().map_err(failed)?;
        Ok(json!({"id":name,"title":value.title,"style":value.style}))
    })
    .await
}
async fn save_style(
    State(s): State<ProjectStore>,
    AxPath((key, name)): AxPath<(String, String)>,
    Json(value): Json<StyleTemplate>,
) -> Reply<Value> {
    project_id(&key).map_err(|_| invalid())?;
    id(&name).map_err(|_| invalid())?;
    value.validate().map_err(|_| invalid())?;
    blocking(s, move |s| {
        let _lock = s
            .inner
            .writer
            .lock()
            .map_err(|_| ApiError(StatusCode::INTERNAL_SERVER_ERROR, "storage lock failed"))?;
        let p = s
            .project(&key, true)
            .map_err(failed)?
            .context("missing created project")
            .map_err(failed)?;
        let dir = s
            .styles(&p, true)
            .map_err(failed)?
            .context("missing created style directory")
            .map_err(failed)?;
        let p = dir.join(format!("{name}.json"));
        if !exists(&p).map_err(failed)?
            && json_ids(&dir, MAX_STYLES).map_err(failed)?.len() >= MAX_STYLES
        {
            return Err(ApiError(
                StatusCode::CONFLICT,
                "project style limit reached",
            ));
        }
        write_json(s.root().map_err(failed)?, &p, &value).map_err(failed)?;
        Ok(json!({"id":name,"title":value.title,"style":value.style}))
    })
    .await
}
async fn list_assets(State(s): State<ProjectStore>, AxPath(key): AxPath<String>) -> Reply<Value> {
    project_id(&key).map_err(|_| invalid())?;
    blocking(s, move |s| {
        let Some(p) = s.project(&key, false).map_err(failed)? else {
            return Ok(json!({"assets":[]}));
        };
        Ok(json!({"assets":assets(s.root().map_err(failed)?,&p).map_err(failed)?}))
    })
    .await
}

// Scoped aliases keep files and templates under the same active project ID.
// Existing draft-only API remains unchanged for legacy editors.
async fn require_active(s: &ProjectStore, key: &str) -> std::result::Result<(), ApiError> {
    project_id(key).map_err(|_| invalid())?;
    let key = key.to_owned();
    let _ = blocking(s.clone(), move |s| {
        s.read_active(&key).map_err(failed)?.ok_or_else(missing)?;
        Ok(())
    })
    .await?;
    Ok(())
}
async fn scoped_list_assets(
    State(s): State<ProjectStore>,
    AxPath(key): AxPath<String>,
) -> Reply<Value> {
    require_active(&s, &key).await?;
    list_assets(State(s), AxPath(key)).await
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UploadQuery {
    name: String,
    layer: Option<String>,
}
fn upload_format(name: &str) -> std::result::Result<crate::project_upload::Format, ApiError> {
    crate::project_upload::Format::from_name(name).map_err(|_| {
        ApiError(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "supported files: .geojson, .gpkg vector, zipped .shp (.zip), .fgb, georeferenced .tif/.tiff and raster .mbtiles",
        )
    })
}
async fn dataset_body(
    req: Request,
    limit: usize,
) -> std::result::Result<axum::body::Bytes, ApiError> {
    if req
        .headers()
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        != Some("application/octet-stream")
    {
        return Err(ApiError(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "use application/octet-stream",
        ));
    }
    tokio::time::timeout(
        std::time::Duration::from_secs(30),
        axum::body::to_bytes(req.into_body(), limit),
    )
    .await
    .map_err(|_| ApiError(StatusCode::REQUEST_TIMEOUT, "dataset upload timeout"))?
    .map_err(|_| {
        ApiError(
            StatusCode::PAYLOAD_TOO_LARGE,
            "dataset exceeds upload limit",
        )
    })
}
fn dataset_error(e: anyhow::Error) -> ApiError {
    let (error_class,reason)=e.downcast_ref::<crate::project_upload::DatasetLimit>()
        .map(|limit|(limit.code(),limit.message())).unwrap_or(("invalid_dataset","dataset validation failed"));
    tracing::debug!(request_id=crate::observability::request_id(),error_class,reason,"dataset validation failed");
    // Only fixed trusted messages are returned. Never expose a GDAL stderr,
    // absolute path, source filename, metadata contents or raw anyhow error.
    let message=if error_class.starts_with("raster_"){reason}else{"invalid dataset: check selected vector layer, geometry, CRS, image bands and supported size"};
    ApiError(StatusCode::BAD_REQUEST,message)
}
async fn inspect_dataset(
    State(s): State<ProjectStore>,
    AxPath(key): AxPath<String>,
    Query(query): Query<UploadQuery>,
    req: Request,
) -> Reply<Value> {
    use crate::project_upload::{self, Format};
    require_active(&s, &key).await?;
    let format = upload_format(&query.name)?;
    if !format.requires_vector_layer() || query.layer.is_some() {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "inspect a vector container before selecting a layer",
        ));
    }
    let _permit = s
        .inner
        .upload_permits
        .clone()
        .try_acquire_owned()
        .map_err(|_| ApiError(StatusCode::TOO_MANY_REQUESTS, "dataset import busy"))?;
    let data = dataset_body(req, format.limit()).await?;
    let catalog = project_upload::inspect_vector(format, &data)
        .await
        .map_err(dataset_error)?;
    Ok(Json(
        serde_json::to_value(catalog).map_err(|e| failed(e.into()))?,
    ))
}
async fn upload_dataset(
    State(s): State<ProjectStore>,
    AxPath(key): AxPath<String>,
    Query(query): Query<UploadQuery>,
    req: Request,
) -> Reply<Value> {
    use crate::project_upload::{self, Format};
    require_active(&s, &key).await?;
    let format = upload_format(&query.name)?;
    if format.requires_vector_layer() != query.layer.is_some() {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "select exactly one layer for the inspected vector container",
        ));
    }
    let _permit = s
        .inner
        .upload_permits
        .clone()
        .try_acquire_owned()
        .map_err(|_| ApiError(StatusCode::TOO_MANY_REQUESTS, "dataset import busy"))?;
    let data = dataset_body(req, format.limit()).await?;
    let (data, meta) = project_upload::validate_selected(format, data, query.layer.as_deref())
        .await
        .map_err(dataset_error)?;
    let name = if let Some(layer) = query.layer {
        // Preserve part of both dataset and selected layer names in the
        // human-readable stem; the actual filename is server sanitized.
        format!(
            "{}-{}.geojson",
            query
                .name
                .rsplit_once('.')
                .map(|x| x.0)
                .unwrap_or_default()
                .chars()
                .take(15)
                .collect::<String>(),
            layer.chars().take(16).collect::<String>()
        )
    } else {
        query.name
    };
    let path = format.asset_path(&name, &data);
    let size = data.len();
    let result = blocking(s, move |s| {
        let created = s.persist_upload(&key, &path, &data).map_err(|_e| {
            tracing::debug!("dataset storage refused");
            ApiError(
                StatusCode::CONFLICT,
                "project data limit or asset conflict; no file was overwritten",
            )
        })?;
        Ok(json!({"path":path,"size_bytes":size,"created":created,"metadata":meta}))
    })
    .await?;
    Ok(result)
}
async fn scoped_list_styles(
    State(s): State<ProjectStore>,
    AxPath(key): AxPath<String>,
) -> Reply<Value> {
    require_active(&s, &key).await?;
    list_styles(State(s), AxPath(key)).await
}
async fn scoped_get_style(
    State(s): State<ProjectStore>,
    AxPath((key, name)): AxPath<(String, String)>,
) -> Reply<Value> {
    require_active(&s, &key).await?;
    get_style(State(s), AxPath((key, name))).await
}
async fn scoped_save_style(
    State(s): State<ProjectStore>,
    AxPath((key, name)): AxPath<(String, String)>,
    Json(value): Json<StyleTemplate>,
) -> Reply<Value> {
    require_active(&s, &key).await?;
    save_style(State(s), AxPath((key, name)), Json(value)).await
}
async fn scoped_get_draft(
    State(s): State<ProjectStore>,
    AxPath(key): AxPath<String>,
) -> Reply<Value> {
    require_active(&s, &key).await?;
    get_project(State(s), AxPath(key)).await
}
async fn scoped_save_draft(
    State(s): State<ProjectStore>,
    AxPath(key): AxPath<String>,
    Json(value): Json<ProjectDraft>,
) -> Reply<Value> {
    require_active(&s, &key).await?;
    save_draft(State(s), AxPath(key), Json(value)).await
}
pub fn active_storage_router(store: ProjectStore) -> Router {
    Router::new()
        .route("/api/store/files",get(shared_store::list).post(shared_store_upload::upload))
        .route("/api/store/browse",get(shared_store::browse))
        .route("/api/projects/{id}/assets", get(scoped_list_assets))
        .route("/api/projects/{id}/assets/import", post(upload_dataset))
        .route("/api/projects/{id}/assets/inspect", post(inspect_dataset))
        .route("/api/projects/{id}/assets/online",get(online_data::catalog).post(online_data::start))
        .route("/api/projects/{id}/assets/online/imagery-dates",get(online_data::imagery_dates))
        .route("/api/projects/{id}/assets/online/{jid}",get(online_data::status).delete(online_data::cancel))
        .route("/api/projects/{id}/assets/cog",post(cog_jobs::start))
        .route("/api/projects/{id}/assets/cog/{jid}",get(cog_jobs::status).delete(cog_jobs::cancel))
        .route("/api/projects/{id}/styles", get(scoped_list_styles))
        .route(
            "/api/projects/{id}/styles/{name}",
            get(scoped_get_style).put(scoped_save_style),
        )
        .route(
            "/api/projects/{id}/draft",
            get(scoped_get_draft).put(scoped_save_draft),
        )
        .layer(DefaultBodyLimit::max(BODY_LIMIT))
        .with_state(store)
}
pub fn router(store: ProjectStore) -> Router {
    Router::new()
        .route("/projects/status", get(status))
        .route("/projects", get(list))
        .route("/projects/{id}", get(get_project))
        .route("/projects/{id}/draft", put(save_draft))
        .route("/projects/{id}/styles", get(list_styles))
        .route(
            "/projects/{id}/styles/{name}",
            get(get_style).put(save_style),
        )
        .route("/projects/{id}/assets", get(list_assets))
        .layer(DefaultBodyLimit::max(BODY_LIMIT))
        .with_state(store)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::{to_bytes, Body},
        http::Request,
    };
    use tower::ServiceExt;
    async fn call(
        app: &Router,
        method: &str,
        uri: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header("content-type", "application/json")
            .body(
                body.map(|b| Body::from(b.to_string()))
                    .unwrap_or_else(Body::empty),
            )
            .unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let bytes = to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }
    fn store(dir: &tempfile::TempDir) -> ProjectStore {
        ProjectStore::new(Some(dir.path().to_path_buf())).unwrap()
    }
    fn style(title: &str) -> Value {
        json!({"title":title,"style":{"stroke":[1,0,0,1],"width":2,"casing":{"color":[0,0,0,1],"width":4},"label":{"field":"name"}}})
    }
    #[tokio::test]
    async fn http_templates_persist_after_restart_and_validate() {
        let dir = tempfile::tempdir().unwrap();
        let app = router(store(&dir));
        let (st, body) = call(&app, "GET", "/projects/status", None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(body["enabled"], true);
        let (st, body) = call(&app, "GET", "/projects/alpha/styles", None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(body["styles"], json!([]));
        assert!(!dir.path().join("alpha").exists());
        let (st, body) = call(
            &app,
            "PUT",
            "/projects/alpha/styles/road",
            Some(style("Дороги")),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(body["id"], "road");
        assert_eq!(body["style"]["casing"]["width"], 4.0);
        let app = router(store(&dir));
        let (st, body) = call(&app, "GET", "/projects/alpha/styles/road", None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(body["title"], "Дороги");
        assert_eq!(body["style"]["label"]["field"], "name");
        let (st, body) = call(&app, "GET", "/projects/alpha/styles", None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(body["styles"], json!([{"id":"road","title":"Дороги"}]));
        let (st, _) = call(
            &app,
            "PUT",
            "/projects/alpha/styles/road",
            Some(style("Новые дороги")),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let (st, body) = call(
            &app,
            "PUT",
            "/projects/alpha/styles/road",
            Some(json!({"title":"broken","style":{"width":999}})),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        assert!(body["error"].is_string());
        assert_eq!(
            call(&app, "GET", "/projects/alpha/styles/road", None)
                .await
                .1["title"],
            "Новые дороги"
        );
        let files = fs::read_dir(dir.path().join("alpha/styles"))
            .unwrap()
            .collect::<Vec<_>>();
        assert_eq!(files.len(), 1);
    }
    #[tokio::test]
    async fn http_draft_only_typed_filters_assets_and_groups() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("civil/assets/data")).unwrap();
        fs::write(dir.path().join("civil/assets/data/city.geojson"), b"{}").unwrap();
        fs::create_dir_all(dir.path().join("civil/assets/config")).unwrap();
        fs::write(
            dir.path().join("civil/assets/config/layout.json"),
            b"{\"never_content\":true}",
        )
        .unwrap();
        fs::write(dir.path().join("civil/assets/config/.env"), b"SECRET").unwrap();
        let app = router(store(&dir));
        let d = json!({"title":"Карта","sources":[{"kind":"asset","id":"data","path":"data/city.geojson"},{"kind":"catalog","id":"db","source_id":"dev","table_id":"roads"}],
            "nodes":[{"kind":"group","id":"g","title":"Группа","children":[{"kind":"layer","id":"r","title":"Дороги","source_id":"db","style":{},"filter":{"op":"eq","column":"class","value":"primary"}},{"kind":"layer","id":"p","title":"Парки","source_id":"data","style":{"hatch":{"color":[0,0,0,1],"spacing":8,"width":1,"angle":45}}}]}]});
        let (st, body) = call(&app, "PUT", "/projects/civil/draft", Some(d.clone())).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(body["applied"], false);
        let app = router(store(&dir));
        let (st, body) = call(&app, "GET", "/projects/civil", None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(
            body["draft"]["nodes"][0]["children"][0]["filter"]["column"],
            "class"
        );
        assert_eq!(
            call(&app, "GET", "/projects", None).await.1["projects"][0]["title"],
            "Карта"
        );
        let (st, body) = call(&app, "GET", "/projects/civil/assets", None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(
            body["assets"],
            json!([{"path":"config/layout.json","size_bytes":22},{"path":"data/city.geojson","size_bytes":2}])
        );
        assert!(!body.to_string().contains("never_content"));
        let mut bad = d.clone();
        bad["sources"][0]["path"] = json!("data/../../private.json");
        assert_eq!(
            call(&app, "PUT", "/projects/civil/draft", Some(bad))
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
        let mut bad = d.clone();
        bad["sources"][1]["dsn"] = json!("secret");
        assert!(!call(&app, "PUT", "/projects/civil/draft", Some(bad))
            .await
            .0
            .is_success());
        let mut bad = d.clone();
        bad["nodes"][0]["children"][0]["filter"] = json!({"op":"sql","sql":"select *"});
        assert!(!call(&app, "PUT", "/projects/civil/draft", Some(bad))
            .await
            .0
            .is_success());
        let mut bad = d;
        bad["sources"][0]["path"] = json!("data/missing.geojson");
        assert_eq!(
            call(&app, "PUT", "/projects/civil/draft", Some(bad))
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            call(&app, "GET", "/projects/civil", None).await.1["draft"]["title"],
            "Карта"
        );
    }
    #[tokio::test]
    async fn disabled_traversal_and_bounded_body() {
        let app = router(ProjectStore::new(None).unwrap());
        assert_eq!(
            call(&app, "GET", "/projects/status", None).await.1["enabled"],
            false
        );
        assert_eq!(
            call(&app, "PUT", "/projects/p/styles/s", Some(style("x")))
                .await
                .0,
            StatusCode::SERVICE_UNAVAILABLE
        );
        let dir = tempfile::tempdir().unwrap();
        let app = router(store(&dir));
        assert!(
            !call(&app, "PUT", "/projects/%2e%2e/styles/x", Some(style("x")))
                .await
                .0
                .is_success()
        );
        assert!(
            !call(&app, "PUT", "/projects/p/styles/%2fetc", Some(style("x")))
                .await
                .0
                .is_success()
        );
        assert_eq!(
            call(
                &app,
                "PUT",
                "/projects/p/styles/x",
                Some(json!({"title":"x".repeat(BODY_LIMIT+1),"style":{}}))
            )
            .await
            .0,
            StatusCode::PAYLOAD_TOO_LARGE
        );
        assert_eq!(
            call(&app, "PUT", "/projects/status/styles/x", Some(style("x")))
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
        assert!(!dir.path().join("p").exists());
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn symlink_escape_rejected_on_read_write_and_asset() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::write(
            outside.path().join("secret.json"),
            serde_json::to_string(&style("secret")).unwrap(),
        )
        .unwrap();
        symlink(outside.path(), dir.path().join("escape")).unwrap();
        fs::create_dir_all(dir.path().join("p/styles")).unwrap();
        symlink(
            outside.path().join("secret.json"),
            dir.path().join("p/styles/leak.json"),
        )
        .unwrap();
        fs::create_dir_all(dir.path().join("p/assets/data")).unwrap();
        symlink(
            outside.path().join("secret.json"),
            dir.path().join("p/assets/data/leak.geojson"),
        )
        .unwrap();
        let app = router(store(&dir));
        for (m, uri, body) in [
            ("GET", "/projects/escape/styles", None),
            ("GET", "/projects/p/styles/leak", None),
            ("PUT", "/projects/p/styles/leak", Some(style("new"))),
        ] {
            let (st, body) = call(&app, m, uri, body).await;
            assert!(!st.is_success());
            assert!(!body.to_string().contains("secret"));
        }
        assert_eq!(
            call(&app, "GET", "/projects/p/assets", None).await.1["assets"],
            json!([])
        );
        let draft =
            json!({"title":"x","sources":[{"kind":"asset","id":"a","path":"data/leak.geojson"}]});
        assert_eq!(
            call(&app, "PUT", "/projects/p/draft", Some(draft)).await.0,
            StatusCode::BAD_REQUEST
        );
        assert!(fs::read_to_string(outside.path().join("secret.json"))
            .unwrap()
            .contains("secret"));
    }
}
