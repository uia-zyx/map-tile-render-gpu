#!/bin/sh
# Shared, bounded resource detection for the regional database and importer.
# No host inspection outside the container, no persistent configuration writes.
set -eu
read_limit() { [ -r "$1" ] && cat "$1" || true; }
# Cap only with finite numeric limits. Values larger than visible RAM (including
# cgroup v1's unlimited sentinel and v2 "max") cannot increase the budget.
cap_memory() {
  awk -v current="$1" -v limit="$2" 'BEGIN{
    if(limit ~ /^[0-9]+$/ && limit+0>=0 && limit+0<current*1048576) print int((limit+0)/1048576);
    else print current
  }'
}
cap_cpu() {
  awk -v current="$1" -v quota="$2" -v period="$3" 'BEGIN{
    if(quota ~ /^[0-9]+$/ && quota+0>0 && period ~ /^[0-9]+$/ && period+0>0){
      q=int(quota/period); if(q<1)q=1; if(q<current)current=q;
    } print current
  }'
}
# Walk visible cgroup ancestors as well as root; Docker private namespaces
# typically expose the container's own limit directly under /sys/fs/cgroup.
scan_limits() {
  dir=$1
  scan_root=$2
  while [ "$dir" != "" ] && [ -d "$dir" ]; do
    memory=$(cap_memory "$memory" "$(read_limit "$dir/memory.max")")
    memory=$(cap_memory "$memory" "$(read_limit "$dir/memory.high")")
    memory=$(cap_memory "$memory" "$(read_limit "$dir/memory.limit_in_bytes")")
    quota=$(read_limit "$dir/cpu.max")
    if [ -n "$quota" ]; then
      # cpu.max has precisely two whitespace-separated fields.
      read -r q period <<EOF
$quota
EOF
      cpu=$(cap_cpu "$cpu" "$q" "${period:-}")
    fi
    cpu=$(cap_cpu "$cpu" "$(read_limit "$dir/cpu.cfs_quota_us")" "$(read_limit "$dir/cpu.cfs_period_us")")
    [ "$dir" != "$scan_root" ] || break
    dir=${dir%/*}
    case "$dir/" in "$scan_root/"*) ;; *) break ;; esac
  done
}
# Classify only visible block device evidence; virtual/overlay/network storage
# remains generic rather than guessing that a Docker volume is physical NVMe.
classify_storage() {
  case "$1" in
    */virtual/*|*/virtio*/*|*/dm-*|*/loop*|*/md*) printf 'generic\n'; return;;
  esac
  case "$2" in
    1) printf 'hdd\n';;
    0) case "${1##*/}" in nvme*) printf 'nvme\n';; *) printf 'ssd\n';; esac;;
    *) printf 'generic\n';;
  esac
}
detect_storage() {
  data=${PGDATA:-/var/lib/postgresql/data}
  dev=$(awk -v path="$data" '$5=="/" || $5==path || index(path,$5 "/")==1 {
    if(length($5)>best){best=length($5);dev=$3}
  } END{print dev}' /proc/self/mountinfo 2>/dev/null || true)
  case "$dev" in ""|*[!0-9:]*) printf 'generic\n'; return;; esac
  device=$(readlink -f "/sys/dev/block/$dev" 2>/dev/null || true)
  case "$device" in /sys/devices/*) ;; *) printf 'generic\n'; return;; esac
  # The mount may be a partition; its parent owns the block queue.
  if [ ! -r "$device/queue/rotational" ] && [ -r "$device/partition" ]; then
    device=${device%/*}
  fi
  classify_storage "$device" "$(read_limit "$device/queue/rotational")"
}
detect() {
  memory=$(awk '/^MemTotal:/ && $2 ~ /^[0-9]+$/ {print int($2/1024); exit}' /proc/meminfo 2>/dev/null || true)
  case "$memory" in ''|*[!0-9]*) memory=2048;; esac
  cpu=$(nproc 2>/dev/null || getconf _NPROCESSORS_ONLN 2>/dev/null || printf '2\n')
  case "$cpu" in ''|0|*[!0-9]*) cpu=2;; esac
  detected_storage=$(detect_storage)
  root=/sys/fs/cgroup
  v2=$(awk -F: '$1=="0"&&$2=="" {print $3; exit}' /proc/self/cgroup 2>/dev/null || true)
  scan_limits "$root" "$root"
  case "$v2" in /*) [ "$v2" = / ] || scan_limits "$root$v2" "$root";; esac
  for controller in memory cpu cpu,cpuacct cpuacct,cpu; do
    base="$root/$controller"
    scan_limits "$base" "$base"
    case "$controller" in
      memory) path=$(awk -F: '$2 ~ /(^|,)memory(,|$)/ {print $3;exit}' /proc/self/cgroup 2>/dev/null || true);;
      *) path=$(awk -F: '$2 ~ /(^|,)cpu(,|$)/ {print $3;exit}' /proc/self/cgroup 2>/dev/null || true);;
    esac
    case "$path" in /*) [ "$path" = / ] || scan_limits "$base$path" "$base";; esac
  done
}
bounded() {
  # Arguments: candidate, min, max. Inputs are already integers.
  n=$1; [ "$n" -ge "$2" ] || n=$2; [ "$n" -le "$3" ] || n=$3
  printf '%s\n' "$n"
}
pick() { if [ -z "$1" ] || [ "$1" = auto ]; then printf '%s\n' "$2"; else printf '%s\n' "$1"; fi; }
calculate() {
  case "$memory:$cpu" in *[!0-9:]*|:*|*:) echo "Invalid detected memory/CPU" >&2; exit 2;; esac
  if [ "${#memory}" -gt 9 ] || [ "${#cpu}" -gt 6 ]; then
    echo "Detected resource dimensions out of range" >&2; exit 2
  fi
  if [ "$memory" -lt 256 ] || [ "$cpu" -lt 1 ]; then
    echo "Regional PostgreSQL requires at least 256 MiB and one CPU; raise Docker/WSL limits" >&2; exit 2
  fi
  # Cap memory input before arithmetic on enormous hosts. Effective cache is a
  # planner estimate, not allocated. Reserve most memory for OS, importer,
  # renderer and concurrent SQL work; work_mem is PER operation/worker.
  budget=$(bounded "$memory" 256 32768)
  shared="$(bounded "$((budget/8))" 32 4096)MB"
  effective="$(bounded "$((budget*3/8))" 96 12288)MB"
  # A larger base on well-provisioned machines benefits grouping and sorting.
  # The actual work memory is capped again below by connection/worker count.
  work="$(bounded "$((budget/2048))" 1 16)MB"
  maintenance="$(bounded "$((budget/32))" 16 512)MB"
  autovacuum="$(bounded "$((budget/128))" 8 128)MB"
  parallel=$(bounded "$((cpu/2))" 0 6)
  # The shared machine still needs CPU for the renderer and OS. On small
  # RAM limits retain conservative parallelism even with many exposed cores.
  [ "$budget" -ge 8192 ] || parallel=$(bounded "$parallel" 0 2)
  gather=0
  [ "$cpu" -lt 4 ] || gather=1
  if [ "$cpu" -ge 8 ] && [ "$budget" -ge 8192 ]; then gather=2; fi
  parallel_maintenance=$(bounded "$((cpu/4))" 0 2)
  cache=$(bounded "$((budget/8))" 32 4096)
  threads=$(bounded "$((cpu/2))" 1 8)
  connections=$(bounded "$((cpu*4+32))" 50 100)
  profile=${REGION_PG_PROFILE:-auto}
  storage_requested=${REGION_PG_STORAGE:-auto}
  storage=$storage_requested
  storage_basis=explicit
  if [ "$storage" = auto ]; then
    storage=${detected_storage:-generic}
    storage_basis=visible_block_device
    [ "$storage" != generic ] || storage_basis=unknown_generic
  fi
  jit=off
  analyze_scale=0.02
  vacuum_scale=0.1
  vacuum_workers=$(bounded "$((cpu/4))" 2 4)
  if [ "$budget" -lt 4096 ]; then vacuum_workers=2; fi
  case "$profile" in
    auto) ;;
    legacy) connections=100; shared=256MB; effective=1GB; work=4MB; maintenance=128MB; autovacuum=128MB; parallel=8; gather=2; parallel_maintenance=2; jit=on; analyze_scale=0.1; vacuum_scale=0.2; vacuum_workers=3;;
    *) echo "REGION_PG_PROFILE must be auto or legacy" >&2; exit 2;;
  esac
  case "$storage" in
    generic) cost=2.0; io=16; maintenance_io=10;;
    ssd) cost=1.1; io=100; maintenance_io=64;;
    nvme) cost=1.1; io=200; maintenance_io=100;;
    hdd) cost=4.0; io=2; maintenance_io=2;;
    *) echo "REGION_PG_STORAGE must be auto, generic, ssd, nvme or hdd" >&2; exit 2;;
  esac
  shared=$(pick "${REGION_PG_SHARED_BUFFERS:-auto}" "$shared")
  effective=$(pick "${REGION_PG_EFFECTIVE_CACHE_SIZE:-auto}" "$effective")
  connections=$(pick "${REGION_PG_MAX_CONNECTIONS:-auto}" "$connections")
  case "$connections" in ''|0*|*[!0-9]*) echo "REGION_PG_MAX_CONNECTIONS must be auto or integer 20..800" >&2; exit 2;; esac
  [ "${#connections}" -le 3 ] && [ "$connections" -ge 20 ] && [ "$connections" -le 800 ] || { echo "REGION_PG_MAX_CONNECTIONS must be 20..800" >&2; exit 2; }
  # PostgreSQL may have several simultaneous sort/hash nodes per backend and
  # each parallel worker consumes its own work_mem. Reserve at most a quarter
  # of the capped RAM for an intentionally pessimistic model: four concurrent
  # hash/sort operations at the standard hash multiplier (2). The active
  # worker ceiling (including explicit parallel overrides) is considered
  # below before computing the final auto choice. This is not a hard executor
  # memory limit; application admission remains essential.
  parallel=$(pick "${REGION_PG_MAX_PARALLEL_WORKERS:-auto}" "$parallel")
  case "$parallel" in 0) ;; ''|0*|*[!0-9]*) echo "Invalid max parallel workers" >&2; exit 2;; esac
  [ "${#parallel}" -le 4 ] && [ "$parallel" -le 1024 ] || { echo "Max parallel workers must be 0..1024" >&2; exit 2; }
  work_guard_kib=$((budget*1024/(32*(connections+parallel))))
  if [ "$profile" = auto ]; then
    automatic_kib=$(bounded "$work_guard_kib" 64 "$((${work%MB}*1024))")
    if [ "$automatic_kib" -ge 1024 ]; then work="$((automatic_kib/1024))MB"; else work="${automatic_kib}kB"; fi
    if [ "$connections" -gt 400 ] && [ "$budget" -lt 8192 ]; then
      echo "Warning: high max_connections with less than 8 GiB; limit active clients" >&2
    fi
  fi
  work=$(pick "${REGION_PG_WORK_MEM:-auto}" "$work")
  maintenance=$(pick "${REGION_PG_MAINTENANCE_WORK_MEM:-auto}" "$maintenance")
  autovacuum=$(pick "${REGION_PG_AUTOVACUUM_WORK_MEM:-auto}" "$autovacuum")
  cost=$(pick "${REGION_PG_RANDOM_PAGE_COST:-auto}" "$cost")
  io=$(pick "${REGION_PG_EFFECTIVE_IO_CONCURRENCY:-auto}" "$io")
  maintenance_io=$(pick "${REGION_PG_MAINTENANCE_IO_CONCURRENCY:-auto}" "$maintenance_io")
  stats_target=${REGION_PG_ANALYZE_STATISTICS_TARGET:-250}
  case "$stats_target" in ''|0*|*[!0-9]*) echo "Invalid statistics target" >&2; exit 2;; esac
  [ "${#stats_target}" -le 4 ] && [ "$stats_target" -ge 100 ] && [ "$stats_target" -le 1000 ] || { echo "Statistics target must be 100..1000" >&2; exit 2; }
  jit=$(pick "${REGION_PG_JIT:-auto}" "$jit")
  case "$jit" in on|off) ;; *) echo "REGION_PG_JIT must be auto, on or off" >&2; exit 2;; esac
  vacuum_workers=$(pick "${REGION_PG_AUTOVACUUM_MAX_WORKERS:-auto}" "$vacuum_workers")
  case "$vacuum_workers" in ''|*[!0-9]*) echo "Invalid autovacuum workers" >&2; exit 2;; esac
  [ "${#vacuum_workers}" -le 2 ] && [ "$vacuum_workers" -ge 1 ] && [ "$vacuum_workers" -le 16 ] || { echo "Autovacuum workers must be 1..16" >&2; exit 2; }
  analyze_scale=$(pick "${REGION_PG_AUTOVACUUM_ANALYZE_SCALE_FACTOR:-auto}" "$analyze_scale")
  vacuum_scale=$(pick "${REGION_PG_AUTOVACUUM_VACUUM_SCALE_FACTOR:-auto}" "$vacuum_scale")
  for scale in "$analyze_scale" "$vacuum_scale"; do
    awk -v v="$scale" 'BEGIN{exit !(v ~ /^[0-9]+([.][0-9]+)?$/ && v+0>=0 && v+0<=1)}' || {
      echo "Autovacuum scale factors must be 0..1" >&2; exit 2;
    }
  done
  # Write-heavy regional imports can cause repeated checkpoints. Bound the
  # automatic WAL target to RAM and actual available disk space (a soft limit,
  # not a reservation or guarantee). Preserve PostgreSQL durability defaults.
  disk_free_mib=unknown
  if [ -d "${PGDATA:-/var/lib/postgresql/data}" ]; then
    free_kib=$(df -Pk "${PGDATA:-/var/lib/postgresql/data}" 2>/dev/null | awk 'END{print $4}' || true)
    case "$free_kib" in ''|*[!0-9]*) ;; *) disk_free_mib=$((free_kib/1024));; esac
  fi
  wal_max=1024
  if [ "$profile" = auto ]; then
    wal_max=$(bounded "$((budget/8))" 1024 4096)
    if [ "$disk_free_mib" != unknown ]; then
      disk_cap=$(bounded "$((disk_free_mib/8))" 1024 4096)
      wal_max=$(bounded "$wal_max" 1024 "$disk_cap")
    fi
  fi
  wal_min=$(bounded "$((wal_max/4))" 80 1024)
  checkpoint=10min; vacuum_naptime=30s
  wal_compression=off
  # PGLZ is bundled. Compression trades CPU for lower full-page WAL writes.
  if [ "$cpu" -ge 4 ] && [ "$budget" -ge 4096 ]; then wal_compression=on; fi
  if [ "$profile" = legacy ]; then wal_min=80; checkpoint=5min; vacuum_naptime=1min; wal_compression=off; fi
  wal_max=$(pick "${REGION_PG_MAX_WAL_SIZE:-auto}" "${wal_max}MB")
  wal_min=$(pick "${REGION_PG_MIN_WAL_SIZE:-auto}" "${wal_min}MB")
  checkpoint=$(pick "${REGION_PG_CHECKPOINT_TIMEOUT:-auto}" "$checkpoint")
  checkpoint_target=$(pick "${REGION_PG_CHECKPOINT_COMPLETION_TARGET:-auto}" 0.9)
  vacuum_naptime=$(pick "${REGION_PG_AUTOVACUUM_NAPTIME:-auto}" "$vacuum_naptime")
  wal_compression=$(pick "${REGION_PG_WAL_COMPRESSION:-auto}" "$wal_compression")
  case "$wal_compression" in on|off|pglz) ;; *) echo "REGION_PG_WAL_COMPRESSION must be auto, off, on or pglz" >&2; exit 2;; esac
  huge_pages=$(pick "${REGION_PG_HUGE_PAGES:-auto}" try)
  case "$huge_pages" in try|off) ;; *) echo "REGION_PG_HUGE_PAGES must be auto, try or off (never require unverified host huge pages)" >&2; exit 2;; esac
  # Parallel processes need worker slots; leave room for background workers.
  max_worker_processes=$(pick "${REGION_PG_MAX_WORKER_PROCESSES:-auto}" "$(bounded "$((parallel+4))" 8 1028)")
  case "$max_worker_processes" in ''|0*|*[!0-9]*) echo "Invalid max_worker_processes" >&2; exit 2;; esac
  [ "${#max_worker_processes}" -le 5 ] && [ "$max_worker_processes" -ge "$parallel" ] && [ "$max_worker_processes" -le 1028 ] || { echo "Worker slots must be >= max_parallel_workers and <=1028" >&2; exit 2; }
  track_io=$(pick "${REGION_PG_TRACK_IO_TIMING:-auto}" off)
  case "$track_io" in on|off) ;; *) echo "REGION_PG_TRACK_IO_TIMING must be auto, on or off" >&2; exit 2;; esac
  gather=$(pick "${REGION_PG_MAX_PARALLEL_WORKERS_PER_GATHER:-auto}" "$gather")
  parallel_maintenance=$(pick "${REGION_PG_MAX_PARALLEL_MAINTENANCE_WORKERS:-auto}" "$parallel_maintenance")
}
print_profile() {
  printf '%s\n' "profile=$profile" "storage=$storage" "storage_requested=$storage_requested" "storage_basis=$storage_basis" "effective_memory_mib=$memory" "effective_cpu_count=$cpu" \
    "max_connections=$connections" "shared_buffers=$shared" "effective_cache_size=$effective" "work_mem=$work" \
    "maintenance_work_mem=$maintenance" "autovacuum_work_mem=$autovacuum" \
    "random_page_cost=$cost" "effective_io_concurrency=$io" "maintenance_io_concurrency=$maintenance_io" "default_statistics_target=$stats_target" "max_parallel_workers=$parallel" \
    "max_parallel_workers_per_gather=$gather" "max_parallel_maintenance_workers=$parallel_maintenance" \
    "jit=$jit" "autovacuum_max_workers=$vacuum_workers" "autovacuum_analyze_scale_factor=$analyze_scale" \
    "autovacuum_vacuum_scale_factor=$vacuum_scale" "track_io_timing=$track_io" "automatic_work_mem_guard_kib=$work_guard_kib" \
    "max_wal_size=$wal_max" "min_wal_size=$wal_min" "wal_compression=$wal_compression" "checkpoint_timeout=$checkpoint" "checkpoint_completion_target=$checkpoint_target" \
    "autovacuum_naptime=$vacuum_naptime" "huge_pages=$huge_pages" "max_worker_processes=$max_worker_processes" "disk_free_mib=$disk_free_mib" \
    "import_cache_mib=$cache" "import_threads=$threads"
}
case "${1:-}" in
  limits)
    # Diagnostic-only synthetic resource caps; never starts PostgreSQL.
    [ "$#" -eq 6 ] || exit 2
    printf "%s %s\n" "$(cap_memory "$2" "$4")" "$(cap_cpu "$3" "$5" "$6")";;
  storage)
    [ "$#" -eq 3 ] || exit 2
    classify_storage "$2" "$3";;
  profile)
    if [ "$#" -eq 3 ]; then memory=$2; cpu=$3; else detect; fi
    calculate; print_profile;;
  import)
    detect; calculate
    printf '%s %s %s %s\n' "$cache" "$threads" "$memory" "$cpu";;
  postgres)
    detect; calculate
    echo "Regional PostgreSQL effective profile (explicit environment overrides applied):" >&2
    print_profile >&2
    exec /usr/local/bin/docker-entrypoint.sh "$@" \
      -c "max_connections=$connections" -c "shared_buffers=$shared" -c "effective_cache_size=$effective" -c "work_mem=$work" \
      -c "maintenance_work_mem=$maintenance" -c "autovacuum_work_mem=$autovacuum" \
      -c "random_page_cost=$cost" -c "effective_io_concurrency=$io" -c "maintenance_io_concurrency=$maintenance_io" \
      -c "default_statistics_target=$stats_target" \
      -c "max_parallel_workers=$parallel" -c "max_parallel_workers_per_gather=$gather" \
      -c "jit=$jit" -c "autovacuum_max_workers=$vacuum_workers" -c "autovacuum_analyze_scale_factor=$analyze_scale" \
      -c "autovacuum_vacuum_scale_factor=$vacuum_scale" -c "track_io_timing=$track_io" \
      -c "max_parallel_maintenance_workers=$parallel_maintenance" -c "max_worker_processes=$max_worker_processes" \
      -c "min_wal_size=$wal_min" -c "max_wal_size=$wal_max" -c "checkpoint_timeout=$checkpoint" \
      -c "checkpoint_completion_target=$checkpoint_target" -c "wal_compression=$wal_compression" \
      -c "autovacuum_naptime=$vacuum_naptime" -c "huge_pages=$huge_pages";;
  *) exec /usr/local/bin/docker-entrypoint.sh "$@";;
esac
