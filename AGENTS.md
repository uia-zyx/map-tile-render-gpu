# RustMap Studio — project-wide rules

All contributions must follow [the universality and architecture contract](docs/UNIVERSALITY.md). It governs data, SQL, caches, rendering, SDK/API, interface, deployment and acceptance tests. It defines required invariants and target architecture, not a claim that every target capability is already implemented. Verify the capability of the actual build; do not disguise an unsupported path as a supported one. Fix correctness and shared data/style/cache architecture before a coordinated global UI redesign; do not hide broken functionality with cosmetic changes.

## Project UI rules

The application is a universal GIS and cartographic renderer, not a single-theme map editor. Apply these rules to all UI, dialogs, tooltips, guides and future controls; keep Russian and English equivalent.

1. Name general tools by **action, geometry and result** (layers, symbols, fill, outline, attributes, filters, scale, export), not a particular dataset, country, building class or topographic tradition. Do not call generic tools “civilian”, “topographic” or `OSM` tools. Thematic labels are appropriate only for a named style preset, actual source, specific symbol, or intentionally selected sheet layout.
2. Do not imply support the engine does not have. If an operation is limited to a geometry or recognized classification, use a short factual restriction beside the generic control (e.g. “Only features tagged as buildings”); do not broaden the algorithm by renaming it.
3. Prefer short labels, one clear action per control, consistent names, and a compact current status. Show a short hint only where needed. Place extended technical explanations behind a help disclosure or in the guide; use brief paragraphs or bullets. Use one canonical control per action; a contextual duplicate is allowed only when it materially improves discoverability or accessibility and shares the same state and validation. No empty notices. Keep controls keyboard-accessible, make errors specific, and explain how to resolve them.
4. Keep the four workspaces distinct, in this order: **Settings** (project-wide renderer, styles, palettes, templates, generalization and connection definitions), **Data** (actual source bindings, files, database metadata, group queries and validation), **Map** (layer tree, selected-layer styling, visual inspection), **Atlas** (sheet layout and output). Connections have one canonical definition and are referenced by Data; do not duplicate them. Project-wide settings belong to Settings, not a layer inspector. Atlas must not become a second source/cache administration screen.
5. Never hide meaningful limitations, attribution/licensing, safety or external-data consent, persistence scope, destructive-action consequences, or actual errors. Put these next to the relevant action, in plain language. Preserve user/source names and data values literally, and do not change serialized keys, API routes, IDs, algorithms or file formats as a copy edit.
6. Define layer styling, capabilities, filters and parameter validation in the canonical shared schema and engine contract; UI and SDK/API must expose the same supported semantics. Show geometry-compatible controls and templates, never invent a fallback capability or duplicate an independent configuration path.
7. Use the existing localization mechanism; update RU/EN together. Verify the actual browser entry point across desktop/mobile widths, keyboard access, no horizontal overflow, and real supported controls with native data. Preserve saved projects, source bindings, user assets and serialized values; verify migrations and cancellation before changes that affect persistence. Do not report unimplemented features or unsupported semantics as complete.

See `docs/STUDIO_WORKSPACE.md` for the workspace structure. Follow the same principles in any new UI.

## Code organization

Use the canonical layout in [docs/CODE_LAYOUT.md](docs/CODE_LAYOUT.md). Keep reusable cartographic code in the Rust library groups and HTTP/application orchestration under `src/server`; do not widen private interfaces only to move a file. Preserve root public library re-exports, HTTP/JSON/config compatibility, Docker entry points and user store paths. Place web validation in domain modules, feature controls in their component group, and tests beside their owners. Update embedded asset paths, CI filters and RU/EN coverage whenever code moves; preserve historical fixture references.

## Release and Docker publishing rules

- A release must reference an exact reviewed commit in canonical `main`, with
  all required native CI validations successful for that SHA. Reuse verified
  successes; run missing validations at the same commit before publishing.
- Publish containers only from an explicitly published versioned GitHub Release
  (`vX.Y.Z` or `vX.Y.Z-rc.N`). Build the standard CPU/WGPU, CUDA, and regional
  importer images from the same commit. Smoke-test all images before promoting
  version tags; record their digests. Never overwrite an existing version tag or
  publish an unvalidated build, mutable `latest`, branch snapshot, or draft.
- Use GHCR and the workflow's limited `GITHUB_TOKEN` permissions. Pin external
  Actions to reviewed commit SHAs. Do not copy secrets, operator projects,
  databases, caches, downloaded regional data, or credentials into build context.
  The only map data included are the reviewed synthetic demo fixtures and presets.
  Never change package visibility automatically; release images inherit the
  package owner's configured visibility (new GHCR packages are private by default).
- Keep separate CPU/WGPU/CUDA/importer version tags compatible with Compose and
  the launcher. Release startup pulls the chosen validated image without building;
  it must not trigger an importer, delete volumes, or retag an older local binary.
  See `docs/releases.md` before releasing.

## Contextual tool help

For user-facing map, style, data, and atlas tools, register contextual help in the shared `web/src/domain/ui/toolHelp.ts` catalog with a Russian/English name, purpose, constraints and a truthful illustrative before/after example. Use the existing `data-tool-help` mechanism, not independent popup implementations. A help overlay must not resize docks, alter the map, initiate network/SQL requests, or run the underlying action while in explicit help mode. Make it reachable by keyboard focus and the touch help toggle, dismissible by Escape, and positioned next to the tool without leaving the viewport. Keep operator errors and meaningful limitations visible in the actual workflow; tool help is supplementary. Include real browser checks at narrow map-pane widths as well as desktop and phone viewport widths.
