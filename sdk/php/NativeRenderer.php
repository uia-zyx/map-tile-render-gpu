<?php
declare(strict_types=1);

namespace RustMap;

final class NativeError extends \RuntimeException {}

/** Direct local renderer, not an HTTP API. Enable PHP's FFI (trusted code only). */
final class NativeRenderer
{
    private \FFI $ffi;
    private int $id = 0;

    public function __construct(string $backend = 'cpu', ?string $library = null)
    {
        $library = $library ?? (getenv('RUSTMAP_LIBRARY') ?: null);
        if ($library === null) {
            throw new NativeError('Set RUSTMAP_LIBRARY to the locally built RustMap shared library');
        }
        $this->ffi = \FFI::cdef(<<<'C'
typedef struct RustMapBuffer { uint64_t id; size_t len; } RustMapBuffer;
uint32_t rustmap_v1_abi_version(void);
size_t rustmap_v1_last_error(uint8_t *dst, size_t cap);
int32_t rustmap_v1_renderer_create(uint32_t backend, uint64_t *out);
int32_t rustmap_v1_renderer_destroy(uint64_t renderer);
int32_t rustmap_v1_scene_load(uint64_t renderer, const uint8_t *json, size_t len, uint64_t *out);
int32_t rustmap_v1_raster_load(uint64_t renderer, const uint8_t *path, size_t len, uint64_t *out);
int32_t rustmap_v1_postgis_load(uint64_t renderer, const uint8_t *dsn, size_t dsn_len, const uint8_t *spec_json, size_t spec_len, uint64_t *out);
int32_t rustmap_v1_scene_destroy(uint64_t renderer, uint64_t scene);
int32_t rustmap_v1_render(uint64_t renderer, uint32_t z, uint32_t x, uint32_t y,
    uint32_t format, const uint8_t *layers_json, size_t len, RustMapBuffer *out);
int32_t rustmap_v1_buffer_copy(uint64_t renderer, uint64_t id, uint8_t *dst, size_t cap);
int32_t rustmap_v1_buffer_destroy(uint64_t renderer, uint64_t id);
C, $library);
        if ($this->ffi->rustmap_v1_abi_version() !== 1) {
            throw new NativeError('Unsupported RustMap ABI (expected v1)');
        }
        $code = match ($backend) {
            'cpu' => 0, 'wgpu' => 1, 'cuda' => 2,
            default => throw new \InvalidArgumentException("Unknown backend: $backend"),
        };
        $out = $this->ffi->new('uint64_t');
        $this->check($this->ffi->rustmap_v1_renderer_create($code, \FFI::addr($out)));
        $this->id = $out->cdata;
    }

    private function check(int $status): void
    {
        if ($status === 0) { return; }
        $len = $this->ffi->rustmap_v1_last_error(null, 0);
        $buf = $this->ffi->new("uint8_t[$len]");
        $this->ffi->rustmap_v1_last_error($buf, $len);
        throw new NativeError(\FFI::string($buf, $len - 1), $status);
    }

    private function open(): int
    {
        if ($this->id === 0) { throw new NativeError('Renderer is closed'); }
        return $this->id;
    }

    private function input(string $json): \FFI\CData
    {
        $len = max(1, strlen($json));
        $buf = $this->ffi->new("uint8_t[$len]");
        if ($json !== '') { \FFI::memcpy($buf, $json, strlen($json)); }
        return $buf;
    }

    public function loadGeoJSON(array|object|string $data): int
    {
        $json = is_string($data) ? $data : json_encode($data, JSON_THROW_ON_ERROR | JSON_UNESCAPED_UNICODE);
        $buf = $this->input($json);
        $out = $this->ffi->new('uint64_t');
        $this->check($this->ffi->rustmap_v1_scene_load($this->open(), $buf, strlen($json), \FFI::addr($out)));
        return $out->cdata;
    }

    public function loadFile(string $path): int
    {
        $data = file_get_contents($path, false, null, 0, 32 * 1024 * 1024 + 1);
        if ($data === false) { throw new NativeError('Cannot read GeoJSON'); }
        if (strlen($data) > 32 * 1024 * 1024) { throw new NativeError('SDK GeoJSON exceeds 32 MiB'); }
        return $this->loadGeoJSON($data);
    }

    public function loadRasterFile(string $path): int
    {
        $buf = $this->input($path);
        $out = $this->ffi->new('uint64_t');
        $this->check($this->ffi->rustmap_v1_raster_load($this->open(), $buf, strlen($path), \FFI::addr($out)));
        return $out->cdata;
    }

    public function loadPostGIS(string $dsn, array $spec): int
    {
        $json = json_encode($spec, JSON_THROW_ON_ERROR | JSON_UNESCAPED_UNICODE);
        $credentials = $this->input($dsn);
        $payload = $this->input($json);
        $out = $this->ffi->new('uint64_t');
        $this->check($this->ffi->rustmap_v1_postgis_load($this->open(), $credentials, strlen($dsn),
            $payload, strlen($json), \FFI::addr($out)));
        return $out->cdata;
    }

    public function unload(int $scene): void
    {
        $this->check($this->ffi->rustmap_v1_scene_destroy($this->open(), $scene));
    }

    public function render(int $z, int $x, int $y, array $layers, string $format = 'png'): string
    {
        foreach ([$z,$x,$y] as $v) {
            if ($v < 0 || $v > 0xFFFFFFFF) { throw new \InvalidArgumentException('XYZ must be unsigned 32-bit integers'); }
        }
        $formatCode = match ($format) {
            'png' => 0, 'rgba' => 1,
            default => throw new \InvalidArgumentException('Format must be png or rgba'),
        };
        $json = json_encode($layers, JSON_THROW_ON_ERROR | JSON_UNESCAPED_UNICODE);
        $buf = $this->input($json);
        $out = $this->ffi->new('RustMapBuffer');
        $renderer = $this->open();
        $this->check($this->ffi->rustmap_v1_render($renderer, $z, $x, $y, $formatCode, $buf, strlen($json), \FFI::addr($out)));
        try {
            $len = $out->len;
            $result = $this->ffi->new("uint8_t[$len]");
            $this->check($this->ffi->rustmap_v1_buffer_copy($renderer, $out->id, $result, $len));
            return \FFI::string($result, $len);
        } finally {
            $this->check($this->ffi->rustmap_v1_buffer_destroy($renderer, $out->id));
        }
    }

    public function renderPNG(int $z, int $x, int $y, array $layers): string
    {
        return $this->render($z, $x, $y, $layers);
    }
    public function renderRGBA(int $z, int $x, int $y, array $layers): string
    {
        return $this->render($z, $x, $y, $layers, 'rgba');
    }
    public function close(): void
    {
        if ($this->id !== 0) {
            $this->check($this->ffi->rustmap_v1_renderer_destroy($this->id));
            $this->id = 0;
        }
    }
    // Resource handles cannot be copied or serialized across requests.
    private function __clone() {}
    public function __serialize(): array { throw new NativeError('Native renderer cannot be serialized'); }
    public function __unserialize(array $data): void { throw new NativeError('Native renderer cannot be unserialized'); }
    public function __destruct()
    {
        if ($this->id !== 0) {
            try { $this->close(); } catch (\Throwable $ignored) {}
        }
    }
}
