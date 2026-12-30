//go:build linux

package main

// Validation-only alternative to SQL page packing. Full original WKB and
// conservative pre-simplification bounds arrive from one authorized SQL
// stream. Generated MVT protobuf types produce the same rmsw1 wire profile.
import (
	"context"
	"crypto/md5"
	"crypto/sha256"
	"encoding/base64"
	"encoding/binary"
	"errors"
	"fmt"
	"io"
	"math"
	"os"
	"sort"
	"strings"

	vt "github.com/go-spatial/geom/encoding/mvt/vector_tile"
	"github.com/golang/protobuf/proto"
	"github.com/jackc/pgx/v4"
)

const goSpatialMarker = "/*rms_go_spatial_v1*/"
const goSpatialXYZMarker = "/*rms_go_spatial_xyz_v1*/"
const goSpatialAutoMarker = "/*rms_go_spatial_xyz_auto_v1*/"

func goSpatialXYZProfile(sql string) bool {
	return strings.HasPrefix(sql, goSpatialXYZMarker) || strings.HasPrefix(sql, goSpatialAutoMarker)
}

const goSpatialWorkLimit = 32 << 20
const goSpatialRowLimit = 100000

type goSpatialFeature struct {
	id             [16]byte
	bounds         [4]float64
	merc           [4]float64
	vertices, cost int64
	raw            []byte
	attrs          []goSpatialProp
	path           [4]int
}
type goSpatialProp struct {
	key     string
	value   *vt.Tile_Value
	encoded string
}
type goSpatialStats struct{ cost, vertices, features int64 }

