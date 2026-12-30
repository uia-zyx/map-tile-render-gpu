//go:build linux

package main

import (
	"context"
	"crypto/rand"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strings"
	"syscall"
	"time"

	"github.com/go-spatial/tegola/cache"
	filecache "github.com/go-spatial/tegola/cache/file"
)

type pendingPages struct {
	key                     cache.Key
	group, token, sha, path string
	size                    int
	expires                 time.Time
	publishing              bool
}
type pageAdmission struct {
	ID           uint32 `json:"id"`
	DecodedBytes uint32 `json:"decoded_bytes"`
}
type completeParentReceipt struct {
	Format    string                   `json:"format"`
	Map       string                   `json:"map"`
	Group     string                   `json:"group"`
	Z         uint                     `json:"z"`
	X         uint                     `json:"x"`
	Y         uint                     `json:"y"`
	BundleSHA string                   `json:"bundle_sha256"`
	Pages     []completePageDescriptor `json:"pages"`
	Budgets   []pageAdmission          `json:"budgets"`
}

// Physical tree uses normal XYZ coordinates, within the logical generation,
// source and anchor-zoom namespace. Ancestor-owned crossing rows remain
// at that node; overflow remains local to the node, never a duplicate.
func pageXYZKey(parent cache.Key, group string, id uint32) (cache.Key, bool) {
	if id&0x80000000 == 0 {
		return groupKey(parent, fmt.Sprintf("%s_p_%08x", group, id)), true
	}
	depth, cx, cy, part := (id>>24)&3, (id>>20)&15, (id>>16)&15, id&0xffff
	if id&0x7c000000 != 0 || parent.Z+uint(depth) > 22 || cx >= 1<<depth || cy >= 1<<depth || part >= maxParentPages {
		return cache.Key{}, false
	}
	name := fmt.Sprintf("%s_xyz_a_%02d", group, parent.Z)
	if part != 0 {
		name += fmt.Sprintf("_p_%04x", part)
	}
	parent.Z += uint(depth)
	parent.X = parent.X<<depth | uint(cx)
	parent.Y = parent.Y<<depth | uint(cy)
	return groupKey(parent, name), true
}
func pageKey(parent cache.Key, group string, id uint32) cache.Key {
	key, _ := pageXYZKey(parent, group, id)
	return key
}
func pageCacheWriter(ordinary cache.Interface, root string, id uint32) cache.Interface {
	if id&0x80000000 != 0 {
		return &filecache.Cache{Basepath: root, MaxZoom: 22}
	}
	return ordinary
}
func xyzPageProfile(sql string, pages []completePageDescriptor) bool {
	xyz := strings.HasPrefix(sql, goSpatialXYZMarker)
	for _, p := range pages {
		if (p.ID&0x80000000 != 0) != xyz {
			return false
		}
	}
	return true
}
func parentPagesPath(root string, parent cache.Key, group string) string {
	return filepath.Join(root, groupKey(parent, group).String()) + ".rms-pages.json"
}
func pageDigestValid(v string) bool {
	if len(v) != 64 {
		return false
	}
	b, err := hex.DecodeString(v)
	return err == nil && hex.EncodeToString(b) == v
}
func samePageIdentity(p completeParentReceipt, parent cache.Key, group string) bool {
	if p.Format != "rms-tegola-complete-pages-v1" || p.Map != parent.MapName || p.Group != group || p.Z != parent.Z || p.X != parent.X || p.Y != parent.Y || !pageDigestValid(p.BundleSHA) || p.Pages == nil || p.Budgets == nil || len(p.Pages) > maxParentPages || len(p.Pages) != len(p.Budgets) {
		return false
	}
	for i, d := range p.Pages {
		if _, ok := pageXYZKey(parent, group, d.ID); !ok {
			return false
		}
		if p.Budgets[i].ID != d.ID || p.Budgets[i].DecodedBytes == 0 || p.Budgets[i].DecodedBytes > 32<<20 || (i > 0 && d.ID <= p.Pages[i-1].ID) || d.Features == 0 || d.Features > 20000 || d.WKBBytes == 0 || d.WKBBytes > 4<<20 || d.Bytes == 0 || d.Bytes > maxTile || !pageDigestValid(d.SHA) || !validPageBounds(d.Bounds) {
			return false
		}
	}
	return true
}
func readCompleteParentReceipt(root string, parent cache.Key, group string) (completeParentReceipt, bool, error) {
	var p completeParentReceipt
	key := groupKey(parent, group).String()
	if !safeParents(root, key) {
		return p, false, errors.New("invalid page parent path")
	}
	path := parentPagesPath(root, parent, group)
	f, err := os.OpenFile(path, os.O_RDONLY|syscall.O_NOFOLLOW, 0)
	if os.IsNotExist(err) {
		return p, false, nil
	}
	if err != nil {
		return p, false, err
	}
	defer f.Close()
	info, err := f.Stat()
	if err != nil || !info.Mode().IsRegular() || info.Size() <= 0 || info.Size() > 128*1024 {
		return p, false, errors.New("invalid page receipt size")
	}
	d := json.NewDecoder(io.LimitReader(f, 128*1024+1))
	d.DisallowUnknownFields()
	if err = d.Decode(&p); err != nil || d.Decode(new(any)) != io.EOF || !samePageIdentity(p, parent, group) {
		return p, false, errors.New("invalid page parent receipt")
	}
	return p, true, nil
}
func publishCompleteParentReceipt(root string, parent cache.Key, group string, p completeParentReceipt) error {
	if !samePageIdentity(p, parent, group) || !safeParents(root, groupKey(parent, group).String()) {
		return errors.New("invalid page receipt")
	}
	dest := parentPagesPath(root, parent, group)
	if err := os.MkdirAll(filepath.Dir(dest), 0700); err != nil {
		return err
	}
	if !safeParents(root, groupKey(parent, group).String()) {
		return errors.New("invalid page parent path")
	}
	if _, err := os.Lstat(dest); err == nil || !os.IsNotExist(err) {
		return errors.New("page receipt already exists")
	}
	f, err := os.CreateTemp(filepath.Dir(dest), ".rms-pages-*")
	if err != nil {
		return err
	}
	tmp := f.Name()
	defer os.Remove(tmp)
	if err = json.NewEncoder(f).Encode(p); err == nil {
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
	dir, err := os.Open(filepath.Dir(dest))
	if err != nil {
		return err
	}
	defer dir.Close()
	return dir.Sync()
}
func (r *runtime) expirePagesLocked() {
	now := time.Now()
	for k, e := range r.pagePending {
		if !e.publishing && !now.Before(e.expires) {
			os.Remove(e.path)
			delete(r.pagePending, k)
			delete(r.pageTokens, e.token)
		}
	}
	for k, e := range r.pageFinished {
		if !now.Before(e.expires) {
			delete(r.pageFinished, k)
		}
	}
}
func (r *runtime) finishPagesLocked(e *pendingPages, abort bool, out response) {
	os.Remove(e.path)
	delete(r.pagePending, groupKey(e.key, e.group).String())
	delete(r.pageTokens, e.token)
	if len(r.pageFinished) >= 64 {
		for k := range r.pageFinished {
			delete(r.pageFinished, k)
			break
		}
	}
	r.pageFinished[e.token] = finishedEntry{sha: e.sha, abort: abort, expires: time.Now().Add(pendingTTL), result: out}
}
func (r *runtime) preparePages(ctx context.Context, req request) response {
	if !r.groupLayout || req.Z == nil || req.X == nil || req.Y == nil || req.Token != "" || req.SHA != "" || len(req.Groups) != 1 {
		return response{Error: "invalid_request"}
	}
	group := req.Groups[0]
	sql, ok := r.pageSQL[group]
	if !ok {
		return response{Error: "invalid_group_selection"}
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
	parent := cache.Key{MapName: r.m.Name, Z: z, X: x, Y: y}
	k := groupKey(parent, group).String()
	lock := r.shard(parent.String())
	lock.Lock()
	defer lock.Unlock()
	_, ordinaryReady, code := r.groupReady(ctx, groupKey(parent, group))
	if code != "" {
		return response{Error: code}
	}
	if existing, ready, err := readCompleteParentReceipt(r.root, parent, group); err != nil {
		return response{Error: "cache_proof_mismatch"}
	} else if ready {
		if ordinaryReady || !xyzPageProfile(sql, existing.Pages) {
			return response{Error: "cache_proof_collision"}
		}
		return response{OK: true, Hit: true, Z: z, X: x, Y: y, Key: k}
	}
	if ordinaryReady {
		return response{Error: "ordinary_group_ready"}
	}
	r.groupMu.Lock()
	r.expireGroupsLocked()
	pending := false
	if e := r.groupPending[parent.String()]; e != nil {
		for _, d := range e.receipts {
			if d.Group == group {
				pending = true
				break
			}
		}
	}
	r.groupMu.Unlock()
	if pending {
		return response{Error: "group_pending"}
	}
	r.pageMu.Lock()
	r.expirePagesLocked()
	if r.pagePending[k] != nil {
		r.pageMu.Unlock()
		return response{Error: "group_pending"}
	}
	if len(r.pagePending)+r.pageReserved >= 2 {
		r.pageMu.Unlock()
		return response{Error: "pending_budget"}
	}
	r.pageReserved++
	r.pageMu.Unlock()
	defer func() { r.pageMu.Lock(); r.pageReserved--; r.pageMu.Unlock() }()
	random := make([]byte, 16)
	if _, err := rand.Read(random); err != nil {
		return response{Error: "token_failed"}
	}
	token := hex.EncodeToString(random)
	reserve, err := r.reserveRootSized(ctx, token, true)
	if err != nil {
		return response{Error: "root_pending_budget"}
	}
	defer os.Remove(reserve)
	stage := filepath.Join(r.pendingDir, token+".pages")
	f, err := os.OpenFile(stage, os.O_CREATE|os.O_EXCL|os.O_RDWR|syscall.O_NOFOLLOW, 0600)
	if err != nil {
		return response{Error: "stage_write_failed"}
	}
	success := false
	defer func() {
		f.Close()
		if !success {
			os.Remove(stage)
		}
	}()
	if _, err = queryCompletePageBundle(ctx, r.pageURI, sql, group, z, x, y, f); err != nil {
		return pageQueryError(err)
	}
	if err = f.Sync(); err != nil {
		return response{Error: "stage_write_failed"}
	}
	size, err := f.Seek(0, io.SeekEnd)
	if err != nil || size < 7 || size > maxPageBundleBytes {
		return response{Error: "page_staging_budget"}
	}
	if _, err = f.Seek(0, io.SeekStart); err != nil {
		return response{Error: "stage_read_failed"}
	}
	h := sha256.New()
	if n, err := io.Copy(h, io.LimitReader(f, maxPageBundleBytes+1)); err != nil || n != size {
		return response{Error: "stage_read_failed"}
	}
	digest := hex.EncodeToString(h.Sum(nil))
	e := &pendingPages{key: parent, group: group, token: token, sha: digest, path: stage, size: int(size), expires: time.Now().Add(pendingTTL)}
	r.pageMu.Lock()
	if r.pagePending == nil {
		r.pagePending = map[string]*pendingPages{}
		r.pageTokens = map[string]*pendingPages{}
		r.pageFinished = map[string]finishedEntry{}
	}
	r.pagePending[k] = e
	r.pageTokens[token] = e
	r.pageMu.Unlock()
	success = true
	return response{OK: true, Prepared: true, Z: z, X: x, Y: y, Key: k, Token: token, StagingKey: filepath.Base(r.pendingDir) + "/" + filepath.Base(stage), Bytes: e.size, SHA256: e.sha}
}
func pageQueryError(err error) response {
	var stage *pageStageFailure
	if errors.As(err, &stage) {
		p := stage.receipt
		code := "page_staging_budget"
		switch p.Reason {
		case "invalid_page_id", "invalid_page_bounds", "page_frame_invalid", "page_order":
			code = "page_frame_invalid"
		case "page_encode_failed":
			code = "page_query_failed"
		}
		return response{Error: code, PagePhase: "stage", PageRows: uint32(p.CompletedPages + 1), PageStage: &p}
	}
	var f *pageQueryFailure
	if errors.As(err, &f) {
		code := "page_query_failed"
		if f.Deadline {
			code = "deadline"
		}
		return response{Error: code, SQLState: f.State, PagePhase: f.Phase, PageRows: f.Rows}
	}
	switch err.Error() {
	case "page row exceeds bounds", "page compressed budget exceeded", "parent page count budget exceeded", "parent page staging budget exceeded":
		return response{Error: "page_staging_budget", PagePhase: "stage"}
	default:
		return response{Error: "page_query_failed", PagePhase: "stage"}
	}
}
func (r *runtime) publishPages(ctx context.Context, req request, abort bool) response {
	if !r.groupLayout || req.Z != nil || req.X != nil || req.Y != nil || len(req.Groups) != 0 || len(req.Token) != 32 || len(req.SHA) != 64 {
		return response{Error: "invalid_token"}
	}
	r.pageMu.Lock()
	r.expirePagesLocked()
	e := r.pageTokens[req.Token]
	finished, done := r.pageFinished[req.Token]
	r.pageMu.Unlock()
	if done && finished.sha == req.SHA && finished.abort == abort {
		return finished.result
	}
	if e == nil || e.sha != req.SHA {
		return response{Error: "stale_token"}
	}
	k := groupKey(e.key, e.group).String()
	lock := r.shard(e.key.String())
	lock.Lock()
	defer lock.Unlock()
	r.pageMu.Lock()
	if r.pageTokens[req.Token] != e || !time.Now().Before(e.expires) {
		finished, done := r.pageFinished[req.Token]
		r.pageMu.Unlock()
		if done && finished.sha == req.SHA && finished.abort == abort {
			return finished.result
		}
		return response{Error: "stale_token"}
	}
	if abort {
		out := response{OK: true}
		r.finishPagesLocked(e, true, out)
		r.pageMu.Unlock()
		return out
	}
	e.publishing = true
	r.pageMu.Unlock()
	defer func() {
		r.pageMu.Lock()
		if r.pageTokens[e.token] == e {
			e.publishing = false
		}
		r.pageMu.Unlock()
	}()
	f, err := os.OpenFile(e.path, os.O_RDONLY|syscall.O_NOFOLLOW, 0)
	if err != nil {
		return response{Error: "stage_read_failed"}
	}
	defer f.Close()
	info, err := f.Stat()
	if err != nil || !info.Mode().IsRegular() || info.Size() != int64(e.size) {
		return response{Error: "stage_file_invalid"}
	}
	h := sha256.New()
	if n, err := io.Copy(h, io.LimitReader(f, maxPageBundleBytes+1)); err != nil || n != int64(e.size) || hex.EncodeToString(h.Sum(nil)) != e.sha {
		return response{Error: "stage_hash_mismatch"}
	}
	if _, err = f.Seek(0, io.SeekStart); err != nil {
		return response{Error: "stage_read_failed"}
	}
	pages, err := readCompletePageBundle(f, e.group, nil)
	if err != nil {
		return response{Error: "page_frame_invalid"}
	}
	if pages == nil {
		pages = []completePageDescriptor{}
	}
	if !xyzPageProfile(r.pageSQL[e.group], pages) {
		return response{Error: "page_frame_invalid"}
	}
	budgets := req.PageBudgets
	if budgets == nil {
		budgets = []pageAdmission{}
	}
	receipt := completeParentReceipt{"rms-tegola-complete-pages-v1", e.key.MapName, e.group, e.key.Z, e.key.X, e.key.Y, e.sha, pages, budgets}
	if !samePageIdentity(receipt, e.key, e.group) {
		return response{Error: "page_admission_invalid"}
	}
	if _, ordinaryReady, code := r.groupReady(ctx, groupKey(e.key, e.group)); code != "" {
		return response{Error: code}
	} else if ordinaryReady {
		return response{Error: "ordinary_group_ready"}
	}
	if p, ready, err := readCompleteParentReceipt(r.root, e.key, e.group); err != nil {
		return response{Error: "cache_proof_mismatch"}
	} else if ready {
		if p.BundleSHA != e.sha {
			return response{Error: "cache_proof_collision"}
		}
	} else {
		if _, err = f.Seek(0, io.SeekStart); err != nil {
			return response{Error: "stage_read_failed"}
		}
		_, err = readCompletePageBundle(f, e.group, func(p completePageRecord) error {
			if ctx.Err() != nil {
				return ctx.Err()
			}
			key, ok := pageXYZKey(e.key, e.group, p.Descriptor.ID)
			if !ok {
				return errors.New("invalid page XYZ key")
			}
			if !safeParents(r.root, key.String()) {
				return errors.New("invalid page cache path")
			}
			path := filepath.Join(r.root, key.String())
			if _, err := os.Lstat(path + "-tmp"); err == nil || !os.IsNotExist(err) {
				return errors.New("page temp collision")
			}
			// Without a complete parent receipt, any prior page from an interrupted
			// publication is private/unready. Rewrite from the exact validated stage.
			// The ordinary cache cap controls requested source XYZ, not
			// authenticated physical descendants of a complete native parent.
			// Tegola's file.Cache.Set silently skips keys above MaxZoom.
			// Use the same official backend and root without relaxing the
			// ordinary source cap or creating a second representation.
			writer := pageCacheWriter(r.c, r.root, p.Descriptor.ID)
			if err := writer.Set(ctx, &key, p.Gzip); err != nil {
				return err
			}
			file, err := os.OpenFile(path, os.O_RDONLY|syscall.O_NOFOLLOW, 0)
			if err != nil {
				return err
			}
			err = file.Sync()
			file.Close()
			if err != nil {
				return err
			}
			dir, err := os.Open(filepath.Dir(path))
			if err != nil {
				return err
			}
			defer dir.Close()
			return dir.Sync()
		})
		if err != nil {
			return response{Error: "cache_write_failed"}
		}
		if ctx.Err() != nil {
			return response{Error: "deadline"}
		}
		if _, ordinaryReady, code := r.groupReady(ctx, groupKey(e.key, e.group)); code != "" {
			return response{Error: code}
		} else if ordinaryReady {
			return response{Error: "ordinary_group_ready"}
		}
		if err = publishCompleteParentReceipt(r.root, e.key, e.group, receipt); err != nil {
			return response{Error: "cache_proof_publish_failed"}
		}
	}
	out := response{OK: true, Z: e.key.Z, X: e.key.X, Y: e.key.Y, Key: k, Bytes: e.size, SHA256: e.sha}
	r.pageMu.Lock()
	r.finishPagesLocked(e, false, out)
	r.pageMu.Unlock()
	return out
}
