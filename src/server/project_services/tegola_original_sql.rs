//! Same Tegola cache family for native-only complete feature geometry.
//! Inputs are already compiler-validated identifiers/predicates/projections.
//! Wire geometry is a standard Point marker; the original WGS84 geometry
//! remains private, authenticated, chunked and reconstructed before paint.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) enum OriginalIdentity{Osm,ContourPart}
impl OriginalIdentity{
    fn sql(self)->&'static str{match self{
        Self::Osm=>r#"t."id""#,
        Self::ContourPart=>r#"(t."source_id"::text||':'||t."part"::text)"#,
    }}
}
/// Actual-XYZ simplified original geometry: use the same indexed original
/// search geometry while preserving the complete post-simplification feature.
/// Identity is a fixed compiler-owned enum, never a request-supplied SQL expression.
pub(super) fn original_geometry_sql_profile(table:&str,geometry:&str,projected_geometry:&str,fields:&[(String,String)],predicate:Option<&str>,max_feature_bytes:usize,halo_px:u32,identity:OriginalIdentity)->String{
    let identity=identity.sql();
    let selected=fields.iter().map(|(expr,alias)|format!(", {expr} AS {alias}")).collect::<String>();
    let projected=fields.iter().map(|(_,alias)|format!(", CASE WHEN i=0 THEN p.{alias} END AS {alias}")).collect::<String>();
    let nulls=fields.iter().map(|(_,alias)|format!(", NULL AS {alias}")).collect::<String>();
    let predicate=predicate.map(|p|format!(" AND ({p})")).unwrap_or_default();
    // Exact !BBOX! token is required by Tegola's MVT provider. The explicit
    // SELECT wrapper is necessary for provider startup/schema discovery.
    format!("SELECT geom, \"__rms_full_geometry\"{} FROM (WITH bounds AS MATERIALIZED(SELECT ST_TileEnvelope(!Z!,!X!,!Y!) tile, ST_Expand(!BBOX!,!PIXEL_WIDTH!*{halo_px}) frame), \
        raw AS MATERIALIZED(SELECT {identity} AS __rms_id, ST_XMin(Box3D({geometry})) AS __rms_x, ST_YMin(Box3D({geometry})) AS __rms_y, ST_AsBinary(ST_Transform({projected_geometry},4326),'NDR') AS __rms_wkb{selected} FROM {table} AS t CROSS JOIN bounds b WHERE {geometry} && b.frame AND ST_Intersects({geometry},b.frame){predicate}), \
        prepared AS MATERIALIZED(SELECT raw.*,octet_length(__rms_wkb) AS __rms_bytes,sha256(__rms_wkb) AS __rms_sha,(octet_length(__rms_wkb)+1399)/1400 AS __rms_chunks FROM raw), \
        packets AS(SELECT ST_AsMVTGeom(ST_Centroid(b.tile),b.tile,4096,1024,false) AS geom, \
        'rmsw1:'||replace(encode(decode(md5(p.__rms_id),'hex')||int4send(i)||int4send(p.__rms_chunks)||int4send(p.__rms_bytes)||p.__rms_sha||substring(p.__rms_wkb FROM 1+i*1400 FOR 1400),'base64'),chr(10),'') AS \"__rms_full_geometry\", p.__rms_x,p.__rms_y,p.__rms_id,i AS __rms_seq{projected} FROM prepared p CROSS JOIN bounds b CROSS JOIN LATERAL generate_series(0,p.__rms_chunks-1) i WHERE p.__rms_bytes BETWEEN 1 AND {max_feature_bytes} \
        UNION ALL SELECT ST_AsMVTGeom(ST_Centroid(b.tile),b.tile,4096,1024,false),NULL,p.__rms_x,p.__rms_y,p.__rms_id,0{nulls} FROM prepared p CROSS JOIN bounds b WHERE p.__rms_bytes IS NULL OR p.__rms_bytes NOT BETWEEN 1 AND {max_feature_bytes}) \
        SELECT * FROM packets) AS original_packets ORDER BY __rms_x,__rms_y,__rms_id,__rms_seq",
        fields.iter().map(|(_,alias)|format!(", {alias}")).collect::<String>())
}

