// An ordinary Go binary using RustMap's native library through cgo.
package main

import (
    "bytes"
    "encoding/json"
    "fmt"
    "os"
    "path/filepath"
    "strings"
    "sync"
    rustmap "github.com/uia-zyx/rust-map-studio/sdk/go"
)
type Source struct {
    GeoJSON json.RawMessage `json:"geojson"`
    Style map[string]any `json:"style"`
    Opacity *float32 `json:"opacity"`
    BlendMode string `json:"blend_mode"`
}
type Fixture struct { Layers []Source `json:"layers"` }
func must(err error) { if err != nil { panic(err) } }
func bad(err error) { if err == nil || err.Error()=="" {panic("expected native error")} }
func populate(r *rustmap.Renderer,f Fixture) []rustmap.Layer {
    layers:=make([]rustmap.Layer,0,len(f.Layers))
    for _,source:=range f.Layers{
        scene,err:=r.LoadGeoJSON(source.GeoJSON);must(err)
        layers=append(layers,rustmap.Layer{Scene:scene,Style:source.Style,Opacity:source.Opacity,BlendMode:source.BlendMode})
    }
    return layers
}
func main(){
    if len(os.Args)!=3{panic("usage: render <fixture.json> <output-prefix>")}
    data,err:=os.ReadFile(os.Args[1]);must(err)
    var fixture Fixture;must(json.Unmarshal(data,&fixture))
    a,err:=rustmap.New(rustmap.CPU);must(err);defer a.Close()
    b,err:=rustmap.New(rustmap.CPU);must(err);defer b.Close()
    layers:=populate(a,fixture)
    png,err:=a.RenderPNG(0,0,0,layers);must(err)
    rgba,err:=a.RenderRGBA(0,0,0,layers);must(err)
    if len(rgba)!=256*256*4 || !bytes.HasPrefix(png,[]byte{137,80,78,71,13,10,26,10}){panic("bad output")}
    _,err=b.RenderPNG(0,0,0,layers);bad(err)
    _,err=a.LoadGeoJSON([]byte("invalid"));bad(err)
    _,err=a.RenderPNG(23,0,0,layers);bad(err)
    _,err=a.RenderPNG(0,0,0,[]rustmap.Layer{{Scene:layers[0].Scene,Style:map[string]any{"radius":-1}}});bad(err)
    layersB:=populate(b,fixture)
    var wg sync.WaitGroup
    errs:=make(chan error,12)
    for i:=0;i<12;i++{
        wg.Add(1)
        go func(i int){defer wg.Done()
            r,l:=a,layers
            if i%2==1 {r,l=b,layersB}
            got,e:=r.RenderPNG(0,0,0,l)
            if e==nil && !bytes.Equal(got,png) {e=fmt.Errorf("non-deterministic native output")}
            errs<-e
        }(i)
    }
    wg.Wait();close(errs);for e:=range errs{must(e)}
    must(a.Unload(layers[0].Scene))
    _,err=a.RenderPNG(0,0,0,layers);bad(err)
    bad(a.Unload(layers[0].Scene))
    must(a.Close())
    _,err=a.RenderPNG(0,0,0,layers);bad(err)
    must(os.WriteFile(os.Args[2]+".png",png,0644))
    must(os.WriteFile(os.Args[2]+".rgba",rgba,0644))
    fmt.Println("GO_NATIVE_SDK_OK")
    if path:=os.Getenv("RUSTMAP_RASTER_FIXTURE");path!="" { rasterSmoke(path,os.Args[2]) }
    if dsn:=os.Getenv("RUSTMAP_POSTGIS_DSN");dsn!="" { postgisSmoke(dsn,filepath.Dir(os.Args[1]),os.Args[2]) }
}

func rasterSmoke(path,prefix string){
    local,err:=rustmap.New(rustmap.CPU);must(err);defer local.Close()
    raster,err:=local.LoadRasterFile(path);must(err)
    scene,err:=local.LoadGeoJSON([]byte(`{"type":"Point","coordinates":[37.62,54.19]}`));must(err)
    opacity:=float32(0.9)
    layers:=[]rustmap.Layer{{Scene:raster,Opacity:&opacity},{Scene:scene,Style:map[string]any{"point":[]float64{1,0,0,1},"radius":8}}}
    png,err:=local.RenderPNG(12,2476,1311,layers);must(err)
    rgba,err:=local.RenderRGBA(12,2476,1311,layers);must(err)
    _,err=local.RenderPNG(12,2476,1311,[]rustmap.Layer{{Scene:raster,Style:map[string]any{"radius":1}}});bad(err)
    _,err=local.LoadRasterFile(path+".missing");bad(err)
    must(local.Unload(raster))
    _,err=local.RenderPNG(12,2476,1311,layers);bad(err)
    must(os.WriteFile(prefix+".raster.png",png,0644))
    must(os.WriteFile(prefix+".raster.rgba",rgba,0644))
    fmt.Println("GO_NATIVE_GDAL_HYBRID_OK")
}

func postgisSmoke(dsn,dir,prefix string){
    data,err:=os.ReadFile(filepath.Join(dir,"postgis_fixture.json"));must(err)
    var spec rustmap.PostgisSpec;must(json.Unmarshal(data,&spec))
    data,err=os.ReadFile(filepath.Join(dir,"postgis_style.json"));must(err)
    var style map[string]any;must(json.Unmarshal(data,&style))
    local,err:=rustmap.New(rustmap.CPU);must(err);defer local.Close()
    source,err:=local.LoadPostGIS(dsn,spec);must(err)
    layers:=[]rustmap.Layer{{Scene:source,Style:style}}
    png,err:=local.RenderPNG(12,2476,1311,layers);must(err)
    rgba,err:=local.RenderRGBA(12,2476,1311,layers);must(err)
    again,err:=local.RenderPNG(12,2476,1311,layers);must(err);if !bytes.Equal(again,png){panic("snapshot drift")}
    z22,err:=local.RenderPNG(22,2535456,1342939,layers);must(err)
    style["point"]=[]float64{0.1,0.2,0.9,1}
    repaint,err:=local.RenderPNG(12,2476,1311,layers);must(err);if bytes.Equal(repaint,png)||len(rgba)!=256*256*4{panic("snapshot restyle failed")}
    _,err=local.RenderPNG(0,0,0,layers);bad(err)
    invalid:=spec;invalid.Schema="pg_catalog";_,err=local.LoadPostGIS(dsn,invalid);bad(err)
    invalid=spec;invalid.Filter=map[string]any{"op":"eq","column":"doesnotexist","value":"1"};_,err=local.LoadPostGIS(dsn,invalid);bad(err)
    _,err=local.LoadPostGIS("password=SDK_SECRET_MUST_NOT_LEAK bogus_key=1",spec);bad(err)
    if strings.Contains(err.Error(),"SDK_SECRET_MUST_NOT_LEAK"){panic("credential text leaked")}
    must(local.Unload(source));_,err=local.RenderPNG(12,2476,1311,layers);bad(err)
    must(os.WriteFile(prefix+".postgis.png",png,0644))
    must(os.WriteFile(prefix+".postgis.rgba",rgba,0644))
    must(os.WriteFile(prefix+".postgis.z22.png",z22,0644))
    must(os.WriteFile(prefix+".postgis.repaint.png",repaint,0644))
    fmt.Println("GO_NATIVE_POSTGIS_SNAPSHOT_OK")
}
