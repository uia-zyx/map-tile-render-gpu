"""Actual Compose model oracle; no Docker daemon/device or certificate issuance."""
import json, os, pathlib, subprocess, sys
sys.path.insert(0,str(pathlib.Path(__file__).resolve().parents[1]))
from tools.start_renderer import https_url
ROOT=pathlib.Path(__file__).resolve().parents[1]
CLI=sys.argv[1:] or ["docker","compose"]
RENDERERS={"renderer","renderer-cpu","renderer-cuda","renderer-nvidia","renderer-drm","renderer-wslg"}
def resolve(directory, args=(), environment=None):
    env={**os.environ,"MAP_HOST":"0.0.0.0","MAP_PORT":"9080","MAP_EXAMPLE_PORT":"9082",
         "POSTGRES_PASSWORD":"config-proof","MAP_READER_PASSWORD":"config-proof",
         **(environment or {})}
    return json.loads(subprocess.check_output([*CLI,"-f","compose.yml",*args,"--profile","*",
        "config","--format","json"],cwd=directory,env=env,text=True))
for directory,port in [(ROOT,8443),(ROOT/"examples",8444)]:
    direct=resolve(directory)
    assert "https" not in direct["services"]
    edge=resolve(directory,("-f",str(ROOT/"docker/https"/("example.yml" if directory==ROOT/"examples" else "root.yml"))))
    assert https_url(edge)==f"https://localhost:{port}/"
    assert set(edge["services"])-set(direct["services"])=={"https"}
    for mode in RENDERERS:
        server=edge["services"][mode]
        assert not server.get("ports"),mode
        for key in ("image","build","devices","deploy","volumes","profiles","user","depends_on"):
            assert server.get(key)==direct["services"][mode].get(key),(mode,key)
        assert server["environment"]["MAP_ALLOWED_HOSTS"]=="localhost"
        assert server["environment"]["MAP_ALLOWED_ORIGINS"]==f"https://localhost:{port}"
        assert server["environment"]["MAP_TILEJSON_ORIGIN"]==f"https://localhost:{port}"
    assert edge["services"].get("db")==direct["services"].get("db")
    proxy=edge["services"]["https"]
    assert proxy["ports"]==[dict(mode="ingress",host_ip="127.0.0.1",target=443,published=str(port),protocol="tcp")]
    assert not proxy.get("privileged") and not proxy.get("devices")
    assert set(proxy["environment"])=={"MAP_HTTPS_HOST","MAP_HTTPS_UPSTREAM","MAP_HTTPS_USER","MAP_HTTPS_PASSWORD_HASH"}
    assert all(v["target"] not in ("/var/run/docker.sock","/app/projects","/app/store") for v in proxy["volumes"])
    assert {v["target"] for v in proxy["volumes"]}=={"/data","/config","/etc/caddy/Caddyfile"}
    custom=resolve(directory,("-f",str(ROOT/"docker/https"/("example.yml" if directory==ROOT/"examples" else "root.yml"))),{"MAP_HTTPS_HOST":"maps.example.invalid","MAP_HTTPS_PORT":"9443","MAP_HTTPS_UPSTREAM":"renderer-cuda"})
    assert https_url(custom)=="https://maps.example.invalid:9443/"
    assert custom["services"]["https"]["environment"]["MAP_HTTPS_UPSTREAM"]=="renderer-cuda"
print("HTTPS Compose proof: HTTP unchanged, all 6 renderer profiles private, database unchanged, explicit origin and project-local CA volumes")
