# Curved line labels / Подписи по изгибу линии

In **Map and styles → Layer → Labels → Placement: Along line**, select
**Follow curve** instead of **Tangent**. Set the maximum change in direction
between adjacent shaped clusters (5–60°, default 25°). A label that cannot fit
or crosses a tight bend is omitted whole, rather than wrapping backwards or
painting only part of its name. Custom saved styles without this option are unchanged. New stock road/stream presets enable Follow curve automatically.

В **Карте и стилях → Слой → Подписи → Размещение: Вдоль линии** выберите
**По изгибу линии**. Настройте максимальный изгиб (5–60°, по умолчанию 25°).
Если подпись не помещается или изгиб слишком резкий, она скрывается целиком.
Для собственных слоёв прежняя настройка «По касательной» сохраняется. В новых готовых дорожных и речных стилях включён изгиб; его можно отключить.

```json
{"placement":"line","line_layout":"follow_curve","max_turn_deg":25}
```

This is an opt-in single-line style without a background plate or independent
manual rotation. The existing pixel offset, source field, numeric size field,
color, halo, scale and repeat-distance controls remain available. Fonts must
cover the actual text; missing shaped glyphs do not get replaced with fake
names or a broken partial label.

The Rust implementation shapes Unicode visual/script runs using pinned
Rustybuzz and the same frozen installed font bytes used for glyph masks.
Ligatures and combining marks retain their cluster offsets. Each cluster gets
a path tangent, each glyph a conservative rotated box. The existing
higher-priority collision selection, global full-feature repeat phase,
source padding, straight-RGBA CPU label compositing and tile-independent
world pixels are preserved. Curved masks are merged (halo first, ink second),
not drawn on top of neighboring glyph ink. Old tangent layouts are unchanged.

Design reference (not a port of its code): MapServer official main pinned to
[84320b9d](https://github.com/MapServer/MapServer/commit/84320b9d151fe8c9a2c29fa320f0225996e526c2),
[`msPolylineLabelPath` / `msLineLabelPath`](https://github.com/MapServer/MapServer/blob/84320b9d151fe8c9a2c29fa320f0225996e526c2/src/mapprimitive.cpp#L1961-L2244)
and [glyph-angle limit](https://github.com/MapServer/MapServer/blob/84320b9d151fe8c9a2c29fa320f0225996e526c2/src/mapprimitive.cpp#L2363-L2396).

Tests exercise Cyrillic, Arabic contextual forms, mixed-direction text,
combining/ligature geometry, sharp-turn rejection, exact adjacent tile vs wide
label paint and candidate phase. The regional test compares the actual named
Tulitsa river with tangent/no-label controls, then exact WMS, XYZ and expanded
CPU metatile tile crops and repeated requests. This makes no claim of separate
physical GPU verification or full arbitrary-script font coverage.


Stock Russian, European, USGS, OSM, Soviet, Swiss, US and urban presets enable
the curve for eligible named roads and streams (35° roads, 45° streams).
Polygon water, building, point and authored multistrand or manually rotated
labels keep their existing placement. Existing auto-seeded example projects
upgrade only labels exactly equal to the old stock label, once; customized
labels, linked definitions, data and other paint remain unchanged. A local
migration marker prevents a later user-selected tangent from being reset.
No regional reimport is necessary.

The single-line curve source halo remains bounded; the shared compositor
continues to use its existing 1200 px padding. Native regional evidence
includes actual named road bends, curved/tangent/no-label images, adjacent
XYZ/WMS parity and collision priority tests.
