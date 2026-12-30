//go:build linux

package main

import (
	"context"
	"errors"
	"io"

	"github.com/jackc/pgx/v4"
	"github.com/jackc/pgx/v4/pgxpool"
)

// A deliberately non-wrapping error receipt. Only fixed phases and a
// validated SQLSTATE leave the local producer; SQL, DSN, table/column names
// and arbitrary pgx error messages never enter logs or IPC.
type pageQueryFailure struct {
	Phase, State string
	Deadline     bool
	Rows         uint32
}

func (e *pageQueryFailure) Error() string { return "page source " + e.Phase + " failed" }
func pageSourceFailure(ctx context.Context, phase string, err error, rows uint32) error {
	switch phase {
	case "config", "connect", "begin", "query", "rows", "scan", "commit", "stage":
	default:
		phase = "stage"
	}
	f := &pageQueryFailure{Phase: phase, Rows: rows}
	var pg interface{ SQLState() string }
	if errors.As(err, &pg) {
		state := pg.SQLState()
		if len(state) == 5 {
			valid := true
			for _, c := range []byte(state) {
				if !(c >= '0' && c <= '9' || c >= 'A' && c <= 'Z') {
					valid = false
					break
				}
			}
			if valid {
				f.State = state
			}
		}
	}
	f.Deadline = errors.Is(err, context.DeadlineExceeded) || ctx.Err() == context.DeadlineExceeded || f.State == "57014"
	return f
}

// The caller passes only the generation-authenticated compiler SQL and the
// same configured Tegola provider URI. XYZ are positional query parameters,
// never interpolated into SQL. One bounded read-only source query yields
// ordinary ST_AsMVT page rows; no HTTP service or second vector store.
func queryCompletePageBundle(ctx context.Context, uri, compiledSQL, group string, z, x, y uint, w io.WriteSeeker) ([]completePageDescriptor, error) {
	if uri == "" || compiledSQL == "" || len(compiledSQL) > 256*1024 || !groupName(group) || z > 22 || x >= 1<<z || y >= 1<<z {
		return nil, pageSourceFailure(ctx, "config", errors.New("invalid complete page query contract"), 0)
	}
	poolCfg, err := pgxpool.ParseConfig(uri)
	if err != nil {
		return nil, pageSourceFailure(ctx, "config", err, 0)
	}
	cfg := poolCfg.ConnConfig
	if cfg.RuntimeParams == nil {
		cfg.RuntimeParams = map[string]string{}
	}
	cfg.RuntimeParams["default_transaction_read_only"] = "on"
	cfg.RuntimeParams["search_path"] = "pg_catalog,public"
	cfg.RuntimeParams["statement_timeout"] = "10s"
	cfg.RuntimeParams["lock_timeout"] = "2s"
	conn, err := pgx.ConnectConfig(ctx, cfg)
	if err != nil {
		return nil, pageSourceFailure(ctx, "connect", err, 0)
	}
	defer conn.Close(context.Background())
	tx, err := conn.BeginTx(ctx, pgx.TxOptions{AccessMode: pgx.ReadOnly, IsoLevel: pgx.RepeatableRead})
	if err != nil {
		return nil, pageSourceFailure(ctx, "begin", err, 0)
	}
	defer tx.Rollback(context.Background())
	rows, err := tx.Query(ctx, compiledSQL, int32(z), int32(x), int32(y), group)
	if err != nil {
		return nil, pageSourceFailure(ctx, "query", err, 0)
	}
	defer rows.Close()
	if goSpatialXYZProfile(compiledSQL) {
		return queryHybridPageRows(ctx, tx, rows, w, group, z, x, y)
	}
	var consumed uint32
	next := func() (completePageRow, bool, error) {
		var r completePageRow
		if !rows.Next() {
			if err := rows.Err(); err != nil {
				return r, false, pageSourceFailure(ctx, "rows", err, consumed)
			}
			return r, false, nil
		}
		if err := rows.Scan(&r.ID, &r.Features, &r.WKBBytes, &r.Bounds[0], &r.Bounds[1], &r.Bounds[2], &r.Bounds[3], &r.Raw); err != nil {
			return r, false, pageSourceFailure(ctx, "scan", err, consumed)
		}
		if ctx.Err() != nil {
			return r, false, pageSourceFailure(ctx, "rows", ctx.Err(), consumed)
		}
		consumed++
		return r, true, nil
	}
	result, err := writeCompletePageBundle(w, group, next)
	if err != nil {
		return nil, err
	}
	rows.Close()
	if err = tx.Commit(ctx); err != nil {
		return nil, pageSourceFailure(ctx, "commit", err, consumed)
	}
	return result, nil
}

