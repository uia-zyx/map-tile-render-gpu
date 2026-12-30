//! Same Tegola cache family for native-only complete feature geometry.
//! Inputs are already compiler-validated identifiers/predicates/projections.
//! Wire geometry is a standard Point marker; the original WGS84 geometry
//! remains private, authenticated, chunked and reconstructed before paint.
pub(super) fn original_geometry_sql(table:&str,geometry:&str,fields:&[(String,String)],predicate:Option<&str>,max_feature_bytes:usize)->String{
    original_geometry_sql_profile(table,geometry,geometry,fields,predicate,max_feature_bytes,64)
}
/// Actual-XYZ simplified original geometry: use the same indexed original
/// search geometry while preserving the complete post-simplification feature.
pub(super) fn original_geometry_sql_profile(table:&str,geometry:&str,projected_geometry:&str,fields:&[(String,String)],predicate:Option<&str>,max_feature_bytes:usize,halo_px:u32)->String{
    let selected=fields.iter().map(|(expr,alias)|format!(", {expr} AS {alias}")).collect::<String>();
    let projected=fields.iter().map(|(_,alias)|format!(", CASE WHEN i=0 THEN p.{alias} END AS {alias}")).collect::<String>();
    let nulls=fields.iter().map(|(_,alias)|format!(", NULL AS {alias}")).collect::<String>();
    let predicate=predicate.map(|p|format!(" AND ({p})")).unwrap_or_default();
    // Exact !BBOX! token is required by Tegola's MVT provider. The explicit
    // SELECT wrapper is necessary for provider startup/schema discovery.
    format!("SELECT geom, \"__rms_full_geometry\"{} FROM (WITH bounds AS MATERIALIZED(SELECT ST_TileEnvelope(!Z!,!X!,!Y!) tile, ST_Expand(!BBOX!,!PIXEL_WIDTH!*{halo_px}) frame), \
        raw AS MATERIALIZED(SELECT t.\"id\" AS __rms_id, ST_XMin(Box3D({geometry})) AS __rms_x, ST_YMin(Box3D({geometry})) AS __rms_y, ST_AsBinary(ST_Transform({projected_geometry},4326),'NDR') AS __rms_wkb{selected} FROM {table} AS t CROSS JOIN bounds b WHERE {geometry} && b.frame AND ST_Intersects({geometry},b.frame){predicate}), \
        prepared AS MATERIALIZED(SELECT raw.*,octet_length(__rms_wkb) AS __rms_bytes,sha256(__rms_wkb) AS __rms_sha,(octet_length(__rms_wkb)+1399)/1400 AS __rms_chunks FROM raw), \
        packets AS(SELECT ST_AsMVTGeom(ST_Centroid(b.tile),b.tile,4096,1024,false) AS geom, \
        'rmsw1:'||replace(encode(decode(md5(p.__rms_id),'hex')||int4send(i)||int4send(p.__rms_chunks)||int4send(p.__rms_bytes)||p.__rms_sha||substring(p.__rms_wkb FROM 1+i*1400 FOR 1400),'base64'),chr(10),'') AS \"__rms_full_geometry\", p.__rms_x,p.__rms_y,p.__rms_id,i AS __rms_seq{projected} FROM prepared p CROSS JOIN bounds b CROSS JOIN LATERAL generate_series(0,p.__rms_chunks-1) i WHERE p.__rms_bytes BETWEEN 1 AND {max_feature_bytes} \
        UNION ALL SELECT ST_AsMVTGeom(ST_Centroid(b.tile),b.tile,4096,1024,false),NULL,p.__rms_x,p.__rms_y,p.__rms_id,0{nulls} FROM prepared p CROSS JOIN bounds b WHERE p.__rms_bytes IS NULL OR p.__rms_bytes NOT BETWEEN 1 AND {max_feature_bytes}) \
        SELECT * FROM packets) AS original_packets ORDER BY __rms_x,__rms_y,__rms_id,__rms_seq",
        fields.iter().map(|(_,alias)|format!(", {alias}")).collect::<String>())
}
