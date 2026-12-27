# PostGIS BBOX planner visibility

The renderer keeps exact indexed spatial membership: native geometry overlaps
the transformed requested envelope, then ST_Intersects confirms membership.
Only the one-row envelope CTE is inlined (`AS NOT MATERIALIZED`); the
native-row count and payload-budget CTEs remain materialized. No data,
filters, geometry clipping, index, timeout, or cache policy changes.

Why: materializing an opaque one-row geometry hides the envelope from a
custom PostgreSQL plan's selectivity estimation. PostgreSQL may then choose
a GiST-only nested loop even for a broad search and a very selective category.
Inlining permits constant folding and the planner chooses among existing
spatial and attribute indexes. This does not force any particular scan type.
See [PostgreSQL 16 CTE materialization](https://www.postgresql.org/docs/16/queries-with.html#QUERIES-WITH-CTE-MATERIALIZATION).

## Measured real Tula dataset

Actual regional import and SQL EXPLAIN (ANALYZE, BUFFERS), GitHub Actions
[52111023465](https://github.com/uia-zyx/map-tile-render-gpu/actions/runs/52111023465).
The test independently used both SQL shapes before and after explicit ANALYZE.

| Query | Existing envelope CTE | Inlined envelope CTE | Result |
| --- | ---: | ---: | --- |
| Overview water, first pass | 180.780 ms | 97.005 ms | 2,078 geometries, identical digest |
| Overview water, repeated after stats refresh | 175.758 ms | 97.612 ms | identical digest |
| Detail buildings, first pass | 8.071 ms | 7.619 ms | 4,080 geometries, identical digest |
| Detail buildings, repeated after stats refresh | 7.963 ms | 7.421 ms | identical digest |

The overview plan changed from one GiST Index Scan with an estimated 1 row
to a Bitmap Heap Scan with BitmapAnd (existing btree kind/category and
overview indexes); detail remained GiST Index Scan. Planning time for water
was also lower (16.615/17.504 ms vs 2.035/2.057 ms). Runs are sequential on
the same CI dataset; disk cache and planning warmup/order can affect timing.
This is representative real Tula evidence, not a benchmark of a user's
14.8 million feature database. No guaranteed speedup for every query.

The native Rust fixture compares exactly generated JSON/WKB ordinary,
membership, and native-parent SQL to the old envelope for complete sorted
feature/attribute/geometry equality, irrespective of planner result ordering.
