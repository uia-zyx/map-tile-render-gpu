//go:build linux

package main

import (
	"bytes"
	"compress/gzip"
	"context"
	"crypto/sha256"
	"fmt"
	"github.com/go-spatial/tegola/cache"
	"os"
	"path/filepath"
	"syscall"
	"testing"
)

func compressed(b []byte) []byte {
	var out bytes.Buffer
	g := gzip.NewWriter(&out)
	_, _ = g.Write(b)
	_ = g.Close()
	return out.Bytes()
}
func TestConsumerByteBudgetAndGzip(t *testing.T) {
	if !validGzip(compressed([]byte("small"))) {
		t.Fatal("valid gzip refused")
	}
	if !validGzip(compressed(make([]byte, maxExpanded))) {
		t.Fatal("exact expanded cap refused")
	}
	if validGzip(compressed(make([]byte, maxExpanded+1))) {
		t.Fatal("expanded over-budget accepted")
	}
	if validGzip(make([]byte, maxTile+1)) {
		t.Fatal("compressed over-budget accepted")
	}
	joined := append(compressed([]byte("first")), compressed([]byte("second"))...)
	if validGzip(joined) {
		t.Fatal("trailing gzip stream accepted")
	}
	broken := compressed([]byte("crc"))
	broken[len(broken)-5] ^= 1
	if validGzip(broken) {
		t.Fatal("bad gzip checksum accepted")
	}
}