func (s *goSpatialStats) add(f *goSpatialFeature) {
	s.cost += f.cost
	s.vertices += f.vertices
	s.features++
}
func (s goSpatialStats) fits() bool {
	return s.cost <= 1048576 && s.vertices <= 65536 && s.features <= 2048
}
func (s goSpatialStats) bucket() int64 {
	a, b, c := s.cost/1048576, s.vertices/65536, s.features/2048
	if a < b {
		a = b
	}
	if a < c {
		a = c
	}
	return a
}
func goSpatialScalar(v interface{}) (*vt.Tile_Value, error) {
	t := new(vt.Tile_Value)
	switch x := v.(type) {
	case string:
		t.StringValue = &x
	case bool:
		t.BoolValue = &x
	case int16:
		y := int64(x)
		if y < 0 {
			t.SintValue = &y
		} else {
			u := uint64(y)
			t.UintValue = &u
		}
	case int32:
		y := int64(x)
		if y < 0 {
			t.SintValue = &y
		} else {
			u := uint64(y)
			t.UintValue = &u
		}
	case int64:
		if x < 0 {
			t.SintValue = &x
		} else {
			u := uint64(x)
			t.UintValue = &u
		}
	case float32:
		if math.IsNaN(float64(x)) || math.IsInf(float64(x), 0) {
			return nil, errors.New("nonfinite scalar")
		}
		t.FloatValue = &x
	case float64:
		if math.IsNaN(x) || math.IsInf(x, 0) {
			return nil, errors.New("nonfinite scalar")
		}
		t.DoubleValue = &x
	default:
		return nil, errors.New("unsupported scalar SQL type")
	}
	return t, nil
}
func goSpatialRead(rows pgx.Rows, group string) ([]goSpatialFeature, error) {
	fields := rows.FieldDescriptions()
	if len(fields) < 13 || len(fields) > 256 {
		return nil, errors.New("invalid feature schema")
	}
	keys := map[string]bool{}
	for _, d := range fields[13:] {
		key := string(d.Name)
		if key == "" || len(key) > 128 || key == "__rms_full_geometry" || keys[key] {
			return nil, errors.New("invalid projected scalar key")
		}
		keys[key] = true
	}
	total := int64(0)
	out := make([]goSpatialFeature, 0, 1024)
	seen := map[[16]byte]bool{}
	for rows.Next() {
		if len(out) >= goSpatialRowLimit {
			return nil, errors.New("complete feature row budget")
		}
		vals, err := rows.Values()
		if err != nil || len(vals) != len(fields) {
			return nil, errors.New("invalid complete feature row")
		}
		id, ok := vals[0].(string)
		if !ok || len(id) == 0 || len(id) > 4096 {
			return nil, errors.New("invalid complete feature ID")
		}
		f := goSpatialFeature{id: md5.Sum([]byte(id))}
		if seen[f.id] {
			return nil, errors.New("duplicate complete feature ID")
		}
		seen[f.id] = true
		for i := 0; i < 8; i++ {
			v, ok := vals[i+1].(float64)
			if !ok || math.IsNaN(v) || math.IsInf(v, 0) {
				return nil, errors.New("invalid complete feature bounds")
			}
			if i < 4 {
				f.merc[i] = v
			} else {
				f.bounds[i-4] = v
			}
		}
		if !validPageBounds(f.bounds) || f.merc[0] > f.merc[2] || f.merc[1] > f.merc[3] {
			return nil, errors.New("invalid complete feature bbox")
		}
		f.vertices, ok = vals[9].(int64)
		if !ok || f.vertices <= 0 || f.vertices > 1<<24 {
			return nil, errors.New("invalid vertex count")
		}
		raw, ok := vals[10].([]byte)
		if !ok || len(raw) == 0 || len(raw) > 1<<20 {
			return nil, errors.New("complete feature WKB budget")
		}
		g, ok := vals[11].(string)
		if !ok || g != group {
			return nil, errors.New("invalid complete feature group")
		}
		f.cost, ok = vals[12].(int64)
		if !ok || f.cost < int64(2*len(raw)) || f.cost > goSpatialWorkLimit-total {
			return nil, errors.New("complete feature producer work budget")
		}
		total += f.cost
		f.raw = append([]byte(nil), raw...)
		for i, v := range vals[13:] {
			if v == nil {
				continue
			}
			t, err := goSpatialScalar(v)
			if err != nil {
				return nil, err
			}
			b, err := proto.Marshal(t)
			if err != nil || len(b) > 1<<20 {
				return nil, errors.New("scalar payload budget")
			}
			f.attrs = append(f.attrs, goSpatialProp{string(fields[i+13].Name), t, string(b)})
		}
		out = append(out, f)
	}
	if err := rows.Err(); err != nil {
		return nil, err
	}
	return out, nil
}
func goSpatialPath(f *goSpatialFeature, z, x, y uint) {
	const world = 20037508.342789244
	width := 2 * world / float64(uint64(1)<<z)
	left, top := -world+float64(x)*width, world-float64(y)*width
	f.path = [4]int{0, -1, -1, -1}
	// Conservative screen-coordinate node ownership; exact boundaries stay
	// at the nearest common ancestor. Outside-halo features never descend.
	for d := 1; d <= 3 && z+uint(d) <= 22; d++ {
		n := 1 << d
		scale := float64(n) / width
		cx := int(math.Floor((f.merc[0] - left) * scale))
		cy := int(math.Floor((top - f.merc[3]) * scale))
		mx := int(math.Floor((f.merc[2] - left) * scale))
		my := int(math.Floor((top - f.merc[1]) * scale))
		if cx != mx || cy != my || cx < 0 || cy < 0 || cx >= n || cy >= n {
			break
		}
		offset := (n*n - 1) / 3
		f.path[d] = offset + cx*n + cy
	}
}

type goSpatialPageKey struct {
	node   int
	bucket int64
}
type goSpatialPage struct {
	key     goSpatialPageKey
	indices []int
}

