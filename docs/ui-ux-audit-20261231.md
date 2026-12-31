# Studio UI/UX audit — 31 December 2026

The interface remains a universal GIS editor with the established Settings, Data, Map and Atlas workspaces. This audit is about usability, layout and interaction correctness, not a change to the cartographic data pipeline or database.

## Findings and changes

1. **Map pane control collision.** A wide desktop browser can still have a narrow map pane when both docks are open. At 1024×700 and 320×640, the centered PNG/PBF selector obscured the zoom/scale status. The compact layout now keys off the actual container width, rather than only the viewport width, and uses separate lanes for status, output selector and drawing/navigation controls.
2. **Native browser history bypassed dirty-state protection.** The navigation buttons checked unsaved style and data, but browser Back/Forward did not. The guard now runs before the parent project scope changes; cancelling leaves the current project, draft and URL intact. Accepted navigation follows the normal workspace reset rules. A pending save cannot be interrupted by same-document browser history navigation.
3. **Export cancellation changed the map output early.** The technical-export action switched PBF to PNG before confirming whether the operator wished to discard the current style draft. Output changes now follow the confirmation, not precede it.
4. **Contextual assistance was too sparse.** Added 70 bilingual help topics across map navigation, workspace actions, layer tree, data/cache/export, shapes, and style controls. A single delegated lightweight overlay is available on hover or keyboard focus, with bilingual explanatory text and inline SVG before/after examples. A touch help toggle enables inspection without executing actions. No permanent pane, extra map, image downloads, SQL, or renderer changes. The card stays open while hovered and is dismissible with Escape. Disabled tools remain disabled and limitations remain visible in the workflow.

## Verification

The browser suite uses the actual production React build in Chromium against an explicitly synthetic local HTTP fixture (no production user data). It exercises five viewport sizes, RU/EN and dark/light themes, project creation, layer selection, visible and source filters, cancelled invalid edits, refresh failure handling, sheet navigation, map control non-overlap, contextual help hover/focus/touch and dirty browser history. The `Studio UI and UX regression` workflow runs independently of native rendering tests on relevant changes. Native GPU throughput is outside this audit.
