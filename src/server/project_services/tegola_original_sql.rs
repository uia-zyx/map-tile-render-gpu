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

/// One read-only SQL stream for a complete original-source parent.
/// The ordinary provider query remains the fast path; this equivalent
/// grouped form is used only after typed single-group size admission.
/// No feature is split between pages, and oversized rows explicitly poison
/// the page rather than being filtered out. $4 is the authorized group ID.
/// The 1 MiB weighted packing target is not an admission cap: the producer
/// still enforces the independent per-page and complete-parent limits.
pub(super) fn original_page_sql(table:&str,geometry:&str,projected_geometry:&str,fields:&[(String,String)],predicate:Option<&str>,max_feature_bytes:usize,halo_px:u32)->String{
 let selected=fields.iter().map(|(expr,alias)|format!(", {expr} AS {alias}")).collect::<String>();
 let projected=fields.iter().map(|(_,alias)|format!(", CASE WHEN i=0 THEN p.{alias} END AS {alias}")).collect::<String>();
 let values=fields.iter().map(|(_,alias)|format!(", p.{alias}")).collect::<String>();
 let attr_cost=fields.iter().map(|(_,alias)|format!("+COALESCE(octet_length({alias}::text),0)*2+64")).collect::<String>();
 let predicate=predicate.map(|p|format!(" AND ({p})")).unwrap_or_default();
 let ordinary=format!("WITH tile AS MATERIALIZED(SELECT ST_TileEnvelope($1,$2,$3) tile), bounds AS MATERIALIZED(SELECT tile,ST_Expand(tile,(ST_XMax(tile)-ST_XMin(tile))*{halo_px}.0/256.0) frame FROM tile), \
 raw AS MATERIALIZED(SELECT t.\"id\" AS __rms_id,ST_XMin(Box3D({geometry})) AS __rms_x,ST_YMin(Box3D({geometry})) AS __rms_y,ST_Transform({geometry},4326) AS __rms_original,ST_AsBinary(ST_Transform({projected_geometry},4326),'NDR') AS __rms_wkb{selected} FROM {table} AS t CROSS JOIN bounds b WHERE {geometry} && b.frame AND ST_Intersects({geometry},b.frame){predicate}), \
 weighted AS MATERIALIZED(SELECT raw.*,octet_length(__rms_wkb) AS __rms_bytes,sha256(__rms_wkb) AS __rms_sha,(octet_length(__rms_wkb)+1399)/1400 AS __rms_chunks,COALESCE(2*octet_length(__rms_wkb)+256*((octet_length(__rms_wkb)+1399)/1400)+512,512){attr_cost} AS __rms_cost FROM raw), \
 buckets AS MATERIALIZED(SELECT weighted.*,COALESCE(sum(__rms_cost) OVER (ORDER BY __rms_x,__rms_y,__rms_id ROWS BETWEEN UNBOUNDED PRECEDING AND 1 PRECEDING),0)/1048576 AS __rms_bucket FROM weighted), \
 paged AS MATERIALIZED(SELECT buckets.*,dense_rank() OVER(ORDER BY __rms_bucket)-1 AS page FROM buckets), \
 packets AS(SELECT page,ST_AsMVTGeom(ST_Centroid(b.tile),b.tile,4096,1024,false) AS geom,'rmsw1:'||replace(encode(decode(md5(p.__rms_id),'hex')||int4send(i)||int4send(p.__rms_chunks)||int4send(p.__rms_bytes)||p.__rms_sha||substring(p.__rms_wkb FROM 1+i*1400 FOR 1400),'base64'),chr(10),'') AS \"__rms_full_geometry\"{projected} FROM paged p CROSS JOIN bounds b CROSS JOIN LATERAL generate_series(0,p.__rms_chunks-1) i WHERE p.__rms_bytes BETWEEN 1 AND {max_feature_bytes}), \
 page_mvt AS MATERIALIZED(SELECT p.page,ST_AsMVT(q,$4::text,4096,'geom') pbf FROM packets p CROSS JOIN LATERAL (SELECT p.geom,p.\"__rms_full_geometry\"{values}) q GROUP BY p.page), \
 page_bounds AS MATERIALIZED(SELECT page,count(*) features,COALESCE(sum(__rms_bytes),0)::bigint wkb_bytes,ST_Extent(__rms_original) bbox,coalesce(bool_and(__rms_bytes BETWEEN 1 AND {max_feature_bytes}),false) AND count(__rms_bytes)=count(*) valid FROM paged GROUP BY page) \
 SELECT p.page::bigint,p.features::bigint,p.wkb_bytes,ST_XMin(p.bbox)::float8,ST_YMin(p.bbox)::float8,ST_XMax(p.bbox)::float8,ST_YMax(p.bbox)::float8,CASE WHEN p.valid THEN m.pbf ELSE NULL END FROM page_bounds p LEFT JOIN page_mvt m USING(page) ORDER BY p.page");
 if std::env::var("MAP_TEGOLA_BENCH_ADAPTIVE_PAGES").as_deref()!=Ok("1"){return ordinary}
 // Validation-only alternative. Geometry is owned by exactly one node and
 // never clipped/duplicated. The complete original bbox determines whether
 // it may descend; crossing or halo features remain at the nearest ancestor.
 // The existing one-query producer/receipt and all hard limits are unchanged.
 let weighted=ordinary.replace(" AS __rms_y,ST_Transform", &format!(" AS __rms_y,ST_XMax(Box3D({geometry})) AS __rms_maxx,ST_YMax(Box3D({geometry})) AS __rms_maxy,ST_NPoints({projected_geometry}) AS __rms_vertices,ST_Transform"));
 let begin=weighted.find("buckets AS MATERIALIZED").expect("ordinary page packing CTE");
 let end=weighted.find("packets AS(").expect("ordinary page packet CTE");
 format!("{}{}{}", &weighted[..begin], ADAPTIVE_PACKING, &weighted[end..])
}

