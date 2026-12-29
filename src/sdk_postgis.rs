//! Direct, immutable, bounded native PostGIS source snapshots. No RustMap
//! HTTP service, no live database dependency after the one-time load.
use anyhow::{anyhow,ensure,Result};
use serde::Deserialize;
use crate::{catalog::{FilterExpr,TableRef},sdk::{Backend,Style,Tile,VectorScene},sources};

/// Source AOI in WGS84 lon/lat degrees, west/south/east/north (no dateline
/// crossing, each span at most 20 degrees). Filter is the same typed,
/// catalog-validated predicate used by the live source path, not SQL text.
/// The DSN is supplied separately and is never part of this source object.
#[derive(Clone,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PostgisSpec {
    pub schema:String,
    pub table:String,
    pub geometry_column:String,
    pub bbox:[f64;4],
    #[serde(default)]
    pub filter:Option<FilterExpr>,
}

/// An immutable source snapshot, reusable across all fully covered XYZ
/// scales and graphical restyles. SQL selection/AOI are fixed at load time;
/// load a replacement explicitly to refresh. Geometry, not PNG pixels, is held.
pub struct PostgisSnapshot {
    scene:VectorScene,
    bbox:[f64;4],
    source_bytes:usize,
}
impl PostgisSnapshot {
    /// Direct read-only 2D WKB snapshot from EPSG:4326/EPSG:3857, with the
    /// existing native source limits. The existing NoTls driver is for
    /// a trusted private/local database only. No DSN is retained.
    pub async fn load(dsn:&str,spec:&PostgisSpec)->Result<Self> {
        ensure!(!dsn.is_empty()&&dsn.len()<=8192,"invalid embedded PostGIS connection configuration");
        let [w,s,e,n]=spec.bbox;
        ensure!(spec.bbox.iter().all(|v|v.is_finite())&&w>=-180.&&e<=180.&&s>=-90.&&n<=90.&&e>w&&n>s
            &&e-w<=20.&&n-s<=20.,"invalid embedded snapshot AOI (WGS84, max 20 degrees on each axis)");
        let identifier=|name:&str|{
            let mut chars=name.chars();
            name.len()<=63&&matches!(chars.next(),Some(c) if c.is_ascii_alphabetic()||c=='_')
                &&chars.all(|c|c.is_ascii_alphanumeric()||c=='_')
        };
        ensure!(identifier(&spec.schema)&&identifier(&spec.table)&&identifier(&spec.geometry_column)
            &&!spec.schema.starts_with("pg_")&&spec.schema!="information_schema","invalid or system PostGIS source identifiers");
        if let Some(filter)=&spec.filter {filter.validate().map_err(|_|anyhow!("invalid typed PostGIS source filter"))?;}
        let table=TableRef{id:"sdk_snapshot".into(),schema:spec.schema.clone(),table:spec.table.clone(),geometry_column:spec.geometry_column.clone()};
        let data=sources::postgis_snapshot_data(dsn,&table,spec.bbox,spec.filter.as_ref()).await
            .map_err(|error|{
                // Never pass driver error chains, connection parameters or
                // SQL text back through an embedded language boundary.
                if let Some(kind)=error.downcast_ref::<crate::source_failure::SourceFailure>() {
                    anyhow::Error::new(*kind)
                }else if let Some(kind)=error.downcast_ref::<sources::SnapshotSourceError>(){
                    anyhow!(kind.0)
                }else{
                    anyhow!("embedded PostGIS snapshot failed; check trusted local connection, read-only permissions and source metadata")
                }
            })?;
        let source_bytes=data.bytes.len();
        let scene=VectorScene::new(data.geojson)?;
        Ok(Self{scene,bbox:spec.bbox,source_bytes})
    }
    pub fn coverage(&self)->[f64;4]{self.bbox}
    pub fn source_bytes(&self)->usize{self.source_bytes}
    pub fn metadata(&self)->crate::geometry::SceneMetadata{self.scene.metadata()}
    pub fn render_rgba(&self,tile:Tile,style:&Style,backend:Backend<'_>)->Result<Vec<u8>> {
        ensure!(Tile::new(tile.z,tile.x,tile.y)?==tile,"embedded snapshot expects ordinary XYZ tile");
        style.validate()?;
        // Never paint a partial query as if the AOI were complete. Labels,
        // symbols, declutter and aggregation geometry can require a halo
        // beyond the tile; use the conservative native source padding.
        let halo=style.query_padding().max(style.query_padding_for_zoom(tile.z));
        ensure!(halo.is_finite()&&halo>=0.,"invalid source padding");
        let b=tile.lonlat_bounds(halo);
        let a=self.bbox;
        ensure!(b[0]>=a[0]&&b[1]>=a[1]&&b[2]<=a[2]&&b[3]<=a[3],
            "tile and style halo exceed loaded PostGIS AOI; load a larger or different snapshot");
        self.scene.render_rgba(tile,style,backend)
    }
    pub fn render_png(&self,tile:Tile,style:&Style,backend:Backend<'_>)->Result<Vec<u8>>{
        crate::gpu::png(&self.render_rgba(tile,style,backend)?)
    }
}
