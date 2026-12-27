# CUDA raster workload and failure diagnosis

A dense composite scene may exceed the old 125,000 triangle-to-bin reference
limit even if the vertex count and each source query are within their budgets.
This is one possible explanation for a base raster failure; earlier generic 500
logs cannot establish whether the limit or a driver operation failed.

The CUDA renderer still uses the same native kernel, vertex ABI, 16×16 pixel
bins, four sample positions, ordered blending, mask atlas and single resolve
per output pixel. It now partitions the disjoint bins into at most four
contiguous spatial passes, each with at most 125,000 references. Vertices and
masks are uploaded once; each pass uploads its compact offsets/reference list
and reads a native tile, copying **only** its disjoint output bins. No triangle,
pixel contribution, or style is dropped; no resolved RGBA passes are blended
on top of each other. Ordinary single-pass tiles take the same kernel path and
one readback. The strict bounds remain 4 million vertices, 500,000 total
references, 125,000 references per individual bin and at most four launches.
A request outside those limits receives a typed 422 instead of a generic 500.
This does not change CPU mode or silently fall back to CPU.

* `cuda_raster_budget` / `cuda_vertex_budget`: HTTP 422; reduce geometry
  complexity/visible layers or zoom in. No partial success or PNG cache entry.
* `cuda_driver_error`: HTTP 503 for memory/device/context availability
  errors, otherwise HTTP 500 for an actual driver failure. The safe fixed
  operation and numeric driver status distinguish allocation, transfer,
  launch, synchronization, context and readback. No automatic retry.
* `cuda_raster_plan` DEBUG: request ID, z/x/y, vertex/mask/reference and
  spatial pass counts. Budget and driver failures produce WARN events with
  the same request ID and tile; no raw SQL, source paths or credentials.

The CI host oracle compiles the **unchanged** kernel arithmetic with FMA
disabled, verifies exact premultiplied RGBA before resolve and exact final
RGBA against native CPU for a dense mixed-alpha/masked fixture rejected by the
old capacity, and checks hard limits. CUDA image CI compiles PTX and SM89 CUBIN
and verifies strict no-device rejection. Neither host oracle nor image compile
establishes physical RTX 4060 performance; hardware testing remains separate.
