# Civil point-symbol and label decluttering

Optional vector leaf style, independently of `generalize`:

```json
{"point_declutter":{"priority_field":"importance","buffer_px":8,"min_zoom":0,"max_zoom":17}}
```

A numeric attribute is the priority (higher wins); missing/non-numeric values use 0. If `priority_field` is omitted, the existing label priority field is used when configured. Equal priorities have a stable coordinate hash, coordinates and rendered text tie-break; exact duplicates render once. No user-supplied SQL. A filtered category/leaf can use its own rule. **Separately requested layer PNGs cannot see each other**; this is not cross-layer priority or an inter-layer road/water barrier algorithm.

Each civil point is considered a bundle of its symbol extent and, if enabled, actual resolved text-layout bounds. Each of the two rectangles is separately padded by half `buffer_px` (0..32 px, total minimum separation). A higher-ranked candidate with any directly overlapping box suppresses the entire lower point-and-label bundle, including when that higher candidate is in turn blocked; deterministic conservative local dominance avoids unbounded greedy chain dependence. Symbols and labels query the same globally anchored decision. The old optional point grid is bypassed while this rule is active. The renderer does not move a marker, hide input data permanently, or invent a cluster point.

Existing line/polygon labels separately honor buffered label-label collision within the same layer. The new point bundle selection does not consider blocks by nonpoint geometry itself; line/polygon labels may still suppress a point label at final text placement, leaving its icon. Distinct leaf/layer styles, independent tile calls and across-layer priority require a shared composite placement plan, which is not yet implemented.

The integer XYZ zoom interval is inclusive and outside it the former behavior remains unchanged. Fixed marker radius and font size are already in screen pixels at each XYZ tile resolution (WMS mosaics then resample the selected zoom; output pixel sizes may therefore differ). World-pixel coordinate bounds, expanded source query halo (up to 1200px for labels) and the existing shared XYZ/WMS/ZIP render path prevent tile-specific re-ranking. Dense cases are bounded to 16,384 point candidates and 2M box comparisons, explicit error rather than inconsistent truncated subsets. Independent source changes between requests may change the result; no snapshot guarantee for live databases.
