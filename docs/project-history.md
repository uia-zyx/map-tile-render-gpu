# История версий проектов / Project revision history

В локальной Map Tile Studio для сохранённого проекта откройте «История
версий». Сравните выбранную версию с текущей, затем восстановите её как
новую версию. При наличии несохранённых изменений сначала сохраните или
отмените их. Если другой клиент успел изменить проект, обновите редактор:
старый идентификатор версии не позволяет перезаписать новые настройки.

История содержит только настройки проекта, не версии исходных данных,
изображений, SVG-файлов, внешних таблиц или файловых вложений. Исходные
данные не удаляются, текущее состояние не изменяется при сравнении.
Хранятся последние 16 версий (до 6 МиБ внутреннего журнала; текущая версия
входит в лимит). Сохранение неизменившейся конфигурации не создаёт
дубликат. Восстановление ранее отличающейся конфигурации создаёт новый
идентификатор. Для старого проекта первая версия определяется по его
активным настройкам; время этой версии неизвестно.

For a saved project in the trusted local studio, open Revision history.
Review a metadata-only comparison and choose Restore as new revision.
Save or discard unsaved editor changes first. Existing source data and
assets are shared with all revisions of the same project and are never
deleted or restored by this feature.

### REST (local operator only)

- `GET /api/projects/{slug}` includes an opaque revision token.
- `PUT /api/projects/{slug}` accepts `If-Match: "<revision>"`.
  Legacy clients without the header retain the single-operator behavior.
- `GET /api/projects/{slug}/history`: bounded list of revision tokens,
  creation timestamps, reasons and current marker.
- `GET /api/projects/{slug}/history/{revision}/diff`: added, removed and
  changed style-object counts; order change; names of changed fixed
  metadata groups. No private paths, source values or raw SQL.
- `POST /api/projects/{slug}/history/{revision}/rollback` requires
  `{"expected_revision":"<current revision>"}`. Stale requests return
  409. Unknown or evicted target revisions return 404.

Rollback uses the ordinary full activation validation and replaces the
project's rendering snapshot/cache namespace. A bounded private journal
is prepared before the atomic active-configuration replacement, and
reconciles an interruption using the active digest. This is a local,
single-server operator capability, not distributed concurrency or
multi-user authorization. Public viewer mode does not enable project
storage or history. Roles, cluster replication and shared-store operation
are not implemented by this stage.
