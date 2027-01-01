//go:build linux

// Persistent local JSON IPC adapter for the pinned Tegola public Go API.
// One process per immutable export generation. No HTTP, no tile subprocess.
package main

import (
	"bufio"
	"bytes"
	"compress/gzip"
	"context"
	"crypto/rand"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"hash/fnv"
	"io"
	"net"
	"os"
	"os/signal"
	"path/filepath"
	"regexp"
	"strings"
	"sync"
	"syscall"
	"time"

	"github.com/go-spatial/geom/slippy"
	"github.com/go-spatial/tegola/atlas"
	"github.com/go-spatial/tegola/cache"
	_ "github.com/go-spatial/tegola/cache/file"
	"github.com/go-spatial/tegola/config"
	"github.com/go-spatial/tegola/provider"
	_ "github.com/go-spatial/tegola/provider/postgis"
)

const maxTile = 16 << 20
const maxPageTile = 2 << 20
const maxExpanded = 32 << 20
const maxPageExpanded = 8 << 20
const maxProjectLayers = 24
const maxPending = 16
const maxRootPending = 32
const pendingTTL = 120 * time.Second
const maxRequest = 16 * 1024 // bounded group receipts (at most 24)

var mapPattern = regexp.MustCompile("^rms_[a-f0-9]{24}$")
var layerPattern = regexp.MustCompile("^l_[a-f0-9]+$")
var pendingNamePattern = regexp.MustCompile("^[a-f0-9]{32}(\\.reserve|\\.pbf\\.gz|\\.groups|\\.pages|\\.pagesreserve)$")

type manifest struct {
	Format         string         `json:"format"`
	Map            string         `json:"map"`
	CacheMaxzoom   uint           `json:"cache_maxzoom"`
	SourceManifest map[string]any `json:"source_manifest"`
	NativeLossless bool           `json:"native_lossless"`
}
type request struct {
	Op    string `json:"op"`
	Token string `json:"token,omitempty"`
	SHA   string `json:"sha256,omitempty"`
	Z     *uint  `json:"z"`
	X     *uint  `json:"x"`
	Y     *uint  `json:"y"`
	Groups []string `json:"groups,omitempty"`
 PageBudgets []pageAdmission `json:"page_budgets,omitempty"`
}
type response struct {
	OK                bool   `json:"ok"`
	Error             string `json:"error,omitempty"`
	SQLState          string `json:"sqlstate,omitempty"`
    PagePhase string `json:"page_phase,omitempty"`
    PageRows uint32 `json:"page_rows,omitempty"`
    PageStage *pageStageReceipt `json:"page_stage,omitempty"`
	ExpandedBytes     int    `json:"expanded_bytes,omitempty"`
	Z                 uint   `json:"z"`
	X                 uint   `json:"x"`
	Y                 uint   `json:"y"`
	Key               string `json:"key,omitempty"`
	Hit               bool   `json:"hit"`
	Bytes             int    `json:"bytes,omitempty"`
	SHA256            string `json:"sha256,omitempty"`
	Prepared          bool   `json:"prepared"`
	Token             string `json:"token,omitempty"`
	StagingKey        string `json:"staging_key,omitempty"`
	Map               string `json:"map,omitempty"`
	CacheMaxzoom      uint   `json:"cache_maxzoom,omitempty"`
	ValidationProfile string `json:"validation_profile,omitempty"`
	AggregateSHA string `json:"aggregate_sha256,omitempty"`
	Groups []groupReceipt `json:"groups,omitempty"`
    GroupSizes []groupSizeDiagnostic `json:"group_sizes,omitempty"`
}
type runtime struct {
	m              atlas.Map
	c              cache.Interface
	root           string
	cap            uint
	locks          [64]sync.Mutex
	pendingDir     string
	pendingMu      sync.Mutex
	pendingByKey   map[string]*pendingEntry
	pendingByToken map[string]*pendingEntry
	finished       map[string]finishedEntry
	reserved       int
	groupLayout bool
	groupMu sync.Mutex
	groupPending map[string]*pendingGroupBatch
	groupTokens map[string]*pendingGroupBatch
	groupFinished map[string]finishedEntry
	groupReserved int
 pageURI string
 pageSQL map[string]string
 pageMu sync.Mutex
 pagePending map[string]*pendingPages
 pageTokens map[string]*pendingPages
 pageFinished map[string]finishedEntry
 pageReserved int
}
type finishedEntry struct {
	sha     string
	abort   bool
	expires time.Time
	result  response
}
type pendingEntry struct {
	key              cache.Key
	path, token, sha string
	size             int
	expires          time.Time
	publishing       bool
}
type proof struct {
	Format            string `json:"format"`
	Map               string `json:"map"`
	Key               string `json:"key"`
	Z                 uint   `json:"z"`
	X                 uint   `json:"x"`
	Y                 uint   `json:"y"`
	Bytes             int    `json:"bytes"`
	SHA               string `json:"sha256"`
	ValidationProfile string `json:"validation_profile"`
}