func goSpatialPack(features []goSpatialFeature, z, x, y uint) ([]goSpatialPage, [4]uint32, error) {
	var depthCounts [4]uint32
	var density, used [85]goSpatialStats
	for i := range features {
		f := &features[i]
		goSpatialPath(f, z, x, y)
		for _, n := range f.path {
			if n >= 0 {
				density[n].add(f)
			}
		}
	}
	groups := map[goSpatialPageKey][]int{}
	for i := range features {
		f := &features[i]
		owner, depth := 0, 0
		for d, n := range f.path {
			if n < 0 {
				break
			}
			owner, depth = n, d
			if density[n].fits() {
				break
			}
		}
		depthCounts[depth]++
		key := goSpatialPageKey{owner, used[owner].bucket()}
		used[owner].add(f)
		groups[key] = append(groups[key], i)
	}
	if len(groups) > maxParentPages {
		// Exactly one physical representation: discard the assignment before
		// any PBF is encoded and use the established weighted fallback.
		groups = map[goSpatialPageKey][]int{}
		depthCounts = [4]uint32{uint32(len(features)), 0, 0, 0}
		var cost int64
		for i, f := range features {
			key := goSpatialPageKey{0, cost / 1048576}
			cost += f.cost
			groups[key] = append(groups[key], i)
		}
	}
	if len(groups) > maxParentPages {
		return nil, depthCounts, errors.New("complete feature page count")
	}
	pages := make([]goSpatialPage, 0, len(groups))
	for k, v := range groups {
		pages = append(pages, goSpatialPage{k, v})
	}
	sort.Slice(pages, func(i, j int) bool {
		a, b := pages[i].key, pages[j].key
		if a.node != b.node {
			return a.node < b.node
		}
		return a.bucket < b.bucket
	})
	return pages, depthCounts, nil
}
func goSpatialMVT(ctx context.Context, features []goSpatialFeature, page goSpatialPage, group string, id int) (completePageRow, error) {
	row := completePageRow{ID: int64(id), Features: int64(len(page.indices))}
	if len(page.indices) == 0 {
		return row, errors.New("empty page")
	}
	version, extent := uint32(2), uint32(4096)
	kind := vt.Tile_POINT
	layer := &vt.Tile_Layer{Name: &group, Version: &version, Extent: &extent}
	keys, values := map[string]uint32{}, map[string]uint32{}
	tag := func(key string, value *vt.Tile_Value, encoded string) []uint32 {
		k, ok := keys[key]
		if !ok {
			k = uint32(len(layer.Keys))
			keys[key] = k
			layer.Keys = append(layer.Keys, key)
		}
		v, ok := values[encoded]
		if !ok {
			v = uint32(len(layer.Values))
			values[encoded] = v
			layer.Values = append(layer.Values, value)
		}
		return []uint32{k, v}
	}
	for index, i := range page.indices {
		if err := ctx.Err(); err != nil {
			return row, err
		}
		f := features[i]
		row.WKBBytes += int64(len(f.raw))
		if row.WKBBytes > 4<<20 {
			return row, errors.New("page WKB budget")
		}
		if index == 0 {
			row.Bounds = f.bounds
		} else {
			row.Bounds = [4]float64{math.Min(row.Bounds[0], f.bounds[0]), math.Min(row.Bounds[1], f.bounds[1]), math.Max(row.Bounds[2], f.bounds[2]), math.Max(row.Bounds[3], f.bounds[3])}
		}
		chunks := (len(f.raw) + 1399) / 1400
		sha := sha256.Sum256(f.raw)
		for seq := 0; seq < chunks; seq++ {
			end := (seq + 1) * 1400
			if end > len(f.raw) {
				end = len(f.raw)
			}
			packet := make([]byte, 60+end-seq*1400)
			copy(packet[:16], f.id[:])
			binary.BigEndian.PutUint32(packet[16:20], uint32(seq))
			binary.BigEndian.PutUint32(packet[20:24], uint32(chunks))
			binary.BigEndian.PutUint32(packet[24:28], uint32(len(f.raw)))
			copy(packet[28:60], sha[:])
			copy(packet[60:], f.raw[seq*1400:end])
			text := "rmsw1:" + base64.StdEncoding.EncodeToString(packet)
			value := &vt.Tile_Value{StringValue: &text}
			encoded, err := proto.Marshal(value)
			if err != nil {
				return row, err
			}
			feature := &vt.Tile_Feature{Type: &kind, Geometry: []uint32{9, 4096, 4096}, Tags: tag("__rms_full_geometry", value, string(encoded))}
			if seq == 0 {
				for _, p := range f.attrs {
					feature.Tags = append(feature.Tags, tag(p.key, p.value, p.encoded)...)
				}
			}
			layer.Features = append(layer.Features, feature)
		}
	}
	raw, err := proto.Marshal(&vt.Tile{Layers: []*vt.Tile_Layer{layer}})
	if err != nil || len(raw) > maxExpanded {
		return row, errors.New("page expanded payload budget")
	}
	row.Raw = raw
	return row, nil
}
func goSpatialCompletePages(ctx context.Context, features []goSpatialFeature, w io.WriteSeeker, group string, z, x, y uint, xyz, auto bool) ([]completePageDescriptor, error) {
	pages, depth, err := goSpatialPack(features, z, x, y)
	if err != nil {
		return nil, err
	}
	if auto {
		weighted, err := goSpatialWeighted(features)
		if err == nil && !goSpatialChoose(features, weighted, pages, z, x, y) {
			pages = weighted
			depth = [4]uint32{uint32(len(features)), 0, 0, 0}
		}
	}
	// Numeric-only fixture diagnostics; no source rows, properties or SQL.
	fmt.Fprintf(os.Stderr, "RMS_GO_SPATIAL_PAGES z=%d x=%d y=%d rows=%d pages=%d depth=%d,%d,%d,%d\n", z, x, y, len(features), len(pages), depth[0], depth[1], depth[2], depth[3])
	at := 0
	partByNode := map[int]uint32{}
	return writeCompletePageBundle(w, group, func() (completePageRow, bool, error) {
		if at >= len(pages) {
			return completePageRow{}, false, nil
		}
		id := at
		if xyz {
			node := pages[at].key.node
			part := partByNode[node]
			partByNode[node] = part + 1
			d, cx, cy, ok := goSpatialNodeXYZ(node)
			if !ok || part >= maxParentPages {
				return completePageRow{}, false, errors.New("invalid spatial XYZ page identity")
			}
			id = int(uint32(0x80000000) | uint32(d)<<24 | uint32(cx)<<20 | uint32(cy)<<16 | part)
		}
		row, err := goSpatialMVT(ctx, features, pages[at], group, id)
		at++
		return row, true, err
	})
}

