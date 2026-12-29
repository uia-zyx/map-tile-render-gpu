#ifndef RUSTMAP_SDK_V1_H
#define RUSTMAP_SDK_V1_H
#include <stddef.h>
#include <stdint.h>
#ifdef __cplusplus
extern "C" {
#endif
/* ABI v1. The library owns renderer, scene and output handles (nonzero,
 * process-local IDs, never pointers). Destroy results after copying; closing
 * a renderer releases its remaining resources. IDs are not transferable
 * between renderer contexts. Calls to one context are serialized; separate
 * contexts may run concurrently. Do not unload the library during a call.
 *
 * Return 0=ok, 1=validation/engine error, 2=Rust panic (close that renderer).
 * Error text is thread-local UTF-8, valid until the next status call on that
 * thread. last_error(NULL,0) returns required bytes including NUL.
 * All non-null pointer parameters must denote valid caller-owned memory,
 * of the stated size, and input/output regions must not overlap.
 * Failed create/load/render calls with valid outputs set them to zero.
 */
enum { RUSTMAP_CPU = 0, RUSTMAP_WGPU = 1, RUSTMAP_CUDA = 2 };
enum { RUSTMAP_PNG = 0, RUSTMAP_RGBA8 = 1 };
typedef struct RustMapBuffer {
    uint64_t id;
    size_t len;
} RustMapBuffer;
uint32_t rustmap_v1_abi_version(void);
size_t rustmap_v1_last_error(uint8_t *dst, size_t cap);
int32_t rustmap_v1_renderer_create(uint32_t backend, uint64_t *out);
int32_t rustmap_v1_renderer_destroy(uint64_t renderer);
int32_t rustmap_v1_scene_load(uint64_t renderer, const uint8_t *json, size_t len, uint64_t *out);
/* Requires an sdk-gdal build and installed GDAL >=3.7 <4.0.
 * A raster handle is destroyed with scene_destroy. */
int32_t rustmap_v1_raster_load(uint64_t renderer, const uint8_t *path, size_t len, uint64_t *out);
/* Direct trusted local/private PostGIS (NoTls), bounded WGS84 AOI JSON
 * and typed catalog filter. DSN and spec are separate byte strings.
 * Snapshot is immutable; refresh by loading a replacement. */
int32_t rustmap_v1_postgis_load(uint64_t renderer, const uint8_t *dsn, size_t dsn_len,
    const uint8_t *spec_json, size_t spec_len, uint64_t *out);
int32_t rustmap_v1_scene_destroy(uint64_t renderer, uint64_t scene);
/* layers_json is a UTF-8 bottom-to-top JSON array of
 * {"scene":1,"style":{...},"opacity":1.0,"blend_mode":"normal"}.
 * "style", "opacity" and "blend_mode" may be omitted for defaults.
 * For raster handles "style" must be omitted (opacity/blend still valid).
 * Render ordinary 256x256 XYZ tiles; RGBA8 is row-major straight alpha. */
int32_t rustmap_v1_render(uint64_t renderer, uint32_t z, uint32_t x, uint32_t y,
    uint32_t format, const uint8_t *layers_json, size_t len, RustMapBuffer *out);
int32_t rustmap_v1_buffer_copy(uint64_t renderer, uint64_t id, uint8_t *dst, size_t cap);
int32_t rustmap_v1_buffer_destroy(uint64_t renderer, uint64_t id);
#ifdef __cplusplus
}
#endif
#endif
