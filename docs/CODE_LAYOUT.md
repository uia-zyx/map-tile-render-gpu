# Структура кода / Code layout

RustMap Studio separates reusable cartographic algorithms from HTTP/application orchestration and the web editor. The first architecture stage reorganizes **existing implementations**, not rendering behavior or data formats.

## Repository map

```text
src/
  main.rs                 executable entry point (Tokio → server::run)
  lib.rs                  public library facade / compatibility re-exports
  engine/                 tile geometry, CPU/WGPU/CUDA rasterization, masks, blending
  style/                  labels, symbols, marker/pattern, rules, visibility, raster styling
  data/                   source adapters, typed catalog, PostGIS pool/WKB, source cache windows
  project/                persisted project model, history, bounded file imports and Python helpers
  infra/                  structured observability
  sdk.rs                  high-level in-process rendering facade
  server/
    mod.rs                application state, startup and HTTP router composition
    api/                  XYZ-related services, WMS/WMTS/MVT, terrain, export, sheets, search, UI serving
    render/               composite/meta render orchestration, masks, bounded admission
    cache/                final PNG, raw/scene/parent/exact vector caches and cache accounting
    project_services/     active projects, drawing and builtin style provisioning
    ai/                   provider, agent, chat and local PDF/map reference handling
    security/             request/authority guard
web/
  src/
    main.tsx              browser entry point
    app/                  application workspace composition
    api/                  shared HTTP client (server contract boundary)
    domain/               types, validation and pure client logic; tests beside implementation
      data/               filters, metadata and query construction
      map/                drawing, projection and terrain preview
      project/            project editing / persistence / AI domain
      render/             composite requests, MVT/meta tiles, typed errors, retries
      style/              labels, rules, styles, templates and symbolization
      export/             sheet/export calculations
      ui/                 guide, layout and safe UI failures
    components/           grouped feature UI (data, map, styles, export, ai, layout)
    styles/               common CSS; feature-specific CSS next to its component
    i18n/                 RU/EN dictionary and recursive localization oracle
    sdk/                  typed agent SDK
sdk/                      Rust consumer example and Python HTTP client package
examples/                 unchanged launch/import configuration, presets and store paths
store/                    unchanged user-managed projects, raster, vector and cache locations
projects/                 unchanged compatibility storage
tests/                   native integration and end-to-end HTTP/browser tests
tools/                   launchers, verification tools and benchmarks
docs/                    operator and developer documentation
```

### Compatibility and dependency boundaries

- Canonical library paths include `map_tile_render_gpu::engine::geometry`, `::style::labels`, `::data::sources` and `::infra::observability`. The established root imports (`::geometry`, `::labels`, `::sources`, `::project`, `::cuda`, etc.) remain explicit re-exports of the **same modules/types**. No duplicate implementations. Internal modules remain crate-private.
- `src/server/mod.rs` retains one private server facade with explicit `#[path]` declarations during this stage. Existing private sibling access and `pub(super)` restrictions are preserved instead of widening all server internals to public. Physical folders establish responsibility boundaries; the next stage can extract narrower state/service interfaces independently, with tests. `server::run` is the only executable startup path.
- HTTP route names, JSON fields, config schema, Cargo binary and library import names, Docker services, environment keys and store/volume layouts are unchanged. Existing module-specific `RUST_LOG` filters remain compatible: moved modules explicitly retain their former tracing targets (including the root executable target). Structured `map_observability` targets also remain unchanged. Existing projects do not migrate or re-import. The distribution is named `rustmap-studio`, with the original library import and CLI executable retained. The CUDA `.cu` kernel moved with the backend; Docker and host-oracle paths were updated, not kernel instructions.
- Rust helpers embedded with `include_str!` / `include_bytes!` are colocated with the owning module or reference unchanged repo assets. Do not introduce absolute machine paths. Build manifests, CI path filters, host-oracle/benchmark fixtures must follow source moves. Historical benchmark `git show <old-sha>:src/labels.rs` intentionally uses the old commit's original path.
- The web production entry remains `web/src/main.tsx`. Keep networking in `api` or render-domain transport helpers, pure validation in `domain`, rendering/control presentation in `components`, and application state in `app`. Use relative imports or existing module facades; do not duplicate behavior in the UI. Keep RU/EN and recursive component coverage intact.

### Developer verification

```sh
cargo check --locked --all-targets --features ai-provider
cargo test --locked --features ai-provider
npm ci --prefix web
npm test --prefix web
npm run build --prefix web
python3 -m unittest discover -s tests -p test_start_renderer.py -q
```

For native HTTP/browser and actual GPU/PostGIS coverage use the existing CI fixtures. Host CUDA CPU oracle is not physical GPU validation. The architecture stage deliberately does not split large algorithms or introduce new crates/wire contracts; do that one tested subsystem at a time.

## Коротко по-русски

В `src/engine` находятся алгоритмы отрисовки, `src/style` — оформление, `src/data` — источники, `src/project` — сохранение проекта, `src/infra` — диагностика. HTTP, композиция, кеши, проекты и ИИ находятся в отдельных подразделах `src/server`. `src/main.rs` только запускает сервер, `src/lib.rs` сохраняет старые публичные пути импортов. В `web/src` разделены приложение, API, доменная логика, тематические компоненты, стили и переводы. Не переносите пользовательские файлы, таблицы и настройки в исходники. При добавлении нового модуля обновляйте соответствующий facade/CI и тестируйте через обычный запуск. Старые проекты, Docker, URL и данные не требуют миграции.
