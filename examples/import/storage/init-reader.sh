#!/bin/sh
set -eu
# Dedicated example database. Password is never interpolated into SQL; only a generated validated SHA-256 hash.
[ -n "${CLICKHOUSE_PASSWORD:-}" ] || { echo "Configure MAP_CLICKHOUSE_WRITER_PASSWORD" >&2; exit 1; }
[ -n "${MAP_CLICKHOUSE_READ_PASSWORD:-}" ] || { echo "Configure MAP_CLICKHOUSE_READ_PASSWORD" >&2; exit 1; }
[ "$CLICKHOUSE_PASSWORD" != "$MAP_CLICKHOUSE_READ_PASSWORD" ] || { echo "Use distinct reader/writer passwords" >&2; exit 1; }
hash=$(printf '%s' "$MAP_CLICKHOUSE_READ_PASSWORD" | sha256sum | cut -d' ' -f1)
clickhouse-client --user "$CLICKHOUSE_USER" --password "$CLICKHOUSE_PASSWORD" --query "CREATE USER IF NOT EXISTS storage_reader IDENTIFIED WITH sha256_hash BY '$hash' SETTINGS readonly=2, max_execution_time=12, max_result_rows=20001, max_result_bytes=33554432, max_rows_to_read=20000000, max_bytes_to_read=2147483648, max_memory_usage=536870912, result_overflow_mode='throw', read_overflow_mode='throw', timeout_overflow_mode='throw'"
# readonly=2 admits the renderer's bounded query settings, not DDL/DML.
# Importer grants SELECT only on the successfully verified immutable generation.
# IF NOT EXISTS intentionally leaves existing operator roles unchanged.
