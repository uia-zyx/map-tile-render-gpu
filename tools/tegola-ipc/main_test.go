//go:build linux

package main

import (
	"bytes"
	"compress/gzip"
	"context"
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