func TestProofPublicationFence(t *testing.T) {
	root := t.TempDir()
	r := runtime{root: root}
	k := cache.Key{MapName: "rms_0123456789abcdef01234567", Z: 14, X: 5000, Y: 5000}
	file := filepath.Join(root, k.String())
	if err := os.MkdirAll(filepath.Dir(file), 0700); err != nil {
		t.Fatal(err)
	}
	raw := compressed([]byte("exact-byte-witness"))
	if err := os.WriteFile(file, raw, 0600); err != nil {
		t.Fatal(err)
	}
	expected := proofExpected(k, raw)
	if hit, err := r.readProof(file, expected); hit || err != nil {
		t.Fatal("unpublished bytes treated as ready")
	}
	if err := r.writeProof(file, expected); err != nil {
		t.Fatal(err)
	}
	if hit, err := r.readProof(file, expected); !hit || err != nil {
		t.Fatal("valid proof refused", err)
	}
	if hit, err := r.readProof(file, proofExpected(k, compressed([]byte("changed")))); hit || err == nil {
		t.Fatal("changed bytes accepted")
	}
	if err := r.writeProof(file, expected); err == nil {
		t.Fatal("proof overwritten")
	}
}
func TestCrossGenerationStagingQuotaAndRetainsCommittedBytes(t *testing.T) {
	root := t.TempDir()
	a := "rms_0123456789abcdef01234567"
	b := "rms_0123456789abcdef01234568"
	oldPending := filepath.Join(root, ".pending-"+a)
	newPending := filepath.Join(root, ".pending-"+b)
	if err := os.Mkdir(oldPending, 0700); err != nil {
		t.Fatal(err)
	}
	if err := os.Mkdir(newPending, 0700); err != nil {
		t.Fatal(err)
	}
	oldCommitted := filepath.Join(root, a, "14", "5000", "5000")
	if err := os.MkdirAll(filepath.Dir(oldCommitted), 0700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(oldCommitted, []byte("immutable-old"), 0600); err != nil {
		t.Fatal(err)
	}
	lock, err := os.OpenFile(filepath.Join(root, "."+a+".lock"), os.O_CREATE|os.O_RDWR, 0600)
	if err != nil {
		t.Fatal(err)
	}
	defer lock.Close()
	if err = syscall.Flock(int(lock.Fd()), syscall.LOCK_EX|syscall.LOCK_NB); err != nil {
		t.Fatal(err)
	}
	for i := 0; i < maxRootPending; i++ {
		if err = os.WriteFile(filepath.Join(oldPending, fmt.Sprintf("%032x.reserve", i)), nil, 0600); err != nil {
			t.Fatal(err)
		}
	}
	r := runtime{root: root, pendingDir: newPending}
	if _, err = r.reserveRoot(context.Background(), "ffffffffffffffffffffffffffffffff"); err == nil {
		t.Fatal("cross-generation quota bypass")
	}
	if err = syscall.Flock(int(lock.Fd()), syscall.LOCK_UN); err != nil {
		t.Fatal(err)
	}
	p, err := r.reserveRoot(context.Background(), "ffffffffffffffffffffffffffffffff")
	if err != nil {
		t.Fatal(err)
	}
	defer os.Remove(p)
	if _, err = os.Stat(oldPending); !os.IsNotExist(err) {
		t.Fatal("inactive staging not reclaimed")
	}
	raw, err := os.ReadFile(oldCommitted)
	if err != nil || string(raw) != "immutable-old" {
		t.Fatal("old published generation was changed")
	}
}

func TestCanonicalManifestKeepsExactTypedFilterNumbers(t *testing.T) {
	source := `{"cap":14,"consumer_limits":{"command_varints":750000,"compressed_bytes":2097152,"decoded_layer_bytes":8388608,"decoded_project_bytes":33554432,"expanded_bytes":8388608,"features":20000,"tags":500000,"vertices_per_layer":250000},"layers":[{"filter_expr":{"children":[{"value":9007199254740993},{"value":1e-6},{"value":1.0},{"value":"line\u2028separator"}],"op":"and"}}],"validation_profile":"rust-native-mvt-v1"}`
	digest := sha256.Sum256([]byte(source))
	raw := fmt.Sprintf(`{"format":"rms-tegola-cache-v2","map":"rms_%x","cache_maxzoom":14,"source_manifest":%s,"native_lossless":false}`, digest[:12], source)
	path := filepath.Join(t.TempDir(), "export.json")
	if err := os.WriteFile(path, []byte(raw), 0600); err != nil {
		t.Fatal(err)
	}
	if _, err := readManifest(path); err != nil {
		t.Fatal(err)
	}
	broken := bytes.Replace([]byte(raw), []byte("9007199254740993"), []byte("9007199254740992"), 1)
	if err := os.WriteFile(path, broken, 0600); err != nil {
		t.Fatal(err)
	}
	if _, err := readManifest(path); err == nil {
		t.Fatal("altered exact integer source identity accepted")
	}
}

func TestSparsePolicyBindsPhysicalCap(t *testing.T) {
	for _, physical := range []int{20, 18} {
		source := fmt.Sprintf(`{"anchor_policy":{"addressing":"sparse_actual_xyz","logical_region_zoom":14,"physical_maxzoom":%d},"cap":20,"consumer_limits":{"command_varints":750000,"compressed_bytes":2097152,"decoded_layer_bytes":8388608,"decoded_project_bytes":33554432,"expanded_bytes":8388608,"features":20000,"tags":500000,"vertices_per_layer":250000},"layers":[],"validation_profile":"rust-native-mvt-v1"}`, physical)
		digest := sha256.Sum256([]byte(source))
		raw := fmt.Sprintf(`{"format":"rms-tegola-cache-v2","map":"rms_%x","cache_maxzoom":20,"source_manifest":%s,"native_lossless":false}`, digest[:12], source)
		path := filepath.Join(t.TempDir(), "export.json")
		if err := os.WriteFile(path, []byte(raw), 0600); err != nil {
			t.Fatal(err)
		}
		_, err := readManifest(path)
		if (physical == 20) != (err == nil) {
			t.Fatalf("physical cap %d: unexpected result %v", physical, err)
		}
	}
}

func TestWorkerStatusHandshake(t *testing.T) {
	r := runtime{cap: 20}
	r.m.Name = "rms_123456789012345678901234"
	got := r.process(context.Background(), request{Op: "status"})
	if !got.OK || got.Map != r.m.Name || got.CacheMaxzoom != 20 || got.ValidationProfile != "rust-native-mvt-v1" {
		t.Fatalf("wrong status: %+v", got)
	}
	if r.process(context.Background(), request{Op: "status", Token: "unexpected"}).Error != "invalid_request" {
		t.Fatal("status accepted tile mutation fields")
	}
}

type fakeSQLState struct{ state string }

func (e fakeSQLState) Error() string    { return "private connection and query must never be reported" }
func (e fakeSQLState) SQLState() string { return e.state }
func TestSafeFailureReceipts(t *testing.T) {
	if code, n := gzipFailure(compressed(make([]byte, maxExpanded+1))); code != "expanded_budget" || n != maxExpanded+1 {
		t.Fatal("wrong expanded receipt", code, n)
	}
	if code, _ := gzipFailure(make([]byte, maxTile+1)); code != "compressed_budget" {
		t.Fatal("wrong compressed receipt", code)
	}
	if code, _ := gzipFailure([]byte("not-gzip")); code != "invalid_gzip" {
		t.Fatal("wrong malformed receipt", code)
	}
	f := encodeFailure(context.Background(), fmt.Errorf("private wrapped error: %w", fakeSQLState{"57014"}))
	if f.Error != "query_failed" || f.SQLState != "57014" {
		t.Fatal("wrong SQL receipt", f)
	}
	f = encodeFailure(context.Background(), fakeSQLState{"secret"})
	if f.Error != "query_failed" || f.SQLState != "" {
		t.Fatal("unsafe SQL state receipt", f)
	}
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	if f = encodeFailure(ctx, fmt.Errorf("private")); f.Error != "encode_timeout" {
		t.Fatal("missing deadline receipt", f)
	}
}

func TestDecodedLayerAllowanceIsGenerationBound(t *testing.T) {
  for _, layerBytes := range []int{8<<20,32<<20,16<<20,64<<20} {
    source := fmt.Sprintf(`{"cap":14,"consumer_limits":{"command_varints":750000,"compressed_bytes":2097152,"decoded_layer_bytes":%d,"decoded_project_bytes":33554432,"expanded_bytes":8388608,"features":20000,"tags":500000,"vertices_per_layer":250000},"layers":[],"validation_profile":"rust-native-mvt-v1"}`, layerBytes)
    digest := sha256.Sum256([]byte(source))
    raw := fmt.Sprintf(`{"format":"rms-tegola-cache-v2","map":"rms_%x","cache_maxzoom":14,"source_manifest":%s,"native_lossless":false}`, digest[:12],source)
    path := filepath.Join(t.TempDir(),"export.json")
    if err:=os.WriteFile(path,[]byte(raw),0600);err!=nil {t.Fatal(err)}
    _,err:=readManifest(path)
    if (layerBytes==8<<20||layerBytes==32<<20)!=(err==nil) {t.Fatalf("layer allowance %d: unexpected result %v",layerBytes,err)}
    if layerBytes==8<<20 {
      broken:=bytes.Replace([]byte(raw),[]byte("8388608"),[]byte("33554432"),1)
      if err:=os.WriteFile(path,broken,0600);err!=nil {t.Fatal(err)}
      if _,err:=readManifest(path);err==nil {t.Fatal("old immutable generation accepted mutated allowance")}
    }
  }
}

func TestExpandedWireBudgetAcceptsObservedHeavyGroup(t *testing.T) {
    // Deterministic incompressible bytes and repeated tail approximate the
    // reported 7.65 MiB compressed / 14.6 MiB expanded source.
    raw:=make([]byte,14632888)
    var state uint64=0x9e3779b97f4a7c15
    for i:=0;i<7652380;i++ {state^=state<<13;state^=state>>7;state^=state<<17;raw[i]=byte(state)}
    body:=compressed(raw)
    if len(body)<=2<<20||len(body)>maxTile {t.Fatal("fixture compressed size",len(body))}
    if code,n:=gzipFailure(body);code!=""||n!=len(raw){t.Fatal(code,n)}
}