func readManifest(path string) (manifest, error) {
	var m manifest
	f, err := os.Open(path)
	if err != nil {
		return m, err
	}
	defer f.Close()
	raw, err := io.ReadAll(io.LimitReader(f, 256*1024+1))
	if err != nil || len(raw) > 256*1024 {
		return m, errors.New("manifest exceeds limit")
	}
	d := json.NewDecoder(bytes.NewReader(raw))
	d.DisallowUnknownFields()
	d.UseNumber()
	if err = d.Decode(&m); err != nil {
		return m, err
	}
	if d.Decode(new(any)) != io.EOF {
		return m, errors.New("trailing manifest data")
	}
	if m.Format != "rms-tegola-cache-v2" || !mapPattern.MatchString(m.Map) || m.CacheMaxzoom > 22 || m.NativeLossless {
		return m, errors.New("invalid manifest contract")
	}
	var canonical bytes.Buffer
	enc := json.NewEncoder(&canonical)
	enc.SetEscapeHTML(false)
	if err = enc.Encode(m.SourceManifest); err != nil {
		return m, err
	}
	digest := sha256.Sum256(bytes.TrimSuffix(canonical.Bytes(), []byte("\n")))
	if "rms_"+hex.EncodeToString(digest[:])[:24] != m.Map {
		return m, errors.New("manifest identity mismatch")
	}
	cap, ok := m.SourceManifest["cap"].(json.Number)
	if !ok || cap.String() != fmt.Sprint(m.CacheMaxzoom) {
		return m, errors.New("manifest cache cap mismatch")
	}
	if raw, exists := m.SourceManifest["anchor_policy"]; exists {
		p, ok := raw.(map[string]any)
		if !ok || len(p) != 3 || p["addressing"] != "sparse_actual_xyz" {
			return m, errors.New("invalid sparse anchor policy")
		}
		region, ok1 := p["logical_region_zoom"].(json.Number)
		physical, ok2 := p["physical_maxzoom"].(json.Number)
		if !ok1 || !ok2 || m.CacheMaxzoom < 14 || region.String() != "14" || physical.String() != fmt.Sprint(m.CacheMaxzoom) {
			return m, errors.New("sparse anchor policy differs from cache cap")
		}
	}
	if m.SourceManifest["validation_profile"] != "rust-native-mvt-v1" {
		return m, errors.New("missing Rust validation profile")
	}
	limits, ok := m.SourceManifest["consumer_limits"].(map[string]any)
	if !ok {
		return m, errors.New("missing consumer limits")
	}
	expected := map[string]int{"compressed_bytes": maxTile, "expanded_bytes": maxExpanded, "features": 100000, "vertices_per_layer": 250000, "command_varints": 3000000, "tags": 2000000, "decoded_layer_bytes": 8<<20, "decoded_project_bytes": 32 << 20}
    // Preserve old immutable generation descriptors; reject mixed tuples.
    if n,ok:=limits["compressed_bytes"].(json.Number);ok&&n.String()==fmt.Sprint(2<<20){
        expected["compressed_bytes"]=2<<20; expected["expanded_bytes"]=8<<20;expected["features"]=20000;expected["command_varints"]=750000;expected["tags"]=500000
    }
	if len(limits) != len(expected) {
		return m, errors.New("consumer limit mismatch")
	}
	for k, v := range expected {
		if k == "decoded_layer_bytes" {
			if n, ok := limits[k].(json.Number); ok && n.String() == fmt.Sprint(32<<20) { continue }
		}
		if n, ok := limits[k].(json.Number); !ok || n.String() != fmt.Sprint(v) {
			return m, errors.New("consumer limit mismatch")
		}
	}
	return m, nil
}
func setup(dir string, meta manifest) (*runtime, error) {
	cfgPath := filepath.Join(dir, "tegola.toml")
	// The configured local file is generated by the explicit operator exporter.
	conf, err := config.LoadAndValidate(cfgPath)
	if err != nil {
		return nil, errors.New("Tegola configuration failed validation")
	}
	if len(conf.Providers) != 1 || len(conf.Maps) != 1 || len(conf.Maps[0].Parameters) != 0 || string(conf.Maps[0].Name) != meta.Map {
		return nil, errors.New("expected exactly one immutable map and provider")
	}
	typ, err := conf.Providers[0].String("type", nil)
	if err != nil || typ != "mvt_postgis" {
		return nil, errors.New("expected mvt_postgis provider")
	}
	name, err := conf.Providers[0].String("name", nil)
	if err != nil || name != "rms" {
		return nil, errors.New("unexpected provider")
	}
	cacheType, err := conf.Cache.String("type", nil)
	if err != nil || cacheType != "file" {
		return nil, errors.New("expected Tegola file cache")
	}
	cap, err := conf.Cache.Uint("max_zoom", nil)
	if err != nil || cap != meta.CacheMaxzoom {
		return nil, errors.New("cache cap differs from manifest")
	}
	root, err := conf.Cache.String("basepath", nil)
	if err != nil || root == "" {
		return nil, errors.New("missing private cache path")
	}
	root, err = filepath.Abs(root)
	if err != nil {
		return nil, err
	}
	if err = os.MkdirAll(root, 0700); err != nil {
		return nil, errors.New("private cache path unavailable")
	}
	resolved, err := filepath.EvalSymlinks(root)
	if err != nil || resolved != root {
		return nil, errors.New("cache root must not traverse symlinks")
	}
	rootInfo, err := os.Lstat(root)
	if err != nil || !rootInfo.IsDir() || rootInfo.Mode().Perm()&0077 != 0 {
		return nil, errors.New("cache root must be private directory")
	}
	layers, ok := meta.SourceManifest["layers"].([]any)
	if !ok || len(layers) < 1 || len(layers) > maxProjectLayers || len(layers) != len(conf.Maps[0].Layers) {
		return nil, errors.New("manifest layer count mismatch")
	}
	// Compare the frozen exact SQL/geometry contract with the generated config.
	pl, err := conf.Providers[0].MapSlice("layers")
	if err != nil || len(pl) != len(layers) {
		return nil, errors.New("provider layer contract mismatch")
	}
	for i, row := range layers {
		l, ok := row.(map[string]any)
		if !ok {
			return nil, errors.New("invalid layer")
		}
		ln, ok := l["name"].(string)
		if !ok || !layerPattern.MatchString(ln) {
			return nil, errors.New("invalid source layer name")
		}
		sql, err := pl[i].String("sql", nil)
		if err != nil || sql != l["sql"] {
			return nil, errors.New("frozen layer SQL mismatch")
		}
		gn, err := pl[i].String("geometry_type", nil)
		if err != nil || gn != l["geometry_type"] {
			return nil, errors.New("frozen geometry type mismatch")
		}
		pn, err := pl[i].String("name", nil)
		if err != nil || pn != ln {
			return nil, errors.New("frozen source name mismatch")
		}
		idField, err := pl[i].String("id_fieldname", nil)
		if err != nil || idField != "" {
			return nil, errors.New("feature ID not permitted")
		}
	}
	// No internal cmd/register package: use the public provider/atlas/cache APIs.
	union, err := provider.For(typ, conf.Providers[0], conf.Maps)
	if err != nil || union.Mvt == nil {
		return nil, errors.New("MVT provider initialization failed")
	}
	infos, err := union.Mvt.Layers()
	if err != nil {
		return nil, errors.New("MVT layer metadata unavailable")
	}
	m := atlas.NewWebMercatorMap(meta.Map)
	m.SetMVTProvider(name, union.Mvt)
	if conf.Maps[0].TileBuffer != nil {
		m.TileBuffer = uint64(*conf.Maps[0].TileBuffer)
	}
	if m.TileBuffer != 64 {
		return nil, errors.New("unexpected fixed cache tile buffer")
	}
	for i, l := range conf.Maps[0].Layers {
		providerName, layerName, err := l.ProviderLayerName()
		if err != nil || providerName != name || l.MinZoom == nil || l.MaxZoom == nil || uint(*l.MinZoom) != 0 || uint(*l.MaxZoom) != cap {
			return nil, errors.New("invalid map layer range")
		}
		actual, err := l.GetName()
		if err != nil || actual != layerName || actual != layers[i].(map[string]any)["name"] {
			return nil, errors.New("map layer mismatch")
		}
		found := false
		for _, info := range infos {
			if info.Name() == layerName {
				m.Layers = append(m.Layers, atlas.Layer{Name: actual, ProviderLayerName: layerName, MinZoom: 0, MaxZoom: cap, GeomType: info.GeomType()})
				found = true
				break
			}
		}
		if !found {
			return nil, errors.New("provider layer unavailable")
		}
	}
	c, err := cache.For("file", conf.Cache)
	if err != nil {
		return nil, errors.New("file cache initialization failed")
	}
	layout, present := meta.SourceManifest["cache_layout"]
    if present && layout!="group_shards_v1"{return nil,errors.New("unsupported group cache layout")}
    groupLayout := present
    pageSQL:=map[string]string{}
    for _,row:=range layers{l:=row.(map[string]any);v,has:=l["native_original_page_sql"];profile,profileHas:=l["native_original_page_profile"];if !has&&!profileHas{continue};sql,ok:=v.(string);if !groupLayout||!ok||sql==""||len(sql)>256*1024||profile!="rms-pages-v1"||l["native_original_wkb_encoding"]!="rmsw1"{return nil,errors.New("invalid frozen original page contract")};pageSQL[l["name"].(string)]=sql}
    pageURI:="";if len(pageSQL)>0{pageURI,err=conf.Providers[0].String("uri",nil);if err!=nil||pageURI==""{return nil,errors.New("page source URI unavailable")}}
    return &runtime{m: m, c: c, root: root, cap: cap, pendingDir: filepath.Join(root, ".pending-"+meta.Map), pendingByKey: make(map[string]*pendingEntry), pendingByToken: make(map[string]*pendingEntry), finished: make(map[string]finishedEntry), groupLayout:groupLayout, groupPending:make(map[string]*pendingGroupBatch),groupTokens:make(map[string]*pendingGroupBatch),groupFinished:make(map[string]finishedEntry),pageURI:pageURI,pageSQL:pageSQL}, nil
}