func goSpatialNodeXYZ(node int) (int, int, int, bool) {
	for d := 0; d <= 3; d++ {
		n := 1 << d
		offset := (n*n - 1) / 3
		if node >= offset && node < offset+n*n {
			v := node - offset
			return d, v / n, v % n, true
		}
	}
	return 0, 0, 0, false
}

func goSpatialWeighted(fs []goSpatialFeature) ([]goSpatialPage, error) {
	var pages []goSpatialPage
	var cost int64
	for i, f := range fs {
		k := goSpatialPageKey{0, cost / 1048576}
		cost += f.cost
		if len(pages) == 0 || pages[len(pages)-1].key != k {
			if len(pages) >= maxParentPages {
				return nil, errors.New("complete feature page count")
			}
			pages = append(pages, goSpatialPage{key: k})
		}
		pages[len(pages)-1].indices = append(pages[len(pages)-1].indices, i)
	}
	return pages, nil
}

type spatialEstimatePage struct {
	bbox [4]float64
	work int64
}
type spatialEstimate struct{ fineMean, coarseMean, fineP95, coarseP95 float64 }

func spatialEstimatePages(fs []goSpatialFeature, pages []goSpatialPage) []spatialEstimatePage {
	result := make([]spatialEstimatePage, 0, len(pages))
	for _, p := range pages {
		if len(p.indices) == 0 {
			continue
		}
		e := spatialEstimatePage{bbox: fs[p.indices[0]].merc, work: 32 * 1024} // per-file open/decode overhead proxy, not measured bytes
		for _, i := range p.indices {
			f := fs[i]
			e.work += f.cost
			e.bbox = [4]float64{math.Min(e.bbox[0], f.merc[0]), math.Min(e.bbox[1], f.merc[1]), math.Max(e.bbox[2], f.merc[2]), math.Max(e.bbox[3], f.merc[3])}
		}
		result = append(result, e)
	}
	return result
}
func spatialEstimateDistribution(pages []spatialEstimatePage, z, x, y uint, delta uint) (float64, float64) {
	const world = 20037508.342789244
	width := 2 * world / float64(uint64(1)<<z)
	left, top := -world+float64(x)*width, world-float64(y)*width
	if delta > 22-z {
		delta = 22 - z
	}
	// Same documented worst-case rich overlay halo (1200 px) plus viewport
	// half-width. Uniform samples and denser center samples guard hotspot tails.
	radius := width / float64(uint64(1)<<delta) * (1200.0/256.0 + 0.5)
	vals := make([]float64, 0, 16*16+8*8)
	sum := 0.0
	sample := func(fx, fy float64) {
		cx, cy := left+width*fx, top-width*fy
		var n int64
		for _, p := range pages {
			if p.bbox[0] <= cx+radius && p.bbox[2] >= cx-radius && p.bbox[1] <= cy+radius && p.bbox[3] >= cy-radius {
				n += p.work
			}
		}
		vals = append(vals, float64(n))
		sum += float64(n)
	}
	for i := 0; i < 16; i++ {
		for j := 0; j < 16; j++ {
			sample((float64(i)+0.5)/16, (float64(j)+0.5)/16)
		}
	}
	for i := 0; i < 8; i++ {
		for j := 0; j < 8; j++ {
			sample(0.375+(float64(i)+0.5)/32, 0.375+(float64(j)+0.5)/32)
		}
	}
	sort.Float64s(vals)
	return sum / float64(len(vals)), vals[(95*len(vals)+99)/100-1]
}
func goSpatialEstimate(fs []goSpatialFeature, pages []goSpatialPage, z, x, y uint) spatialEstimate {
	p := spatialEstimatePages(fs, pages)
	fine, fp := spatialEstimateDistribution(p, z, x, y, 8)
	coarse, cp := spatialEstimateDistribution(p, z, x, y, 4)
	return spatialEstimate{fine, coarse, fp, cp}
}
func goSpatialChoose(fs []goSpatialFeature, weighted, tree []goSpatialPage, z, x, y uint) bool {
	if len(weighted) <= 1 || len(tree) <= 1 {
		return false
	}
	// Compare only two bounded in-memory assignments. No PBF encoding or
	// publication occurs before the decision. A conservative gain margin and
	// small bounded predicted tail tolerance are required before extra spatial files are justified.
	var root, total int64
	for _, p := range tree {
		for _, i := range p.indices {
			total += fs[i].cost
			if p.key.node == 0 {
				root += fs[i].cost
			}
		}
	}
	if total <= 0 || root*4 >= total*3 {
		return false
	} // crossing-heavy root cannot amortize extra child files
	a, b := goSpatialEstimate(fs, weighted, z, x, y), goSpatialEstimate(fs, tree, z, x, y)
	if a.fineMean <= 0 || a.coarseMean <= 0 {
		return false
	}
	return b.fineMean <= 0.85*a.fineMean && b.coarseMean <= 1.02*a.coarseMean && b.fineP95 <= 1.02*a.fineP95 && b.coarseP95 <= 1.05*a.coarseP95
}
