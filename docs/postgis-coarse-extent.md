# Exact coarse polygon selection: one extent computation

For the optional existing coarse native EPSG:3857 polygon extent predicate,
PostGIS `Box3D(geometry)` is not a cheap cached bounding-box read. The
[PostGIS implementation](https://github.com/postgis/postgis/blob/3.7.0/postgis/lwgeom_box3d.c)
detoasts the geometry and computes its box from coordinates. Repeated
`ST_XMin/Max(Box3D(...))` and `ST_YMin/Max(Box3D(...))` recalculate it four
to six times on each candidate.

The exact predicate now computes a single `Box3D` inside a scalar subquery
with a deliberate `OFFSET 0` barrier to avoid expression flattening. It
keeps the previous double-precision area calculation, threshold, and the
antimeridian guards. A CASE ensures exact ST_Intersects runs only for features
that clear this existing extent test. The native indexed `way && envelope`
predicate remains unchanged and is outside CASE. On other layers, projections,
and styles without an eligible coarse extent threshold, SQL semantics and
the usual exact intersection predicate are unchanged. No approximate float
bbox, new indexes, schema changes, extra clipping, altered visibility,
longer timeout, or reimport.

Native tests compare generated WKB/JSON SQL with the original repeated-box
predicate, including grouped and count-first transport, empty/NULL/threshold
edge/antimeridian cases, and a TOASTed 1.3M vertex geometry. The real regional
CI compares broad forest, water, landuse and other green BBOX selection and WKB/attribute digests with
alternating query order at three thresholds, using actual Tula OSM data.
It records EXPLAIN ANALYZE BUFFERS and median times without requiring a
fragile CI speed ratio. This does not measure a user's separate 14.8M-row
database or promise a universal performance multiple.