/// One read-only SQL stream for a complete original-source parent.
/// The ordinary provider query remains the fast path; this equivalent
/// grouped form is used only after typed single-group size admission.
/// No feature is split between pages, and oversized rows explicitly poison
/// the page rather than being filtered out. $4 is the authorized group ID.
/// The ordinary 1 MiB weighted packing target grows only as required by a
/// complete parent's estimated weight, within a 4 MiB target ceiling. This
/// is planning, not admission: the producer still enforces the unchanged
/// compressed/expanded per-page and complete-parent limits.
fn adaptive_min_zoom(value:Option<&str>)->u8{
 value.and_then(|v|v.parse::<u8>().ok()).filter(|v|(8..=12).contains(v)).unwrap_or(12)
}
#[cfg(test)]
#[test]
fn lower_zoom_adaptive_setting_is_explicit_and_bounded(){
 assert_eq!(adaptive_min_zoom(None),12);
 for invalid in ["7","13","0","22","-1","bad"]{assert_eq!(adaptive_min_zoom(Some(invalid)),12);}
 for zoom in 8..=12{assert_eq!(adaptive_min_zoom(Some(&zoom.to_string())),zoom);}
}
pub(super) fn original_page_sql(table:&str,geometry:&str,projected_geometry:&str,fields:&[(String,String)],predicate:Option<&str>,max_feature_bytes:usize,halo_px:u32,identity:OriginalIdentity)->String{
 let identity=identity.sql();
 let selected=fields.iter().map(|(expr,alias)|format!(", {expr} AS {alias}")).collect::<String>();
 let projected=fields.iter().map(|(_,alias)|format!(", CASE WHEN i=0 THEN p.{alias} END AS {alias}")).collect::<String>();
 let values=fields.iter().map(|(_,alias)|format!(", p.{alias}")).collect::<String>();
 let attr_cost=fields.iter().map(|(_,alias)|format!("+COALESCE(octet_length({alias}::text),0)*2+64")).collect::<String>();
 let predicate=predicate.map(|p|format!(" AND ({p})")).unwrap_or_default();
 let ordinary=format!("WITH tile AS MATERIALIZED(SELECT ST_TileEnvelope($1,$2,$3) tile), bounds AS MATERIALIZED(SELECT tile,ST_Expand(tile,(ST_XMax(tile)-ST_XMin(tile))*{halo_px}.0/256.0) frame FROM tile), \
 raw AS MATERIALIZED(SELECT {identity} AS __rms_id,ST_XMin(Box3D({geometry})) AS __rms_x,ST_YMin(Box3D({geometry})) AS __rms_y,ST_Transform({geometry},4326) AS __rms_original,ST_AsBinary(ST_Transform({projected_geometry},4326),'NDR') AS __rms_wkb{selected} FROM {table} AS t CROSS JOIN bounds b WHERE {geometry} && b.frame AND ST_Intersects({geometry},b.frame){predicate}), \
 weighted AS MATERIALIZED(SELECT raw.*,octet_length(__rms_wkb) AS __rms_bytes,sha256(__rms_wkb) AS __rms_sha,(octet_length(__rms_wkb)+1399)/1400 AS __rms_chunks,COALESCE(2*octet_length(__rms_wkb)+256*((octet_length(__rms_wkb)+1399)/1400)+512,512){attr_cost} AS __rms_cost FROM raw), \
 packing AS MATERIALIZED(SELECT GREATEST(1048576::bigint,LEAST(4194304::bigint,ceil(COALESCE(sum(__rms_cost),0)/120.0)::bigint)) AS target FROM weighted), \
 buckets AS MATERIALIZED(SELECT weighted.*,COALESCE(sum(__rms_cost) OVER (ORDER BY __rms_x,__rms_y,__rms_id ROWS BETWEEN UNBOUNDED PRECEDING AND 1 PRECEDING),0)/packing.target AS __rms_bucket FROM weighted CROSS JOIN packing), \
 paged AS MATERIALIZED(SELECT buckets.*,dense_rank() OVER(ORDER BY __rms_bucket)-1 AS page FROM buckets), \
 packets AS(SELECT page,ST_AsMVTGeom(ST_Centroid(b.tile),b.tile,4096,1024,false) AS geom,'rmsw1:'||replace(encode(decode(md5(p.__rms_id),'hex')||int4send(i)||int4send(p.__rms_chunks)||int4send(p.__rms_bytes)||p.__rms_sha||substring(p.__rms_wkb FROM 1+i*1400 FOR 1400),'base64'),chr(10),'') AS \"__rms_full_geometry\"{projected} FROM paged p CROSS JOIN bounds b CROSS JOIN LATERAL generate_series(0,p.__rms_chunks-1) i WHERE p.__rms_bytes BETWEEN 1 AND {max_feature_bytes}), \
 page_mvt AS MATERIALIZED(SELECT p.page,ST_AsMVT(q,$4::text,4096,'geom') pbf FROM packets p CROSS JOIN LATERAL (SELECT p.geom,p.\"__rms_full_geometry\"{values}) q GROUP BY p.page), \
 page_bounds AS MATERIALIZED(SELECT page,count(*) features,COALESCE(sum(__rms_bytes),0)::bigint wkb_bytes,ST_Extent(__rms_original) bbox,coalesce(bool_and(__rms_bytes BETWEEN 1 AND {max_feature_bytes}),false) AND count(__rms_bytes)=count(*) valid,COALESCE(max(__rms_bytes),0)::bigint largest_feature_wkb,count(*) FILTER(WHERE __rms_bytes>{max_feature_bytes}) oversize_features,count(*) FILTER(WHERE __rms_bytes IS NULL OR __rms_bytes<1) missing_features FROM paged GROUP BY page) \
 SELECT p.page::bigint,p.features::bigint,p.wkb_bytes,ST_XMin(p.bbox)::float8,ST_YMin(p.bbox)::float8,ST_XMax(p.bbox)::float8,ST_YMax(p.bbox)::float8,CASE WHEN p.valid THEN m.pbf ELSE NULL END,p.largest_feature_wkb,p.oversize_features,p.missing_features FROM page_bounds p LEFT JOIN page_mvt m USING(page) ORDER BY p.page");
 // Existing generations and scheduled source geometry remain on their exact
 // frozen SQL contract. New unscheduled managed original sources may choose
 // the bounded hybrid. Both paths use one source query and one receipt.
 let adaptive=match std::env::var("MAP_TEGOLA_ADAPTIVE_XYZ"){Ok(v)=>v=="1",Err(std::env::VarError::NotPresent)=>true,Err(_)=>false};
 if halo_px!=64||!adaptive{return ordinary}
 let raw=ordinary.replace(" AS __rms_y,ST_Transform",&format!(" AS __rms_y,ST_XMax(Box3D({geometry})) AS __rms_maxx,ST_YMax(Box3D({geometry})) AS __rms_maxy,ST_NPoints({projected_geometry})::bigint AS __rms_vertices,ST_Transform"));
 // The Go packer retains its original 1 MiB per-feature memory bound.
 // A larger complete managed feature takes the SQL root-page path in the
 // same materialized query; no failed first request, no repeat SQL.
 let min_zoom=adaptive_min_zoom(std::env::var("MAP_TEGOLA_ADAPTIVE_MIN_ZOOM").ok().as_deref());
 let raw=raw.replace("packing AS MATERIALIZED",&format!("choice AS MATERIALIZED(SELECT $1>={min_zoom} AND count(*)<=100000 AND COALESCE(sum(__rms_cost),0)<=33554432 AND count(__rms_bytes)=count(*) AND count(__rms_vertices)=count(*) AND COALESCE(bool_and(__rms_bytes BETWEEN 1 AND LEAST({max_feature_bytes},1048576) AND __rms_vertices BETWEEN 1 AND 16777216),true) AS use_go FROM weighted), packing AS MATERIALIZED"));
 let raw=raw.replace("AS target FROM weighted),","AS target FROM weighted CROSS JOIN choice WHERE NOT choice.use_go),");
 let raw=raw.replace("FROM weighted CROSS JOIN packing),","FROM weighted CROSS JOIN packing CROSS JOIN choice WHERE NOT choice.use_go),");
 let final_at=raw.find(" SELECT p.page::bigint").expect("ordinary page output");
 let raw_attrs=fields.iter().map(|(_,alias)|format!(", w.{alias}")).collect::<String>();
 let null_attrs=fields.iter().map(|(_,alias)|format!(", NULL AS {alias}")).collect::<String>();
 format!("/*rms_go_spatial_xyz_hybrid_v1*/{} SELECT 0::int AS __rms_mode,w.__rms_id::text AS __rms_id,w.__rms_x,w.__rms_y,w.__rms_maxx,w.__rms_maxy,ST_XMin(Box3D(w.__rms_original)),ST_YMin(Box3D(w.__rms_original)),ST_XMax(Box3D(w.__rms_original)),ST_YMax(Box3D(w.__rms_original)),w.__rms_vertices,w.__rms_wkb,$4::text,w.__rms_cost::bigint{raw_attrs},NULL::bigint AS __rms_page_id,NULL::bigint,NULL::bigint,NULL::float8,NULL::float8,NULL::float8,NULL::float8,NULL::bytea,NULL::bigint AS __rms_largest_feature_wkb,NULL::bigint AS __rms_oversize_features,NULL::bigint AS __rms_missing_features FROM weighted w CROSS JOIN choice WHERE choice.use_go UNION ALL SELECT 1::int,NULL::text,NULL::float8,NULL::float8,NULL::float8,NULL::float8,NULL::float8,NULL::float8,NULL::float8,NULL::float8,NULL::bigint,NULL::bytea,NULL::text,NULL::bigint{null_attrs},2147483648::bigint+p.page,p.features::bigint,p.wkb_bytes,ST_XMin(p.bbox)::float8,ST_YMin(p.bbox)::float8,ST_XMax(p.bbox)::float8,ST_YMax(p.bbox)::float8,CASE WHEN p.valid THEN m.pbf ELSE NULL END,p.largest_feature_wkb,p.oversize_features,p.missing_features FROM page_bounds p LEFT JOIN page_mvt m USING(page) ORDER BY __rms_mode,__rms_x,__rms_y,__rms_id,__rms_page_id", &raw[..final_at])
}
