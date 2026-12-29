//! Diagnostic ordered native line measure SQL. The saved-project compiler
//! supplies only already-authorized identifiers, scalar projection aliases
//! and typed/catalog-compiled predicates. Never pass client SQL here.
//! ST_LineLocatePoint is used exclusively on each original two-point
//! segment, so self-retraces and intersections cannot change path identity.
//! Each contiguous clipped part remains in original direction and includes
//! cumulative metric measures. Quantization mutation is emitted as an
//! invalid marker for strict native rejection, never as silently lost data.
pub(super) fn measured_line_sql(
    table:&str,geometry_expr:&str,bbox_predicate:&str,
    fields:&[(String,String)],predicate:Option<&str>,id_expr:&str
)->String{
    let source_fields=fields.iter().map(|(expr,alias)|format!(", {expr} AS {alias}")).collect::<String>();
    let output_fields=fields.iter().map(|(_,alias)|format!(", r.{alias}")).collect::<String>();
    let predicate=predicate.map_or(String::new(),|p|format!(" AND ({p})"));
    format!(r#"
WITH bounds AS MATERIALIZED (
 SELECT ST_TileEnvelope(!Z!,!X!,!Y!) AS tile,
        ST_Expand(ST_TileEnvelope(!Z!,!X!,!Y!),!PIXEL_WIDTH!*64) AS frame,
        (ST_XMax(ST_TileEnvelope(!Z!,!X!,!Y!))-ST_XMin(ST_TileEnvelope(!Z!,!X!,!Y!)))/4096.0 AS grid
), raw AS MATERIALIZED (
 SELECT row_number() OVER () AS source_row, md5(({id_expr})::text) AS source_key,
        {geometry_expr} AS original{source_fields}
 FROM {table} AS t CROSS JOIN bounds AS b WHERE ({bbox_predicate}){predicate}
), parts AS (
 SELECT r.source_row, r.source_key, COALESCE(d.path[1],0) AS part, d.geom AS original
 FROM raw AS r CROSS JOIN LATERAL ST_Dump(r.original) AS d
), segments AS MATERIALIZED (
 SELECT p.source_row,p.source_key,p.part,d.path[1] AS seg_i,d.geom AS segment,
        ST_Length(d.geom) AS len
 FROM parts AS p CROSS JOIN LATERAL ST_DumpSegments(p.original) AS d
), measured AS (
 SELECT s.*, COALESCE(sum(len) OVER (PARTITION BY source_row,part ORDER BY seg_i ROWS BETWEEN UNBOUNDED PRECEDING AND 1 PRECEDING),0) AS base_m,
        sum(len) OVER (PARTITION BY source_row,part) AS total_m,
        bool_and(len>0) OVER(PARTITION BY source_row,part) AS no_zero_segments
 FROM segments AS s
), intersected AS (
 SELECT m.*, ST_Intersection(m.segment,b.frame) AS piece
 FROM measured AS m CROSS JOIN bounds AS b
 WHERE m.len>0 AND m.segment && b.frame
), locations AS (
 SELECT i.*, ST_LineLocatePoint(i.segment,ST_StartPoint(i.piece)) AS a,
        ST_LineLocatePoint(i.segment,ST_EndPoint(i.piece)) AS z
 FROM intersected AS i WHERE GeometryType(i.piece)='LINESTRING' AND ST_Length(i.piece)>0
), oriented AS (
 SELECT l.*,least(a,z) AS lo,greatest(a,z) AS hi,
        ST_LineInterpolatePoint(segment,least(a,z)) AS first_p,
        ST_LineInterpolatePoint(segment,greatest(a,z)) AS last_p
 FROM locations AS l
), split AS (
 SELECT o.*,CASE WHEN lag(seg_i) OVER w=seg_i-1 AND lag(hi) OVER w=1.0 AND lo=0.0 THEN 0 ELSE 1 END AS begins
 FROM oriented AS o WINDOW w AS(PARTITION BY source_row,part ORDER BY seg_i)
), numbered AS MATERIALIZED (
 SELECT s.*, sum(begins) OVER(PARTITION BY source_row,part ORDER BY seg_i ROWS UNBOUNDED PRECEDING)-1 AS sequence
 FROM split AS s
), vertices AS (
 SELECT source_row,source_key,part,sequence,total_m,no_zero_segments,2*seg_i AS ord,
        first_p AS point,base_m+lo*len AS measure FROM numbered WHERE begins=1
 UNION ALL
 SELECT source_row,source_key,part,sequence,total_m,no_zero_segments,2*seg_i+1,
        last_p,base_m+hi*len FROM numbered
), fragments AS (
 SELECT source_row,source_key,part,sequence,total_m,bool_and(no_zero_segments) AS no_zero_segments,
        ST_MakeLine(point ORDER BY ord) AS path,array_agg(measure ORDER BY ord) AS measures
 FROM vertices GROUP BY source_row,source_key,part,sequence,total_m
), snapped AS MATERIALIZED (
 SELECT f.*,ST_AsMVTGeom(path,b.tile,4096,1024,false) AS encoded,
        (SELECT jsonb_agg(jsonb_build_array(round((ST_X(d.geom)-ST_XMin(b.tile))/b.grid),round((ST_YMax(b.tile)-ST_Y(d.geom))/b.grid)) ORDER BY d.path)
         FROM ST_DumpPoints(f.path) AS d) AS expected_xy
 FROM fragments AS f CROSS JOIN bounds AS b
), verified AS (
 SELECT s.*,(SELECT jsonb_agg(jsonb_build_array(ST_X(d.geom),ST_Y(d.geom)) ORDER BY d.path)
             FROM ST_DumpPoints(s.encoded) AS d) AS actual_xy
 FROM snapped AS s
)
SELECT CASE WHEN GeometryType(v.encoded)='LINESTRING' THEN v.encoded ELSE ST_MakeLine(ST_MakePoint(0,0),ST_MakePoint(1,0)) END AS geom,
 CASE WHEN v.source_key IS NOT NULL AND v.no_zero_segments AND v.total_m>0 AND v.total_m<=1e9
       AND cardinality(v.measures) BETWEEN 2 AND 96 AND v.expected_xy=v.actual_xy
       AND GeometryType(v.encoded)='LINESTRING'
      THEN jsonb_build_object('id',v.source_key,'part',v.part,'sequence',v.sequence,'total_m',v.total_m,'m',v.measures,'xy',v.actual_xy)::text
      ELSE NULL END AS "__rms_line_measure"{output_fields}
FROM verified AS v JOIN raw AS r USING(source_row)
ORDER BY v.source_key,v.part,v.sequence
"#)
}
#[cfg(test)]
mod tests{
    #[test]
    fn exact_ordered_segment_query_has_no_unbounded_feature_payload(){
        let sql=super::measured_line_sql("\"map_region\".\"lines\"","t.\"way\"","t.\"way\" && b.frame",&[(String::from("t.\"name\""),String::from("\"name\""))],Some("t.\"kind\" = 'road'"),"t.\"id\"");
        assert!(sql.contains("ST_DumpSegments")&&sql.contains("ST_LineLocatePoint(i.segment")&&sql.contains("expected_xy=v.actual_xy"));
        assert!(sql.contains("ELSE NULL END AS \"__rms_line_measure\"")&&sql.contains("r.\"name\""));
        assert!(!sql.contains("ST_AsEWKB"));
    }
}
