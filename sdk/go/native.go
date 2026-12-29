// Package rustmap provides direct, in-process access to the RustMap Studio
// native vector rendering library. It does not create an HTTP client/server.
package rustmap

/*
#cgo CFLAGS: -I${SRCDIR}/../native
#cgo LDFLAGS: -lmap_tile_render_gpu
#include "rustmap_sdk.h"
*/
import "C"

import (
    "encoding/json"
    "fmt"
    "io"
    "os"
    "runtime"
    "sync"
    "unsafe"
)

type Backend uint32
const (
    CPU Backend = iota
    WGPU
    CUDA
)
type Format uint32
const (
    PNG Format = iota
    RGBA8
)
type Layer struct {
    Scene uint64         `json:"scene"`
    Style map[string]any `json:"style,omitempty"`
    Opacity *float32     `json:"opacity,omitempty"`
    BlendMode string    `json:"blend_mode,omitempty"`
}
// Renderer owns native resources; use a pointer and do not copy it. Close
// releases all scenes and pending output handles. Multiple independent
// renderers may run in parallel; calls on one renderer are serialized.
type Renderer struct {
    mu sync.Mutex
    id C.uint64_t
}

func status(call func() C.int32_t) error {
    // Native errors are thread-local. Preserve the OS thread between
    // status and diagnostic text, even when Go moves goroutines.
    runtime.LockOSThread()
    defer runtime.UnlockOSThread()
    if code := call(); code != 0 {
        n := C.rustmap_v1_last_error(nil,0)
        buf := make([]byte, int(n))
        C.rustmap_v1_last_error((*C.uint8_t)(unsafe.Pointer(&buf[0])),n)
        return fmt.Errorf("rustmap (%d): %s", code, string(buf[:len(buf)-1]))
    }
    return nil
}
func New(backend Backend) (*Renderer,error) {
    if C.rustmap_v1_abi_version() != 1 { return nil, fmt.Errorf("unsupported RustMap ABI") }
    r := &Renderer{}
    err := status(func() C.int32_t { return C.rustmap_v1_renderer_create(C.uint32_t(backend),&r.id) })
    if err != nil { return nil,err }
    return r,nil
}
func (r *Renderer) check() error {
    if r.id == 0 { return fmt.Errorf("renderer is closed") }; return nil
}
func (r *Renderer) Close() error {
    r.mu.Lock(); defer r.mu.Unlock()
    if r.id == 0 { return nil }
    err := status(func() C.int32_t { return C.rustmap_v1_renderer_destroy(r.id) })
    if err == nil { r.id = 0 }; return err
}
func bytesPtr(data []byte) *C.uint8_t {
    if len(data)==0 { return nil }
    return (*C.uint8_t)(unsafe.Pointer(&data[0]))
}
func (r *Renderer) LoadGeoJSON(data []byte) (uint64,error) {
    r.mu.Lock(); defer r.mu.Unlock()
    if err:=r.check(); err!=nil { return 0,err }
    var out C.uint64_t
    err:=status(func() C.int32_t {
        return C.rustmap_v1_scene_load(r.id,bytesPtr(data),C.size_t(len(data)),&out)
    })
    if err!=nil { return 0,err }; return uint64(out),nil
}
func (r *Renderer) LoadFile(path string) (uint64,error) {
    f,err:=os.Open(path); if err!=nil{return 0,err}; defer f.Close()
    data,err:=io.ReadAll(io.LimitReader(f,32*1024*1024+1)); if err!=nil{return 0,err}
    if len(data)>32*1024*1024 {return 0,fmt.Errorf("SDK GeoJSON exceeds 32 MiB")}
    return r.LoadGeoJSON(data)
}
// LoadRasterFile loads a physical RGB(A) raster through the optional native GDAL bridge.
func (r *Renderer) LoadRasterFile(path string) (uint64,error) {
    r.mu.Lock(); defer r.mu.Unlock()
    if err:=r.check();err!=nil{return 0,err}
    data:=[]byte(path)
    var out C.uint64_t
    err:=status(func() C.int32_t{
        return C.rustmap_v1_raster_load(r.id,bytesPtr(data),C.size_t(len(data)),&out)
    })
    if err!=nil{return 0,err};return uint64(out),nil
}
// PostgisSpec chooses an explicit WGS84 AOI and optional validated catalog
// filter. No arbitrary SQL is accepted. Filter remains frozen per snapshot.
type PostgisSpec struct {
    Schema string `json:"schema"`
    Table string `json:"table"`
    GeometryColumn string `json:"geometry_column"`
    BBox [4]float64 `json:"bbox"`
    Filter map[string]any `json:"filter,omitempty"`
}
func (r *Renderer) LoadPostGIS(dsn string,spec PostgisSpec)(uint64,error){
    payload,err:=json.Marshal(spec);if err!=nil{return 0,err}
    credentials:=[]byte(dsn)
    r.mu.Lock();defer r.mu.Unlock()
    if err:=r.check();err!=nil{return 0,err}
    var out C.uint64_t
    err=status(func() C.int32_t{
        return C.rustmap_v1_postgis_load(r.id,bytesPtr(credentials),C.size_t(len(credentials)),bytesPtr(payload),C.size_t(len(payload)),&out)
    })
    if err!=nil{return 0,err};return uint64(out),nil
}
func (r *Renderer) Unload(scene uint64) error {
    r.mu.Lock(); defer r.mu.Unlock()
    if err:=r.check();err!=nil {return err}
    return status(func() C.int32_t { return C.rustmap_v1_scene_destroy(r.id,C.uint64_t(scene)) })
}
func (r *Renderer) Render(z,x,y uint32,layers []Layer,format Format) (data []byte, err error) {
    payload,err:=json.Marshal(layers); if err!=nil{return nil,err}
    r.mu.Lock(); defer r.mu.Unlock()
    if err=r.check();err!=nil{return nil,err}
    var out C.RustMapBuffer
    err=status(func() C.int32_t {
        return C.rustmap_v1_render(r.id,C.uint32_t(z),C.uint32_t(x),C.uint32_t(y),C.uint32_t(format),bytesPtr(payload),C.size_t(len(payload)),&out)
    })
    if err!=nil{return nil,err}
    defer func(){
        if release:=status(func() C.int32_t {return C.rustmap_v1_buffer_destroy(r.id,out.id)});err==nil&&release!=nil{data=nil;err=release}
    }()
    // Native v1 returns one 256x256 PNG or 262144-byte RGBA image.
    if out.len==0 || uint64(out.len)>2*1024*1024 {return nil,fmt.Errorf("unexpected native result size")}
    data=make([]byte,int(out.len))
    err=status(func() C.int32_t {return C.rustmap_v1_buffer_copy(r.id,out.id,bytesPtr(data),out.len)})
    if err!=nil{return nil,err};return data,nil
}
func (r *Renderer) RenderPNG(z,x,y uint32,layers []Layer)([]byte,error) {return r.Render(z,x,y,layers,PNG)}
func (r *Renderer) RenderRGBA(z,x,y uint32,layers []Layer)([]byte,error) {return r.Render(z,x,y,layers,RGBA8)}
