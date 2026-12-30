//go:build linux

package main

import (
	"context"
	vt "github.com/go-spatial/geom/encoding/mvt/vector_tile"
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
