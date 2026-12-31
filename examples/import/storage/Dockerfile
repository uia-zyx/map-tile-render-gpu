FROM debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends python3 python3-gdal python3-venv ca-certificates && rm -rf /var/lib/apt/lists/* \
 && python3 -m venv /opt/storage && /opt/storage/bin/pip install --no-cache-dir pyarrow==19.0.1
WORKDIR /app
COPY import/storage/import_storage.py import/storage/pbf_rows.py import/storage/osmconf.ini /app/storage/
COPY import/config.json import/paper-background.geojson /app/
ENV PYTHONUNBUFFERED=1 HOME=/tmp
ENTRYPOINT ["/opt/storage/bin/python","/app/storage/import_storage.py"]
