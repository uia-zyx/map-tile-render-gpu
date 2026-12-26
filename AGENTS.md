# RustMap Studio — project UI rules

The application is a universal GIS and cartographic renderer, not a single-theme map editor. Apply these rules to all UI, dialogs, tooltips, guides and future controls; keep Russian and English equivalent.

1. Name general tools by **action, geometry and result** (layers, symbols, fill, outline, attributes, filters, scale, export), not a particular dataset, country, building class or topographic tradition. Do not call generic tools “civilian”, “topographic” or `OSM` tools. Thematic labels are appropriate only for a named style preset, actual source, specific symbol, or intentionally selected sheet layout.
2. Do not imply support the engine does not have. If an operation is limited to a geometry or recognized classification, use a short factual restriction beside the generic control (e.g. “Only features tagged as buildings”); do not broaden the algorithm by renaming it.
3. Prefer short labels, one clear action per control, consistent names, and a compact current status. Show a short hint only where needed. Place extended technical explanations behind a help disclosure or in the guide; use brief paragraphs or bullets. No duplicate controls or empty notices. Keep controls keyboard-accessible, make errors specific, and explain how to resolve them.
4. Keep the three workspaces distinct: **Data** (sources, files, connections, validation), **Map & styles** (layer tree and selected-layer editing), **Sheets & export** (rendering, layout and output). Project-wide rendering settings belong to project settings, not a layer inspector.
5. Never hide meaningful limitations, attribution/licensing, safety or external-data consent, persistence scope, destructive-action consequences, or actual errors. Put these next to the relevant action, in plain language. Preserve user/source names and data values literally, and do not change serialized keys, API routes, IDs, algorithms or file formats as a copy edit.
6. Use the existing localization mechanism; update RU/EN together. Verify actual desktop/mobile UI where possible, no horizontal overflow, and real supported controls with native data. Do not report unimplemented features or unsupported semantics as complete.

See `docs/STUDIO_WORKSPACE.md` for the workspace structure. Follow the same principles in any new UI.
