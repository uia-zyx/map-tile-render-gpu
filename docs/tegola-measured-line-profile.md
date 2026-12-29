# Measured native line profile (diagnostic, not default)

Standard Tegola MVT remains the single persisted vector data cache. Complete-feature
dash/repeat/midpoint phase is otherwise lost when MVT clips a line. The diagnostic
profile adds one explicitly declared scalar key, `__rms_line_measure`, only to
source groups that need native unsimplified line phase. It does not duplicate
full original geometry or create another disk cache.

The immutable generation manifest sets `native_line_measures: true` and
`native_line_measure_encoding: "rmsm1"`. Authorization must be an attested
stable managed source ID; no arbitrary client SQL or hidden source ID projection.
The source SQL uses native PostGIS `ST_AddMeasure` on each original path,
exact consecutive duplicate removal, a fast path for complete paths inside
the rectangular buffer, and ordered segment clipping only for crossing paths.
Locate-along is used only on individual source segments, never on a retraced
whole path. It verifies the exact encoded XY sequence, rejecting collapsed or
mutated fragments before cache publication.

The standard scalar is `rmsm1:` + canonical base64 of big-endian bytes:
16-byte opaque source identity, 4-byte part, 4-byte fragment sequence, 8-byte
full length (IEEE754 metres), 2-byte count, then count records of 8-byte
cumulative metres, 2-byte signed X and 2-byte signed Y. PostgreSQL built-in
binary send functions and Rust base64 preserve exact floating point values.
At most 96 vertices and the existing 2048-byte scalar bound; no new dependency.
Native validation checks marker, length, count, finite monotonic M, source
totals and fragment nonoverlap, exact MVT vertex sequence, bounded geometry
and the existing immutable generation proof. The raw PBF remains usable by
MapLibre; it need not interpret this property.

Only original phase is supplied. Unsimplified native dash and Tangent
Auto/Line label anchors can use it; curved text, active source-dependent
generalization, arrows, polygon complete anchors, and unsupported collision
coverage remain explicit blockers. Native label ties use stable source/part
identity; old arbitrary whole-geometry hash order is not claimed. A label-only
read from a coarser tile of the same generation can cover the established
native halo without substituting coarse base geometry. No automatic production
activation or dense migration is inferred from this diagnostic.

## Local actual evidence (disposable PostgreSQL 17.12 / PostGIS 3.5,
native CPU, synthetic source)

Two adjacent z22 tiles, 2 retraced/self-crossing source lines:
- Actual ordered SQL: 4/4 valid fragments both, exact zero-length segment
  duplicate insertion preserves both raw compact PBF byte hashes.
- JSON scalar raw PBF 988/1066 bytes → compact 571/610 bytes.
- Native measured dash in earlier actual CPU fixture: IoU .562/.718 baseline
  → 1.0/.999; measured short Tangent midpoint/repeat IoU 1.0 on both,
  equal-priority measured full-parent vs clipped identity IoU 1.0 on both.
- Same-generation z18 label source for z22 long seam text (768px search,
  physical grid 1 target pixel): native IoU 1.0/.828; every ink pixel within
  one pixel of independent unquantized reference. Not lossless parity.

5,002 input line fixture (20k segments, 5,004 valid measured fragments),
`EXPLAIN ANALYZE BUFFERS`, JIT disabled only on disposable connection:

| Source query | Execution ms (2 runs) | Raw PBF bytes |
|---|---:|---:|
| Ordinary MVT | 42.39 / 30.97 | 213,755 |
| Original global ordered measure | 10,492.69 / 10,962.13 | 1,578,878 |
| Materialized barriers | 8,813.12 / 8,411.55 | 1,578,878 |
| Per-path native ST_AddMeasure | 2,263.61 / 1,162.90 | 1,568,878 |
| Complete-in-buffer fast path | 651.04 / 573.34 | 1,568,878 |
| Compact scalar, same fast path | 578.54 / 254.71 | 929,203 |

These are synthetic local measurements, not user hardware or full regional
performance. Compact warm measured SQL is still materially more expensive
than ordinary MVT, so use only for authorized groups requiring native phase.
Tiny original ordered query with JIT on: 3,554.95ms versus 9.26ms with JIT off.
A disposable connection can disable JIT to reproduce these measurements.
Pinned Tegola v0.21.2 replaces the PG runtime-parameter map in BuildDBConfig;
therefore a URI `options=-c jit=off` alone is not proof of JIT being off in
actual production. If appropriate, an operator may configure its dedicated
read-only database role. Do not change server-wide settings.

The actual Go Tegola persistent producer → strict Rust proof → native PNG
workflow remains the product gate; these direct PostGIS and CPU diagnostics
are not a replacement for it.

## Opt-in shared overlay tier

Set `MAP_TEGOLA_MEASURED_PREVIEW=1` and
`MAP_TEGOLA_SPLIT_OVERLAY_PREVIEW=1` before compiling a supported saved
managed line source. The compiler records explicit `overlay_profile:
"measured_tangent"` on the saved binding and reports
`coarser_overlay_quantization`; activation still requires explicit quantized
preview authorization. A legacy binding never silently changes profile.

For ordinary composite XYZ, the renderer uses the selected physical detail
key for base geometry and the finest covering ancestor for the shared native
label search (at least 1200px in target space). The latter is another physical
tile of the same immutable Tegola map, with the same source group and proof,
not a new cache or direct SQL fallback. An inactive label needs no overlay key.
If both keys coincide the scene is fetched and decoded once. A request-local
memo permits at most three distinct physical source keys, shares membership
scene memory/concurrency budgets, and is dropped after the render. Expanded
metatiles and individual layer rendering retain their strict original
single-key coverage contract; point, polygon, curved text and generalization
are not admitted to this split profile.

Two adjacent synthetic measured z22 detail tiles using z17 overlay keys had
exact native dashed base, shared label and composite masks (IoU 1 for both),
and exactly one retained label candidate per tile, against independent full
source geometry. This is a bounded fixture, not a claim for arbitrary maps.
Distinct cold physical keys may require distinct Tegola fills; ready warm
reads require no database or producer. The actual PostGIS/Go test measures
exact key count, retained bytes, and source SQL, then stops the producer before
comparing the identical warm output. Quantization, density and source
coverage remain explicit limitations.
