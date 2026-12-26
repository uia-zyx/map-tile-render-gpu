# Typed style rule tree / Дерево правил

Студия: **Карта и стили → инспектор слоя → Правила оформления → свойство →
Дерево правил (IF / ELSE)**. Для каждой ветви задайте диапазон z, вложенные
AND/OR/NOT или простое условие, значение свойства и поведение после
совпадения. Порядок задаётся кнопками вверх/вниз. «Остановить» возвращает
результат сразу; «Продолжить» позволяет следующей совпавшей ветви заменить
результат. ELSE используется только при отсутствии совпадений.

This is the bounded, native **per-property** rule tree. It works for the six
existing typed geometry expression properties: fill, stroke, point color,
width, radius, opacity. It is not a new independent symbol pass, a source SQL
filter or a cross-property action tree. Labels stay independent. The rule
zoom is the native rendering zoom, as for existing expressions; it is not
a physical map-scale denominator. Existing expression modes and documents
remain unchanged. Existing advanced-paint compatibility restrictions remain.

Example for an expression in `style.expressions.width`:

```json
{
  "op": "rules",
  "rules": [
    {
      "min_zoom": 4,
      "max_zoom": 20,
      "predicate": {
        "kind": "all",
        "children": [
          {"kind":"condition","condition":{"input":{"kind":"field","field":"class"},"op":"eq","value":"primary"}},
          {"kind":"not","child":{"kind":"condition","condition":{"input":{"kind":"field","field":"hidden"},"op":"eq","value":true}}}
        ]
      },
      "stop": false,
      "value": 4
    },
    {
      "min_zoom": 14,
      "max_zoom": 22,
      "predicate":{"kind":"condition","condition":{"input":{"kind":"field","field":"class"},"op":"eq","value":"primary"}},
      "stop":true,
      "value":8
    }
  ],
  "fallback":1
}
```

The native evaluator preserves explicit scalar typing and the existing
comparison semantics. In particular NOT negates a Boolean result; a
comparison against a missing property can be false and therefore become true
under NOT. Use explicit is_null/is_not_null when presence matters.
Bounds: 1–16 ordered rules, 1–8 children per AND/OR, exactly one NOT child,
depth at most 4 (root = 1), at most 32 nodes per predicate and 128 total
expression rows per style, including branches and predicate nodes. Rule
zoom bounds are inclusive 0–22 and validated; unknown keys, missing required
fields, invalid outputs or arbitrary operators are rejected. Conservative
query padding includes all potential output widths/radii even when a rule is
not active.

The legend lists only rules enabled at the current z, plus ELSE, and
evaluates a concrete zoom-only result when possible. Attribute-dependent
entries describe configured rules, not a histogram of data.