// Return only stable bounded classifications; never expose raw PostgreSQL
// or filesystem messages in a producer receipt.
func gzipFailure(raw []byte) (string, int) {
	if len(raw) > maxTile {
		return "compressed_budget", 0
	}
	if len(raw) < 2 || raw[0] != 0x1f || raw[1] != 0x8b {
		return "invalid_gzip", 0
	}
	input := bytes.NewReader(raw)
	reader, err := gzip.NewReader(input)
	if err != nil {
		return "invalid_gzip", 0
	}
	defer reader.Close()
	reader.Multistream(false)
	n, err := io.Copy(io.Discard, io.LimitReader(reader, maxExpanded+1))
	if n > maxExpanded {
		return "expanded_budget", int(n)
	}
	if err != nil || input.Len() != 0 {
		return "invalid_gzip", int(n)
	}
	return "", int(n)
}
func validGzip(raw []byte) bool { code, _ := gzipFailure(raw); return code == "" }
func encodeFailure(ctx context.Context, err error) response {
	if ctx.Err() != nil || errors.Is(err, context.DeadlineExceeded) || errors.Is(err, context.Canceled) {
		return response{Error: "encode_timeout"}
	}
	var pg interface{ SQLState() string }
	if errors.As(err, &pg) {
		state := pg.SQLState()
		valid := len(state) == 5
		for _, c := range state {
			valid = valid && ((c >= '0' && c <= '9') || (c >= 'A' && c <= 'Z'))
		}
		if valid {
			return response{Error: "query_failed", SQLState: state}
		}
		return response{Error: "query_failed"}
	}
	return response{Error: "tegola_encode_failed"}
}
func safeParents(root, key string) bool {
	rel := filepath.Dir(key)
	for rel != "." {
		// Resolve the generated chain before accessing the cache file.
		p := filepath.Join(root, rel)
		info, err := os.Lstat(p)
		if err != nil && !os.IsNotExist(err) {
			return false
		}
		if err == nil && (!info.IsDir() || info.Mode()&os.ModeSymlink != 0) {
			return false
		}
		rel = filepath.Dir(rel)
	}
	return true
}
func (r *runtime) shard(k string) *sync.Mutex {
	h := fnv.New32a()
	_, _ = h.Write([]byte(k))
	return &r.locks[h.Sum32()%64]
}
func (r *runtime) dropLocked(e *pendingEntry) {
	delete(r.pendingByKey, e.key.String())
	delete(r.pendingByToken, e.token)
	_ = os.Remove(e.path)
}
func (r *runtime) expireLocked() {
	now := time.Now()
	for _, e := range r.pendingByToken {
		if !e.publishing && !now.Before(e.expires) {
			r.dropLocked(e)
		}
	}
	for token, e := range r.finished {
		if !now.Before(e.expires) {
			delete(r.finished, token)
		}
	}
}
func (r *runtime) finishLocked(e *pendingEntry, abort bool, out response) {
	if len(r.finished) >= 64 {
		var oldest string
		var when time.Time
		for t, f := range r.finished {
			if oldest == "" || f.expires.Before(when) {
				oldest = t
				when = f.expires
			}
		}
		delete(r.finished, oldest)
	}
	r.finished[e.token] = finishedEntry{sha: e.sha, abort: abort, expires: time.Now().Add(pendingTTL), result: out}
	r.dropLocked(e)
}
func (r *runtime) pendingResponse(e *pendingEntry) response {
	k := e.key
	return response{OK: true, Z: k.Z, X: k.X, Y: k.Y, Key: k.String(), Prepared: true, Token: e.token, StagingKey: filepath.Join(filepath.Base(r.pendingDir), filepath.Base(e.path)), Bytes: e.size, SHA256: e.sha}
}
func proofExpected(k cache.Key, raw []byte) proof {
	digest := sha256.Sum256(raw)
	return proof{Format: "rms-tegola-proof-v1", Map: k.MapName, Key: k.String(), Z: k.Z, X: k.X, Y: k.Y, Bytes: len(raw), SHA: hex.EncodeToString(digest[:]), ValidationProfile: "rust-native-mvt-v1"}
}
func (r *runtime) readProof(path string, expected proof) (bool, error) {
	p := path + ".rms-proof.json"
	info, err := os.Lstat(p)
	if os.IsNotExist(err) {
		return false, nil
	}
	if err != nil || !info.Mode().IsRegular() || info.Size() < 2 || info.Size() > 4096 {
		return false, errors.New("invalid proof")
	}
	f, err := os.OpenFile(p, os.O_RDONLY|syscall.O_NOFOLLOW, 0)
	if err != nil {
		return false, err
	}
	defer f.Close()
	raw, err := io.ReadAll(io.LimitReader(f, 4097))
	if err != nil || len(raw) > 4096 {
		return false, errors.New("invalid proof")
	}
	var got proof
	dec := json.NewDecoder(bytes.NewReader(raw))
	dec.DisallowUnknownFields()
	if dec.Decode(&got) != nil || dec.Decode(new(any)) != io.EOF || got != expected {
		return false, errors.New("proof mismatch")
	}
	return true, nil
}
func (r *runtime) writeProof(path string, expected proof) error {
	dest := path + ".rms-proof.json"
	if _, err := os.Lstat(dest); err == nil || !os.IsNotExist(err) {
		return errors.New("proof already exists")
	}
	f, err := os.CreateTemp(filepath.Dir(dest), ".rms-proof-*")
	if err != nil {
		return err
	}
	tmp := f.Name()
	defer os.Remove(tmp)
	if err = json.NewEncoder(f).Encode(expected); err == nil {
		err = f.Sync()
	}
	closeErr := f.Close()
	if err != nil {
		return err
	}
	if closeErr != nil {
		return closeErr
	}
	if err = os.Rename(tmp, dest); err != nil {
		return err
	}
	parent, err := os.Open(filepath.Dir(dest))
	if err != nil {
		return err
	}
	defer parent.Close()
	return parent.Sync()
}

