//go:build linux

package main

import (
	"bytes"
	"context"
	vt "github.com/go-spatial/geom/encoding/mvt/vector_tile"
	"github.com/go-spatial/tegola/cache"
	filecache "github.com/go-spatial/tegola/cache/file"
	"github.com/golang/protobuf/proto"
	"testing"
)

func TestGoSpatialOwnershipAndGeneratedMVT(t *testing.T) {
	// z1 x0 y0, density split with an original crossing or halo feature.
	a := goSpatialFeature{merc: [4]float64{-19000000, 15000000, -18990000, 15001000}, bounds: [4]float64{-171, 70, -170.9, 70.1}, raw: []byte{1, 2, 3}, vertices: 2, cost: 600000}
	b := a
	b.merc = [4]float64{-1000000, 15000000, -999000, 15001000}
	b.bounds = [4]float64{-9, 70, -8.9, 70.1}
	b.id[0] = 1
	c := a
	c.merc = [4]float64{-15000000, 5000000, -5000000, 15000000}
	c.bounds = [4]float64{-140, 45, -45, 72}
	c.id[0] = 2
	input := []goSpatialFeature{a, b, c}
	pages, depth, err := goSpatialPack(input, 1, 0, 0)
	if err != nil || len(pages) != 3 || depth[0] != 1 || depth[1] != 2 {
		t.Fatalf("ownership pages=%d depth=%v err=%v", len(pages), depth, err)
	}
	seen := map[int]bool{}
	for i, page := range pages {
		for _, j := range page.indices {
			if seen[j] {
				t.Fatal("duplicate ownership")
			}
			seen[j] = true
		}
		row, err := goSpatialMVT(context.Background(), input, page, "l_deadbeef", i)
		if err != nil {
			t.Fatal(err)
		}
		if _, err = pageRecord(row, "l_deadbeef"); err != nil {
			t.Fatal(err)
		}
		tile := new(vt.Tile)
		if err = proto.Unmarshal(row.Raw, tile); err != nil {
			t.Fatal(err)
		}
		if len(tile.Layers) != 1 || len(tile.Layers[0].Features) != 1 || tile.Layers[0].GetName() != "l_deadbeef" {
			t.Fatal("generated MVT contract")
		}
		feature := tile.Layers[0].Features[0]
		if feature.GetType() != vt.Tile_POINT || len(feature.Geometry) != 3 || len(feature.Tags) != 2 {
			t.Fatal("generated point marker")
		}
	}
	if len(seen) != 3 {
		t.Fatal("missing feature")
	}
	sparse, depth, err := goSpatialPack([]goSpatialFeature{a}, 1, 0, 0)
	if err != nil || len(sparse) != 1 || depth[0] != 1 {
		t.Fatal("sparse root ownership")
	}
}

func TestGoSpatialXYZKey(t *testing.T) {
	parent := cache.Key{MapName: "rms_test", Z: 14, X: 10177, Y: 5990}
	id := uint32(0x80000000 | 2<<24 | 3<<20 | 1<<16 | 1)
	got, ok := pageXYZKey(parent, "l_deadbeef", id)
	if !ok || got.Z != 16 || got.X != 40711 || got.Y != 23961 || got.LayerName != "l_deadbeef_xyz_a_14_p_0001" {
		t.Fatalf("invalid key: %+v", got)
	}
	if _, ok = pageXYZKey(parent, "l_deadbeef", 0x80000000|1<<24|2<<20); ok {
		t.Fatal("out-of-node coordinate accepted")
	}
	root, ok := pageXYZKey(parent, "l_deadbeef", 0x80000000)
	if !ok || root.Z != 14 || root.X != parent.X || root.Y != parent.Y || root.LayerName != "l_deadbeef_xyz_a_14" {
		t.Fatal("sparse parent must remain actual root XYZ")
	}
}

func TestGoSpatialXYZPhysicalWrite(t *testing.T) {
	ctx := context.Background()
	root := t.TempDir()
	ordinary := &filecache.Cache{Basepath: root, MaxZoom: 14}
	parent := cache.Key{MapName: "rms_test", Z: 14, X: 10135, Y: 5963}
	id := uint32(0x80000000 | 2<<24 | 3<<20 | 1<<16)
	child, ok := pageXYZKey(parent, "l_deadbeef", id)
	if !ok {
		t.Fatal("child key")
	}
	data := []byte{1, 2, 3}
	if err := ordinary.Set(ctx, &child, data); err != nil {
		t.Fatal(err)
	}
	if _, hit, err := ordinary.Get(ctx, &child); err != nil || hit {
		t.Fatal("ordinary cap should still skip child")
	}
	writer := pageCacheWriter(ordinary, root, id)
	if err := writer.Set(ctx, &child, data); err != nil {
		t.Fatal(err)
	}
	if got, hit, err := writer.Get(ctx, &child); err != nil || !hit || !bytes.Equal(got, data) {
		t.Fatal("authenticated physical child not written")
	}
	if pageCacheWriter(ordinary, root, 0) != ordinary || ordinary.MaxZoom != 14 {
		t.Fatal("ordinary cap was modified")
	}
}

func TestGoSpatialAdmission(t *testing.T) {
	// Crossing-heavy root should never add more child files merely because
	// the parent exceeds a byte threshold. The direct full geometry stays once.
	const world = 20037508.342789244
	var fs []goSpatialFeature
	for i := 0; i < 5; i++ {
		f := goSpatialFeature{merc: [4]float64{-world + 1000, 1000, -1000, world - 1000}, cost: 800000, vertices: 50}
		f.id[0] = byte(i)
		fs = append(fs, f)
	}
	f := goSpatialFeature{merc: [4]float64{-world + 2000, world - 3000, -world + 3000, world - 2000}, cost: 300000, vertices: 20}
	f.id[0] = 9
	fs = append(fs, f)
	tree, _, err := goSpatialPack(fs, 1, 0, 0)
	if err != nil {
		t.Fatal(err)
	}
	weighted, err := goSpatialWeighted(fs)
	if err != nil {
		t.Fatal(err)
	}
	if goSpatialChoose(fs, weighted, tree, 1, 0, 0) {
		t.Fatal("crossing-heavy split admitted")
	}
	seen := map[int]bool{}
	for _, p := range weighted {
		for _, i := range p.indices {
			if seen[i] {
				t.Fatal("duplicated feature")
			}
			seen[i] = true
		}
	}
	if len(seen) != len(fs) {
		t.Fatal("incomplete fallback")
	}
}

func TestGoSpatialReadTypedStream(t *testing.T) {
	vals := []interface{}{"id", float64(1), float64(2), float64(3), float64(4), float64(.1), float64(.2), float64(.3), float64(.4), int64(2), []byte{1, 2, 3}, "l_deadbeef", int64(1024), "name", int64(-7), float64(3.5), true, nil}
	used := false
	next := func() ([]interface{}, bool, error) {
		if used {
			return nil, false, nil
		}
		used = true
		return vals, true, nil
	}
	rows, err := goSpatialRead(next, []string{"name", "negative", "height", "active", "nullable"}, "l_deadbeef")
	if err != nil || len(rows) != 1 || len(rows[0].attrs) != 4 {
		t.Fatal(rows, err)
	}
	if rows[0].attrs[0].value.GetStringValue() != "name" || rows[0].attrs[1].value.GetSintValue() != -7 || rows[0].attrs[2].value.GetDoubleValue() != 3.5 || !rows[0].attrs[3].value.GetBoolValue() {
		t.Fatal("typed scalar projection changed")
	}
}
