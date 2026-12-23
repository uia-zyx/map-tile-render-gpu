# Local projects

This directory is mounted read/write to /app/projects by the root Compose file.
Store separate project folders, local configurations, styles, and imagery here.
For example: projects/my-map/config.json, projects/my-map/assets/data/,
projects/my-map/assets/images/. Relative source paths are resolved relative to
the selected configuration file.

To run a project configuration, set MAP_CONFIG=/app/projects/my-map/config.json
in the ignored root .env file and launch with docker compose up --build.
The host owns this data; stopping/recreating the renderer does not delete it.
Use MAP_UID/MAP_GID matching the owner of this folder on Linux. No automatic
chown or chmod of existing host files is performed. Keep secrets in environment
variables, not project JSON. Project API drafts are separate from active config.