// Cross-generation staging quota counts each reservation/staged-token once
// under one private cache-root flock. Published immutable tiles are not evicted.
func (r *runtime) reserveRoot(ctx context.Context, token string) (string, error) {return r.reserveRootSized(ctx,token,false)}
func (r *runtime) reserveRootSized(ctx context.Context, token string,pages bool) (string, error) {
	file, err := os.OpenFile(filepath.Join(r.root, ".rms-pending-quota.lock"), os.O_CREATE|os.O_RDWR|syscall.O_NOFOLLOW, 0600)
	if err != nil {
		return "", err
	}
	defer file.Close()
	for {
		err = syscall.Flock(int(file.Fd()), syscall.LOCK_EX|syscall.LOCK_NB)
		if err == nil {
			break
		}
		if err != syscall.EWOULDBLOCK {
			return "", err
		}
		select {
		case <-ctx.Done():
			return "", ctx.Err()
		case <-time.After(10 * time.Millisecond):
		}
	}
	defer syscall.Flock(int(file.Fd()), syscall.LOCK_UN)
	entries, err := os.ReadDir(r.root)
	if err != nil {
		return "", err
	}
	occupied := map[string]int{}
	for _, dir := range entries {
		dn := dir.Name()
		if !strings.HasPrefix(dn, ".pending-") {
			continue
		}
		name := strings.TrimPrefix(dn, ".pending-")
		if !mapPattern.MatchString(name) {
			continue
		}
		if !dir.IsDir() || dir.Type()&os.ModeSymlink != 0 {
			return "", errors.New("invalid staging namespace")
		}
		// Recover only inactive staging namespaces, never any published cache file.
		if dn != filepath.Base(r.pendingDir) {
			other, err := os.OpenFile(filepath.Join(r.root, "."+name+".lock"), os.O_CREATE|os.O_RDWR|syscall.O_NOFOLLOW, 0600)
			if err != nil {
				return "", err
			}
			err = syscall.Flock(int(other.Fd()), syscall.LOCK_EX|syscall.LOCK_NB)
			if err == nil {
				err = os.RemoveAll(filepath.Join(r.root, dn))
				syscall.Flock(int(other.Fd()), syscall.LOCK_UN)
				other.Close()
				if err != nil {
					return "", err
				}
				continue
			}
			other.Close()
			if err != syscall.EWOULDBLOCK {
				return "", err
			}
		}
		files, err := os.ReadDir(filepath.Join(r.root, dn))
		if os.IsNotExist(err) {
			continue
		}
		if err != nil {
			return "", err
		}
		for _, e := range files {
			n := e.Name()
			if !pendingNamePattern.MatchString(n) || !e.Type().IsRegular() {
				return "", errors.New("invalid staging file")
			}
			weight:=1;if strings.HasSuffix(n,".pages")||strings.HasSuffix(n,".pagesreserve"){weight=maxPageBundleBytes/maxTile}
            id:=dn+"/"+n[:32];if occupied[id]<weight{occupied[id]=weight}
		}
	}
	used:=0;for _,weight:=range occupied{used+=weight};weight:=1;suffix:=".reserve";if pages{weight=maxPageBundleBytes/maxTile;suffix=".pagesreserve"}
 if used+weight>maxRootPending {
		return "", errors.New("root staging budget")
	}
	reserve := filepath.Join(r.pendingDir, token+suffix)
	f, err := os.OpenFile(reserve, os.O_CREATE|os.O_EXCL|os.O_WRONLY|syscall.O_NOFOLLOW, 0600)
	if err != nil {
		return "", err
	}
	if err = f.Close(); err != nil {
		os.Remove(reserve)
		return "", err
	}
	return reserve, nil
}
func (r *runtime) prepare(ctx context.Context, req request) response {
	if req.Z == nil || req.X == nil || req.Y == nil || req.Token != "" || req.SHA != "" {
		return response{Error: "xyz_required"}
	}
	z, x, y := *req.Z, *req.X, *req.Y
	if z > 22 || x >= 1<<z || y >= 1<<z {
		return response{Error: "xyz_out_of_range"}
	}
	if z > r.cap {
		shift := z - r.cap
		x >>= shift
		y >>= shift
		z = r.cap
	}
	key := cache.Key{MapName: r.m.Name, Z: z, X: x, Y: y}
	k := key.String()
	lock := r.shard(k)
	lock.Lock()
	defer lock.Unlock()
	if ctx.Err() != nil {
		return response{Error: "deadline"}
	}
	if !safeParents(r.root, k) {
		return response{Error: "cache_path_invalid"}
	}
	p := filepath.Join(r.root, k)
	info, err := os.Lstat(p)
	if err == nil && (!info.Mode().IsRegular() || info.Size() < 0 || info.Size() > maxTile) {
		return response{Error: "cache_file_invalid"}
	}
	if err != nil && !os.IsNotExist(err) {
		return response{Error: "cache_read_failed"}
	}
	raw, hit, err := r.c.Get(ctx, &key)
	if err != nil {
		return response{Error: "cache_read_failed"}
	}
	if hit {
		if !validGzip(raw) {
			return response{Error: "cache_format_invalid"}
		}
		expected := proofExpected(key, raw)
		valid, proofErr := r.readProof(p, expected)
		if proofErr != nil {
			return response{Error: "cache_proof_mismatch"}
		}
		if valid {
			return response{OK: true, Z: z, X: x, Y: y, Key: k, Hit: true, Bytes: len(raw), SHA256: expected.SHA}
		}
		// No proof means the file was never published for this validation profile.
		// Re-create from the authorized source; never trust external cache bytes.
	} else if _, proofErr := os.Lstat(p + ".rms-proof.json"); proofErr == nil || !os.IsNotExist(proofErr) {
		return response{Error: "cache_proof_without_file"}
	}
	r.pendingMu.Lock()
	r.expireLocked()
	if e := r.pendingByKey[k]; e != nil {
		out := r.pendingResponse(e)
		r.pendingMu.Unlock()
		return out
	}
	if len(r.pendingByKey)+r.reserved >= maxPending {
		r.pendingMu.Unlock()
		return response{Error: "pending_budget"}
	}
	r.reserved++
	r.pendingMu.Unlock()
	defer func() { r.pendingMu.Lock(); r.reserved--; r.pendingMu.Unlock() }()
	random := make([]byte, 16)
	if _, err = rand.Read(random); err != nil {
		return response{Error: "token_failed"}
	}
	token := hex.EncodeToString(random)
	reservation, err := r.reserveRoot(ctx, token)
	if err != nil {
		return response{Error: "root_pending_budget"}
	}
	defer os.Remove(reservation)
	raw, err = r.m.Encode(ctx, slippy.Tile{Z: slippy.Zoom(z), X: x, Y: y}, nil)
	if err != nil {
		return encodeFailure(ctx, err)
	}
	if code, expanded := gzipFailure(raw); code != "" {
		return response{Error: code, Bytes: len(raw), ExpandedBytes: expanded}
	}
	if ctx.Err() != nil {
		return response{Error: "deadline"}
	}
	stage := filepath.Join(r.pendingDir, token+".pbf.gz")
	f, err := os.OpenFile(stage, os.O_WRONLY|os.O_CREATE|os.O_EXCL|syscall.O_NOFOLLOW, 0600)
	if err != nil {
		return response{Error: "stage_write_failed"}
	}
	if _, err = f.Write(raw); err == nil {
		err = f.Sync()
	}
	closeErr := f.Close()
	if err != nil || closeErr != nil {
		os.Remove(stage)
		return response{Error: "stage_write_failed"}
	}
	digest := sha256.Sum256(raw)
	e := &pendingEntry{key: key, path: stage, token: token, sha: hex.EncodeToString(digest[:]), size: len(raw), expires: time.Now().Add(pendingTTL)}
	r.pendingMu.Lock()
	r.pendingByKey[k] = e
	r.pendingByToken[token] = e
	r.pendingMu.Unlock()
	return r.pendingResponse(e)
}
func (r *runtime) publish(ctx context.Context, req request, abort bool) response {
	if req.Z != nil || req.X != nil || req.Y != nil || len(req.Token) != 32 || len(req.SHA) != 64 {
		return response{Error: "invalid_token"}
	}
	r.pendingMu.Lock()
	r.expireLocked()
	e := r.pendingByToken[req.Token]
	finished, done := r.finished[req.Token]
	r.pendingMu.Unlock()
	if done && finished.sha == req.SHA && finished.abort == abort {
		return finished.result
	}
	if e == nil || req.SHA != e.sha {
		return response{Error: "stale_token"}
	}
	k := e.key.String()
	lock := r.shard(k)
	lock.Lock()
	defer lock.Unlock()
	r.pendingMu.Lock()
	if r.pendingByToken[req.Token] != e || !time.Now().Before(e.expires) {
		finished, done := r.finished[req.Token]
		r.pendingMu.Unlock()
		if done && finished.sha == req.SHA && finished.abort == abort {
			return finished.result
		}
		return response{Error: "stale_token"}
	}
	if abort {
		out := response{OK: true}
		r.finishLocked(e, true, out)
		r.pendingMu.Unlock()
		return out
	}
	// Protect the staged file against expiry during an accepted commit.
	e.publishing = true
	r.pendingMu.Unlock()
	defer func() {
		r.pendingMu.Lock()
		if r.pendingByToken[e.token] == e {
			e.publishing = false
		}
		r.pendingMu.Unlock()
	}()
	if ctx.Err() != nil {
		return response{Error: "deadline"}
	}
	info, err := os.Lstat(e.path)
	if err != nil || !info.Mode().IsRegular() || info.Size() != int64(e.size) {
		return response{Error: "stage_file_invalid"}
	}
	f, err := os.OpenFile(e.path, os.O_RDONLY|syscall.O_NOFOLLOW, 0)
	if err != nil {
		return response{Error: "stage_read_failed"}
	}
	raw, err := io.ReadAll(io.LimitReader(f, maxTile+1))
	f.Close()
	if err != nil || len(raw) != e.size || !validGzip(raw) {
		return response{Error: "stage_read_failed"}
	}
	digest := sha256.Sum256(raw)
	if hex.EncodeToString(digest[:]) != e.sha {
		return response{Error: "stage_hash_mismatch"}
	}
	if !safeParents(r.root, k) {
		return response{Error: "cache_path_invalid"}
	}
	p := filepath.Join(r.root, k)
	if _, tmpErr := os.Lstat(p + "-tmp"); tmpErr == nil || !os.IsNotExist(tmpErr) {
		return response{Error: "cache_temp_collision"}
	}
	// The authorized Rust consumer commits only after its complete native MVT
	// decode/typed geometry validation succeeded. The token binds these exact bytes.
	if _, proofErr := os.Lstat(p + ".rms-proof.json"); proofErr == nil || !os.IsNotExist(proofErr) {
		return response{Error: "cache_proof_collision"}
	}
	if err = r.c.Set(ctx, &e.key, raw); err != nil {
		return response{Error: "cache_write_failed"}
	}
	published, err := os.OpenFile(p, os.O_RDONLY|syscall.O_NOFOLLOW, 0)
	if err != nil {
		return response{Error: "cache_sync_failed"}
	}
	err = published.Sync()
	published.Close()
	if err != nil {
		return response{Error: "cache_sync_failed"}
	}
	parent, err := os.Open(filepath.Dir(p))
	if err != nil {
		return response{Error: "cache_sync_failed"}
	}
	err = parent.Sync()
	parent.Close()
	if err != nil {
		return response{Error: "cache_sync_failed"}
	}
	// The proof is the publication fence: native and MapLibre readers refuse any
	// tile whose proof is missing or whose exact bytes do not match its digest.
	if err = r.writeProof(p, proofExpected(e.key, raw)); err != nil {
		return response{Error: "cache_proof_publish_failed"}
	}
	out := response{OK: true, Z: e.key.Z, X: e.key.X, Y: e.key.Y, Key: k, Bytes: e.size, SHA256: e.sha}
	r.pendingMu.Lock()
	if r.pendingByToken[e.token] == e {
		r.finishLocked(e, false, out)
	}
	r.pendingMu.Unlock()
	return out
}
func (r *runtime) process(ctx context.Context, req request) response {
	if req.Op!="commit_pages"&&len(req.PageBudgets)!=0{return response{Error:"invalid_request"}}
 switch req.Op {
	case "status":
		if req.Token != "" || req.SHA != "" || req.Z != nil || req.X != nil || req.Y != nil || len(req.Groups)!=0 {
			return response{Error: "invalid_request"}
		}
		return response{OK: true, Map: r.m.Name, CacheMaxzoom: r.cap, ValidationProfile: "rust-native-mvt-v1"}
	case "prepare_pages":
        return r.preparePages(ctx,req)
    case "commit_pages":
        return r.publishPages(ctx,req,false)
    case "abort_pages":
        return r.publishPages(ctx,req,true)
    case "prepare_groups":
		return r.prepareGroups(ctx,req)
	case "commit_groups":
		return r.publishGroups(ctx,req,false)
	case "abort_groups":
		return r.publishGroups(ctx,req,true)
	case "prepare":
        if r.groupLayout||len(req.Groups)!=0{return response{Error:"invalid_operation"}}
		return r.prepare(ctx, req)
	case "commit":
        if r.groupLayout||len(req.Groups)!=0{return response{Error:"invalid_operation"}}
		return r.publish(ctx, req, false)
	case "abort":
        if r.groupLayout||len(req.Groups)!=0{return response{Error:"invalid_operation"}}
		return r.publish(ctx, req, true)
	default:
		return response{Error: "invalid_operation"}
	}
}
func (r *runtime) serveConn(conn net.Conn) {
	defer conn.Close()
	_ = conn.SetDeadline(time.Now().Add(20 * time.Second))
	scanner := bufio.NewScanner(conn)
	scanner.Buffer(make([]byte, 1024), maxRequest)
	if !scanner.Scan() {
		return
	}
	var req request
	d := json.NewDecoder(bytes.NewReader(scanner.Bytes()))
	d.DisallowUnknownFields()
	if d.Decode(&req) != nil || d.Decode(new(any)) != io.EOF {
		_ = json.NewEncoder(conn).Encode(response{Error: "invalid_request"})
		return
	}
	ctx, cancel := context.WithTimeout(context.Background(), 12*time.Second)
	defer cancel()
	_ = json.NewEncoder(conn).Encode(r.process(ctx, req))
}
func run() error {
	dir := flag.String("export", "", "local immutable export directory")
	sock := flag.String("socket", "", "Unix socket path in a private directory")
	workers := flag.Uint("workers", 4, "bounded concurrent fills (1–8)")
	flag.Parse()
	if *dir == "" || *sock == "" || *workers < 1 || *workers > 8 {
		return errors.New("export directory, socket and 1–8 workers required")
	}
	abs, err := filepath.Abs(*dir)
	if err != nil {
		return err
	}
	meta, err := readManifest(filepath.Join(abs, "export.json"))
	if err != nil {
		return err
	}
	r, err := setup(abs, meta)
	if err != nil {
		return err
	}
	defer provider.Cleanup()
	// One generator writer for this cache map. Lock automatically releases on exit.
	lockFile, err := os.OpenFile(filepath.Join(r.root, "."+meta.Map+".lock"), os.O_CREATE|os.O_RDWR|syscall.O_NOFOLLOW, 0600)
	if err != nil {
		return errors.New("cache lock unavailable")
	}
	defer lockFile.Close()
	if err = syscall.Flock(int(lockFile.Fd()), syscall.LOCK_EX|syscall.LOCK_NB); err != nil {
		return errors.New("cache map already has a writer")
	}
	// Under the exclusive writer lock, discard only stale staging from a crashed previous instance.
	if info, err := os.Lstat(r.pendingDir); err == nil {
		if !info.IsDir() || info.Mode()&os.ModeSymlink != 0 {
			return errors.New("invalid pending directory")
		}
		if err = os.RemoveAll(r.pendingDir); err != nil {
			return errors.New("stale staging cleanup failed")
		}
	} else if !os.IsNotExist(err) {
		return errors.New("staging directory unavailable")
	}
	if err = os.Mkdir(r.pendingDir, 0700); err != nil {
		return errors.New("staging directory unavailable")
	}
	socketPath, err := filepath.Abs(*sock)
	if err != nil {
		return err
	}
	parent, err := os.Stat(filepath.Dir(socketPath))
	if err != nil || !parent.IsDir() || parent.Mode().Perm()&0077 != 0 {
		return errors.New("socket directory must be private")
	}
	if info, statErr := os.Lstat(socketPath); statErr == nil {
		// Exclusive cache map writer flock is held. Remove only a stale
		// real Unix socket after connection refusal, never arbitrary files.
		if info.Mode()&os.ModeSocket == 0 {
			return errors.New("socket path occupied by non-socket")
		}
		conn, dialErr := net.DialTimeout("unix", socketPath, 250*time.Millisecond)
		if dialErr == nil {
			conn.Close()
			return errors.New("socket already has a live listener")
		}
		if !errors.Is(dialErr, syscall.ECONNREFUSED) && !os.IsNotExist(dialErr) {
			return errors.New("socket ownership uncertain")
		}
		if err = os.Remove(socketPath); err != nil && !os.IsNotExist(err) {
			return errors.New("stale socket cleanup unavailable")
		}
	} else if !os.IsNotExist(statErr) {
		return errors.New("socket path unavailable")
	}
	listener, err := net.Listen("unix", socketPath)
	if err != nil {
		return errors.New("local IPC listen failed")
	}
	defer listener.Close()
	defer os.Remove(socketPath)
	if err = os.Chmod(socketPath, 0600); err != nil {
		return errors.New("socket permission failed")
	}
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()
	go func() { <-ctx.Done(); listener.Close() }()
	queue := make(chan net.Conn, 16)
	var wg sync.WaitGroup
	for i := uint(0); i < *workers; i++ {
		wg.Add(1)
		go func() {
			defer wg.Done()
			for c := range queue {
				r.serveConn(c)
			}
		}()
	}
	fmt.Fprintln(os.Stderr, "rms-tegola-ipc ready", meta.Map)
	for {
		c, err := listener.Accept()
		if err != nil {
			break
		}
		select {
		case queue <- c:
		default:
			_ = c.SetWriteDeadline(time.Now().Add(time.Second))
			_ = json.NewEncoder(c).Encode(response{Error: "busy"})
			c.Close()
		}
	}
	close(queue)
	wg.Wait()
	_ = os.RemoveAll(r.pendingDir)
	return nil
}
func main() {
	if err := run(); err != nil {
		fmt.Fprintln(os.Stderr, "rms-tegola-ipc:", err)
		os.Exit(1)
	}
}