const ADAPTIVE_PACKING:&str=r#"node_members AS MATERIALIZED(
 SELECT w.__rms_id,d.depth,
 CASE WHEN d.depth=0 THEN 0 ELSE q.cx END cx,CASE WHEN d.depth=0 THEN 0 ELSE q.cy END cy,w.__rms_cost,w.__rms_vertices
 FROM weighted w CROSS JOIN bounds b
 CROSS JOIN LATERAL generate_series(0,LEAST(3,GREATEST(0,22-$1))) d(depth)
 CROSS JOIN LATERAL (SELECT (1<<d.depth)::float8 cells) scale
 CROSS JOIN LATERAL (SELECT floor((w.__rms_x-ST_XMin(b.tile))*scale.cells/(ST_XMax(b.tile)-ST_XMin(b.tile)))::int cx,
 floor((ST_YMax(b.tile)-w.__rms_maxy)*scale.cells/(ST_YMax(b.tile)-ST_YMin(b.tile)))::int cy,
 floor((w.__rms_maxx-ST_XMin(b.tile))*scale.cells/(ST_XMax(b.tile)-ST_XMin(b.tile)))::int maxcx,
 floor((ST_YMax(b.tile)-w.__rms_y)*scale.cells/(ST_YMax(b.tile)-ST_YMin(b.tile)))::int maxcy) q
 WHERE d.depth=0 OR (q.cx=q.maxcx AND q.cy=q.maxcy AND q.cx>=0 AND q.cy>=0 AND q.cx<scale.cells AND q.cy<scale.cells)),
 node_density AS MATERIALIZED(SELECT depth,cx,cy,sum(__rms_cost) cost,count(*) features,sum(__rms_vertices) vertices FROM node_members GROUP BY depth,cx,cy),
 owners AS MATERIALIZED(SELECT DISTINCT ON (m.__rms_id) m.__rms_id,m.depth,m.cx,m.cy
 FROM node_members m JOIN node_density n USING(depth,cx,cy)
 ORDER BY m.__rms_id,CASE WHEN n.cost<=1048576 AND n.features<=2048 AND n.vertices<=65536 THEN 0 ELSE 1 END,
 CASE WHEN n.cost<=1048576 AND n.features<=2048 AND n.vertices<=65536 THEN m.depth ELSE -m.depth END),
 adaptive_buckets AS MATERIALIZED(SELECT w.__rms_id,o.depth,o.cx,o.cy,
 GREATEST(COALESCE(sum(__rms_cost) OVER before_feature,0)/1048576,
 COALESCE(sum(__rms_vertices) OVER before_feature,0)/65536,(row_number() OVER node_order-1)/2048) AS bucket
 FROM weighted w JOIN owners o USING(__rms_id)
 WINDOW node_order AS(PARTITION BY o.depth,o.cx,o.cy ORDER BY w.__rms_x,w.__rms_y,w.__rms_id),
 before_feature AS(node_order ROWS BETWEEN UNBOUNDED PRECEDING AND 1 PRECEDING)),
 adaptive_assignment AS MATERIALIZED(SELECT __rms_id,depth,cx,cy,dense_rank() OVER(ORDER BY depth,cx,cy,bucket)-1 AS page FROM adaptive_buckets),
 adaptive_fits AS MATERIALIZED(SELECT COALESCE(max(page),-1)<128 AS ok FROM adaptive_assignment),
 baseline_buckets AS MATERIALIZED(SELECT __rms_id,COALESCE(sum(__rms_cost) OVER(ORDER BY __rms_x,__rms_y,__rms_id ROWS BETWEEN UNBOUNDED PRECEDING AND 1 PRECEDING),0)/1048576 AS bucket FROM weighted WHERE NOT (SELECT ok FROM adaptive_fits)),
 assignment AS MATERIALIZED(SELECT __rms_id,page FROM adaptive_assignment WHERE (SELECT ok FROM adaptive_fits)
 UNION ALL SELECT __rms_id,dense_rank() OVER(ORDER BY bucket)-1 AS page FROM baseline_buckets),
 paged AS MATERIALIZED(SELECT w.*,a.page FROM weighted w JOIN assignment a USING(__rms_id)),
 "#;
