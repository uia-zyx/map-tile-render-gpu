FROM debian:trixie-slim AS managed-importer
RUN apt-get update && apt-get install -y --no-install-recommends python3 python3-psycopg2 python3-pyosmium osmium-tool=1.18.0-1 ca-certificates gdal-bin python3-gdal python3-numpy && rm -rf /var/lib/apt/lists/* && useradd --system --uid 10001 --create-home importer
RUN install -d -o importer -g importer /generations && touch /generations/.keep && chown importer:importer /generations/.keep
WORKDIR /app
COPY import/import.py import/contour_store.py import/osmium_thematic.py import/regional_data.py import/resource-profile.sh import/empty-query.sql import/config.json import/paper-background.geojson import/relief-colors.txt tests/test_regional_data.py tests/test_dem_capacity.py tests/test_import_auto.py tests/test_osmium_thematic.py ./
USER importer
ENTRYPOINT ["python3","/app/import.py"]

# Explicit CI-only external classic fixture; never the default importer image.
FROM managed-importer AS legacy-classic-test
USER root
RUN apt-get update && apt-get install -y --no-install-recommends osm2pgsql=2.1.1+ds-1 && rm -rf /var/lib/apt/lists/*
USER importer

# The final/default target has only Osmium for new PBF imports.
FROM managed-importer AS runtime