// The generation-hashed SQL chooses exactly one row contract after inspecting
// its materialized complete source. No failed Go admission starts another SQL.
// Mode 0 is bounded full features, mode 1 is existing SQL-built root pages.
func queryHybridPageRows(ctx context.Context, tx pgx.Tx, rows pgx.Rows, w io.WriteSeeker, group string, z, x, y uint) ([]completePageDescriptor, error) {
	fields := rows.FieldDescriptions()
	if len(fields) < 22 || len(fields) > 54 || string(fields[0].Name) != "__rms_mode" || string(fields[len(fields)-8].Name) != "__rms_page_id" {
		return nil, pageSourceFailure(ctx, "scan", errors.New("invalid hybrid schema"), 0)
	}
	if !rows.Next() {
		if err := rows.Err(); err != nil {
			return nil, pageSourceFailure(ctx, "rows", err, 0)
		}
		rows.Close()
		if err := tx.Commit(ctx); err != nil {
			return nil, pageSourceFailure(ctx, "commit", err, 0)
		}
		return writeCompletePageBundle(w, group, func() (completePageRow, bool, error) { return completePageRow{}, false, nil })
	}
	first, err := rows.Values()
	if err != nil || len(first) != len(fields) {
		return nil, pageSourceFailure(ctx, "scan", errors.New("invalid hybrid row"), 0)
	}
	mode, ok := first[0].(int32)
	if !ok || (mode != 0 && mode != 1) {
		return nil, pageSourceFailure(ctx, "scan", errors.New("invalid hybrid mode"), 0)
	}
	var consumed uint32
	next := func() ([]interface{}, bool, error) {
		var vals []interface{}
		if first != nil {
			vals = first
			first = nil
		} else {
			if !rows.Next() {
				if err := rows.Err(); err != nil {
					return nil, false, pageSourceFailure(ctx, "rows", err, consumed)
				}
				return nil, false, nil
			}
			var err error
			vals, err = rows.Values()
			if err != nil {
				return nil, false, pageSourceFailure(ctx, "scan", err, consumed)
			}
		}
		m, valid := int32(0), false
		if len(vals) == len(fields) {
			m, valid = vals[0].(int32)
		}
		if !valid || m != mode {
			return nil, false, pageSourceFailure(ctx, "scan", errors.New("mixed hybrid row contract"), consumed)
		}
		if ctx.Err() != nil {
			return nil, false, pageSourceFailure(ctx, "rows", ctx.Err(), consumed)
		}
		consumed++
		return vals, true, nil
	}
	if mode == 0 {
		keys := make([]string, 0, len(fields)-22)
		for _, field := range fields[14 : len(fields)-8] {
			keys = append(keys, string(field.Name))
		}
		features, err := goSpatialRead(func() ([]interface{}, bool, error) {
			vals, ok, err := next()
			if !ok || err != nil {
				return nil, ok, err
			}
			for _, v := range vals[len(vals)-8:] {
				if v != nil {
					return nil, false, errors.New("unexpected hybrid SQL page")
				}
			}
			return vals[1 : len(vals)-8], true, nil
		}, keys, group)
		if err != nil {
			return nil, pageSourceFailure(ctx, "rows", err, consumed)
		}
		rows.Close()
		if err = tx.Commit(ctx); err != nil {
			return nil, pageSourceFailure(ctx, "commit", err, consumed)
		}
		return goSpatialCompletePages(ctx, features, w, group, z, x, y)
	}
	result, err := writeCompletePageBundle(w, group, func() (completePageRow, bool, error) {
		var r completePageRow
		vals, ok, err := next()
		if !ok || err != nil {
			return r, ok, err
		}
		for _, v := range vals[1 : len(vals)-8] {
			if v != nil {
				return r, false, pageSourceFailure(ctx, "scan", errors.New("unexpected hybrid feature row"), consumed)
			}
		}
		p := vals[len(vals)-8:]
		var good bool
		r.ID, good = p[0].(int64)
		if !good || r.ID < 0x80000000 || r.ID >= 0x80000000+maxParentPages {
			return r, false, pageSourceFailure(ctx, "scan", errors.New("invalid hybrid root page id"), consumed)
		}
		r.Features, good = p[1].(int64)
		if !good {
			return r, false, pageSourceFailure(ctx, "scan", errors.New("invalid hybrid page features"), consumed)
		}
		r.WKBBytes, good = p[2].(int64)
		if !good {
			return r, false, pageSourceFailure(ctx, "scan", errors.New("invalid hybrid page bytes"), consumed)
		}
		for i := range r.Bounds {
			r.Bounds[i], good = p[3+i].(float64)
			if !good {
				return r, false, pageSourceFailure(ctx, "scan", errors.New("invalid hybrid page bounds"), consumed)
			}
		}
		if p[7] != nil {
			r.Raw, good = p[7].([]byte)
			if !good {
				return r, false, pageSourceFailure(ctx, "scan", errors.New("invalid hybrid page raw"), consumed)
			}
		}
		return r, true, nil
	})
	if err != nil {
		return nil, err
	}
	rows.Close()
	if err = tx.Commit(ctx); err != nil {
		return nil, pageSourceFailure(ctx, "commit", err, consumed)
	}
	return result, nil
}
