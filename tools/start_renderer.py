#!/usr/bin/env python3
"""Reuse or build one image, probe actual Docker GPU exposure, and start one renderer service.

Compose cannot use a container-discovered device to retroactively grant
it access. The launcher selects an explicit profile target after an actual
strict WGPU pipeline probe. CPU is only an explicit mode/auto fallback.
"""
from __future__ import annotations

import argparse
import base64
from dataclasses import dataclass, field, replace
import json
import http.client
import ipaddress
import webbrowser
import os
from pathlib import Path
import platform
import re
import stat
import ssl
import time
import subprocess
import sys
import uuid

try:
    from .release_docker import release_version, release_image, ReleaseError, SOURCE as RELEASE_SOURCE
except ImportError:  # Direct execution: python tools/start_renderer.py
    from release_docker import release_version, release_image, ReleaseError, SOURCE as RELEASE_SOURCE

RENDERERS = frozenset({"renderer", "renderer-cpu", "renderer-nvidia", "renderer-drm", "renderer-wslg", "renderer-cuda"})
VENDORS = {"nvidia": "0x10de", "amd": "0x1002", "intel": "0x8086"}
PCI_TO_VENDOR = {v: k for k, v in VENDORS.items()}
DRM_NODE = re.compile(r"/dev/dri/renderD[0-9]+\Z")


class LaunchError(RuntimeError):
    pass


@dataclass(frozen=True)
class Candidate:
    service: str
    label: str
    vendor: str | None = None
    env: dict[str, str] = field(default_factory=dict)
    backend: str | None = None


CPU = Candidate("renderer-cpu", "CPU (явно)", env={
    "MAP_RENDERER": "cpu", "MAP_REQUIRE_HARDWARE_GPU": "0",
    "MAP_GPU_DEVICE": "/dev/null:/dev/null",
})


class Docker:
    def __init__(self, file: Path, project: str | None = None):
        self.file = file.resolve()
        self.project_dir = self.file.parent.parent if self.file.parent.name == "import" and self.file.parent.parent.name == "examples" else self.file.parent
        self.release_env: dict[str, str] = {}
        self.source_env: dict[str, str] = {}
        self.prefix = ["docker", "compose"]
        if self.project_dir != self.file.parent:
            self.prefix += ["--project-directory", str(self.project_dir)]
        self.prefix += ["-f", str(self.file)]
        # Load the public regional defaults first and optional ignored
        # operator overrides second, without printing either file.
        local = self.project_dir / ".env.local"
        if local.is_file():
            defaults = self.project_dir / ".env"
            if defaults.is_file():
                self.prefix += ["--env-file", str(defaults)]
            self.prefix += ["--env-file", str(local)]
        # Linux bind ownership: respect operator values in shell or either
        # Compose env file, otherwise use the current unprivileged user.
        self.host_ids = {}
        if hasattr(os,"getuid") and os.getuid()!=0:
            for name,value in (("MAP_UID",os.getuid()),("MAP_GID",os.getgid())):
                explicitly_set = any(
                    f.is_file() and any(re.match(r"^\s*(?:export\s+)?"+name+r"\s*[=:]",line)
                                       for line in f.read_text(encoding="utf-8-sig").splitlines())
                    for f in (self.project_dir/".env",local)
                )
                if not explicitly_set:
                    self.host_ids[name]=str(value)
        if project:
            self.prefix += ["--project-name", project]

    def enable_https(self) -> None:
        root = Path(__file__).resolve().parents[1]
        name = "example.yml" if self.file.parent.name == "examples" else "root.yml"
        self.prefix += ["-f", str(root / "docker/https" / name)]

    def _run(self, argv: list[str], env: dict[str, str] | None = None,
             capture: bool = True, timeout: int | None = None) -> subprocess.CompletedProcess:
        try:
            return subprocess.run(argv, cwd=self.file.parent, env={**self.host_ids, **os.environ, **self.release_env, **self.source_env, **(env or {})},
                                  text=True, encoding="utf-8", errors="replace",
                                  capture_output=capture, timeout=timeout, check=False)
        except FileNotFoundError as e:
            raise LaunchError("Docker CLI не найден.") from e

    def compose(self, args: list[str], env: dict[str, str] | None = None,
                capture: bool = True, timeout: int | None = None) -> subprocess.CompletedProcess:
        # Do not let a caller's default profiles or orphan-cleanup option
        # start other renderers/remove a stopped rollback container.
        settings = {**(env or {}), "COMPOSE_PROFILES": "", "COMPOSE_REMOVE_ORPHANS": "false"}
        return self._run(self.prefix + args, settings, capture, timeout)

    def cli(self, args: list[str], capture: bool = True, timeout: int | None = None):
        return self._run(["docker"] + args, capture=capture, timeout=timeout)

    def actual_probe(self, candidate: Candidate) -> tuple[bool, str]:
        # A unique name allows cleanup of only our own transient container if
        # a broken driver hangs. No service ports or database dependencies.
        name = "map-gpu-probe-" + uuid.uuid4().hex[:12]
        args = ["run", "--rm", "--no-deps", "-T", "--name", name,
                candidate.service, "--cuda-info" if candidate.service == "renderer-cuda" else "--gpu-info"]
        try:
            result = self.compose(args, candidate.env, timeout=90)
        except subprocess.TimeoutExpired:
            try:
                cleanup = self.cli(["rm", "-f", name], timeout=30)
                if cleanup.returncode and "no such container" not in (cleanup.stderr or "").lower():
                    return False, "таймаут диагностики; проверить тестовый контейнер " + name
            except (subprocess.TimeoutExpired, LaunchError):
                return False, "таймаут диагностики; удалить тестовый контейнер " + name
            return False, "таймаут GPU probe (90 с)"
        return inspect_probe(result, candidate)


def inspect_probe(result: subprocess.CompletedProcess, candidate: Candidate) -> tuple[bool, str]:
    if result.returncode:
        # Never dump the resolved Compose config or environment (it may
        # contain secrets). Report a few actionable, stable failure classes.
        log = ((result.stdout or "") + (result.stderr or "")).lower()
        if "no eligible gpu adapter" in log:
            return False, "строгая проверка не нашла подходящий аппаратный адаптер"
        if "could not select device driver" in log or "nvidia-container-cli" in log:
            return False, "Docker не предоставил NVIDIA GPU/runtime"
        if "no such file or directory" in log or "not a device" in log:
            return False, "daemon не видит устройство или bind-путь"
        return False, f"GPU probe завершился кодом {result.returncode}"
    info = None
    for line in reversed((result.stdout or "").splitlines()):
        try:
            obj = json.loads(line)
        except ValueError:
            continue
        if isinstance(obj, dict) and "hardware_confirmed" in obj and "adapter" in obj:
            info = obj
            break
    if not info or info.get("software") is not False or info.get("hardware_confirmed") is not True:
        return False, "нет подтверждения аппаратного GPU (software/unknown)"
    vendor = info.get("vendor")
    backend = info.get("backend")
    name = info.get("adapter")
    name_valid = isinstance(name, str) and 0 < len(name) <= 512 and name.isprintable()
    if not name_valid or backend not in ("Vulkan", "Gl", "Cuda"):
        return False, "неожиданный формат фактического GPU probe"
    if backend == "Cuda" and (candidate.service != "renderer-cuda" or vendor != VENDORS["nvidia"] or info.get("kernel_readback_verified") is not True):
        return False, "нет проверенного CUDA kernel readback"
    if candidate.backend and backend != candidate.backend:
        return False, "probe вернул другой backend"
    if not isinstance(vendor, str) or vendor.lower() not in PCI_TO_VENDOR:
        return False, "PCI vendor неизвестен или не входит в NVIDIA/AMD/Intel"
    if candidate.vendor and vendor.lower() != VENDORS[candidate.vendor]:
        return False, "probe вернул адаптер другого производителя"
    return True, f"{name} · {backend} · {vendor}"


def compose_environment(config: dict) -> dict:
    try:
        env = config["services"]["renderer"]["environment"]
    except (TypeError, KeyError) as e:
        raise LaunchError("Не найден базовый renderer в Compose.") from e
    if isinstance(env, list):
        env = dict(item.split("=", 1) for item in env if isinstance(item, str) and "=" in item)
    if not isinstance(env, dict):
        raise LaunchError("Некорректное окружение renderer в Compose.")
    return env


def renderer_images(config: dict) -> dict[str, str]:
    """Resolve effective images from all profiles; never print the full config."""
    services = config.get("services", {})
    try:
        names = {family: services[service]["image"] for family, service in
                 (("cpu", "renderer-cpu"), ("wgpu", "renderer"), ("cuda", "renderer-cuda"))}
        if any(services[service]["image"] != names["wgpu"]
               for service in ("renderer-nvidia", "renderer-drm", "renderer-wslg")):
            raise LaunchError("WGPU профили должны использовать один образ MAP_WGPU_IMAGE.")
    except (KeyError, TypeError) as e:
        raise LaunchError("Не найдены образы CPU/WGPU/CUDA в Compose.") from e
    if any(not isinstance(v, str) or not v or any(c.isspace() for c in v) or "@" in v for v in names.values()):
        raise LaunchError("Для образов CPU/WGPU/CUDA нужны корректные имена с тегами.")
    def canonical(name: str) -> str:
        tail = name.rsplit("/", 1)[-1]
        if ":" not in tail:
            name += ":latest"
        head = name.split("/", 1)[0]
        if "/" not in name:
            return "docker.io/library/" + name
        if "." not in head and ":" not in head and head != "localhost":
            return "docker.io/" + name
        if head in ("docker.io", "index.docker.io"):
            path = name.split("/", 1)[1]
            return "docker.io/" + ("library/" if "/" not in path else "") + path
        return name
    if len({canonical(name) for name in names.values()}) != 3:
        raise LaunchError("Задайте разные теги MAP_CPU_IMAGE, MAP_WGPU_IMAGE и MAP_CUDA_IMAGE.")
    return names


def image_family(service: str) -> str:
    return "cpu" if service == "renderer-cpu" else "cuda" if service == "renderer-cuda" else "wgpu"


def local_image_id(docker: Docker, name: str) -> str | None:
    result = docker.cli(["image", "inspect", "--format", "{{.Id}}", name], timeout=30)
    if not result.returncode:
        image_id = result.stdout.strip()
        if re.fullmatch(r"sha256:[0-9a-f]{64}", image_id):
            return image_id
        raise LaunchError("Docker вернул некорректный ID образа.")
    if "no such image" in (result.stderr or "").lower() or "not found" in (result.stderr or "").lower():
        return None
    raise LaunchError("Не удалось проверить локальный образ Docker.")


def standard_image_id(docker: Docker, name: str) -> str | None:
    image_id = local_image_id(docker, name)
    if image_id is None:
        return None
    result = docker.cli(["image", "inspect", "--format", "{{json .Config}}", image_id], timeout=30)
    if result.returncode:
        raise LaunchError("Не удалось проверить совместимость локального образа.")
    info = json.loads(result.stdout)
    if (isinstance(info, dict) and info.get("Entrypoint") == ["/usr/local/bin/map-entrypoint"]
            and "MAP_RENDERER=auto" in (info.get("Env") or [])):
        return image_id
    return None


def ensure_image(docker: Docker, names: dict[str, str], service: str,
                 no_build: bool = False, force_build: bool = False) -> None:
    family = image_family(service)
    name = names[family]
    if not force_build and local_image_id(docker, name):
        print("Используется готовый образ:", name, flush=True)
        return
    # CPU and WGPU are the same standard Docker target, with distinct tags.
    # Retag only an absent destination; never retag CUDA or overwrite another
    # existing family image on ordinary switches.
    if not force_build and family != "cuda":
        other = "wgpu" if family == "cpu" else "cpu"
        image_id = standard_image_id(docker, names[other])
        if image_id is None:
            # Migration from the former default tag; only a verified standard image.
            image_id = standard_image_id(docker, "map-tile-render-gpu:local")
        if image_id is not None:
            if local_image_id(docker, name) is None:
                if docker.cli(["image", "tag", image_id, name], capture=False, timeout=30).returncode:
                    raise LaunchError("Не удалось присвоить тег совместимому локальному образу.")
            if local_image_id(docker, name) is None:
                raise LaunchError("Новый тег локального образа не подтверждён.")
            print("Локальный тег без сборки:", name, flush=True)
            return
    if no_build:
        raise LaunchError("Локальный образ отсутствует: " + name + ". Запустите без --no-build либо с --build.")
    target = {"cpu": "renderer-cpu", "wgpu": "renderer", "cuda": "renderer-cuda"}[family]
    print("Сборка только:", target, flush=True)
    if docker.compose(["build", target], capture=False).returncode or local_image_id(docker, name) is None:
        raise LaunchError("Сборка Docker образа не прошла.")


def release_environment(version: str) -> dict[str, str]:
    version=release_version(version)
    return {f"MAP_{family.upper()}_IMAGE":release_image(family,version)
            for family in ("cpu","wgpu","cuda","importer")}


def pull_release_image(docker: Docker, name: str, family: str, version: str) -> None:
    # Never retag an older local binary as a Release. The versioned registry
    # manifest must be pulled and its packaged platform/provenance verified.
    if name != release_image(family,version):
        raise LaunchError("Compose не использует ожидаемый версионный образ Release.")
    print("Загрузка готового образа:",name,flush=True)
    if docker.cli(["pull",name],capture=False,timeout=1800).returncode:
        raise LaunchError("Не удалось загрузить Release. Если пакет приватный, выполните docker login ghcr.io с разрешённым доступом read:packages.")
    result=docker.cli(["image","inspect","--format","{{json .}}",name],timeout=30)
    if result.returncode:
        raise LaunchError("Не удалось проверить загруженный образ Release.")
    image=json.loads(result.stdout)
    if not isinstance(image,dict) or not isinstance(image.get("Config"),dict):
        raise LaunchError("Docker вернул некорректные данные образа Release.")
    labels=image["Config"].get("Labels") or {}
    expected="standard" if family in ("cpu","wgpu") else family
    if (not isinstance(labels,dict) or image.get("Architecture")!="amd64" or image.get("Os")!="linux" or
            labels.get("org.opencontainers.image.source")!=RELEASE_SOURCE or
            labels.get("org.opencontainers.image.version")!=version or
            labels.get("org.rustmap.family")!=expected or
            not isinstance(labels.get("org.opencontainers.image.revision"),str) or
            not re.fullmatch(r"[0-9a-f]{40}",labels["org.opencontainers.image.revision"])):
        raise LaunchError("Загруженный образ не соответствует платформе, версии или семейству Release.")


def guided_arguments() -> list[str]:
    print("RustMap Studio · запуск")
    print("1. Основное приложение\n2. Региональный пример (готовые данные)")
    area = input("Выберите [1]: ").strip() or "1"
    if area not in ("1", "2"):
        raise LaunchError("Выберите 1 или 2.")
    print("1. Авто\n2. CPU\n3. WGPU (строго аппаратный)\n4. CUDA (NVIDIA)")
    mode = input("Рендер [1]: ").strip() or "1"
    if mode not in ("1", "2", "3", "4"):
        raise LaunchError("Выберите 1–4.")
    return (["--example"] if area == "2" else []) + ["--mode", {"1":"auto", "2":"cpu", "3":"wgpu", "4":"cuda"}[mode], "--open"]


def ready_ui_url(config: dict, selected: Candidate) -> str | None:
    ports = config.get("services", {}).get(selected.service, {}).get("ports", [])
    matching = [p for p in ports if isinstance(p, dict) and str(p.get("target")) == "8080"]
    if len(matching) != 1:
        return None
    p = matching[0]
    raw = p.get("host_ip") or "127.0.0.1"
    try:
        ip = ipaddress.ip_address(raw if raw != "localhost" else "127.0.0.1")
        port = int(p.get("published"))
    except (ValueError, TypeError):
        return None
    if not 1 <= port <= 65535:
        return None
    if ip.is_unspecified:
        ip = ipaddress.ip_address("::1" if ip.version == 6 else "127.0.0.1")
    host = f"[{ip}]" if ip.version == 6 else str(ip)
    return f"http://{host}:{port}/"


def open_ready_ui(docker: Docker, config: dict, selected: Candidate) -> None:
    url = ready_ui_url(config, selected)
    if not url:
        print("Откройте адрес из docker compose ps вручную.")
        return
    # Never open an unrelated localhost when the selected Docker daemon is remote.
    context = docker.cli(["context", "inspect", "--format", '{{(index .Endpoints "docker").Host}}'], timeout=20)
    if context.returncode or not context.stdout.strip().startswith(("unix://", "npipe://")) or os.environ.get("DOCKER_HOST", "").startswith(("tcp://", "ssh://")):
        print("Удалённый Docker: откройте опубликованный адрес вручную.")
        return
    from urllib.parse import urlsplit
    uri = urlsplit(url)
    try:
        connection = http.client.HTTPConnection(uri.hostname, uri.port, timeout=5)
        try:
            connection.request("GET", "/healthz")
            response = connection.getresponse()
            payload = response.read(65537)
            health = json.loads(payload) if len(payload) <= 65536 else {}
            expected = image_family(selected.service)
            backend = "gpu" if expected == "wgpu" else expected
            if response.status != 200 or not isinstance(health, dict) or health.get("status") != "ok" or health.get("backend") != backend:
                raise ValueError("health mismatch")
        finally:
            connection.close()
    except (OSError, ValueError, http.client.HTTPException):
        print("Сервер запущен, но адрес браузера не подтверждён:", url)
        return
    print("Studio:", url)
    try:
        if not webbrowser.open(url):
            print("Откройте Studio вручную по этому адресу.")
    except webbrowser.Error:
        print("Откройте Studio вручную по этому адресу.")


def https_url(config: dict) -> str:
    """Only the explicit edge configuration may determine the HTTPS origin."""
    from urllib.parse import urlsplit
    services = config.get("services", {})
    try:
        url = services["renderer"]["environment"]["MAP_TILEJSON_ORIGIN"]
        edge = services["https"]
        u = urlsplit(url)
        port = u.port
        host = u.hostname
        raw_host = edge["environment"]["MAP_HTTPS_HOST"]
        ports = edge.get("ports", [])
        if host is not None:
            try:
                ipaddress.ip_address(host)
                valid_host = True
            except ValueError:
                valid_host = len(host) <= 253 and all(
                    re.fullmatch(r"[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?", label)
                    for label in host.split(".")
                )
        else:
            valid_host = False
        if (not valid_host or u.scheme != "https" or not host or host != raw_host.lower()
                or u.path not in ("", "/") or u.username or u.password or u.query or u.fragment
                or not port or not any(str(p.get("target")) == "443" and str(p.get("published")) == str(port)
                                       for p in ports if isinstance(p, dict))
                or any(services[name].get("ports") for name in RENDERERS)
                or services.get("db", {}).get("ports")):
            raise ValueError("unsafe edge")
        return url.rstrip("/") + "/"
    except (KeyError, TypeError, ValueError, AttributeError) as e:
        raise LaunchError("HTTPS требует корректный MAP_HTTPS_HOST/PORT и только один опубликованный edge-порт.") from e


def launch_https(docker: Docker, config: dict, selected: Candidate, open_browser: bool) -> None:
    url = https_url(config)
    result = docker.compose(["up", "-d", "--no-build", "--wait", "--wait-timeout", "60", "https"],
                            {**selected.env, "MAP_HTTPS_UPSTREAM": selected.service}, capture=False, timeout=180)
    if result.returncode:
        raise LaunchError("HTTPS edge не запустился; renderer не публикует HTTP-порт.")
    print("Studio HTTPS:", url)
    print("Локальная CA: доверьте только root.crt после проверки отпечатка; см. docs/https.md.")
    # Verify a local edge using its own public root in a disposable SSL
    # context. This neither writes certificates nor modifies system trust.
    from urllib.parse import urlsplit
    uri = urlsplit(url)
    context = docker.cli(["context", "inspect", "--format", '{{(index .Endpoints "docker").Host}}'], timeout=20)
    if context.returncode or not context.stdout.strip().startswith(("unix://", "npipe://")) or os.environ.get("DOCKER_HOST", "").startswith(("tcp://", "ssh://")):
        print("Удалённый Docker: откройте указанный адрес вручную.")
        return

    def healthy(tls: ssl.SSLContext | None = None) -> bool:
        try:
            connection = http.client.HTTPSConnection(uri.hostname, uri.port, timeout=3, context=tls)
            try:
                connection.request("GET", "/healthz")
                response = connection.getresponse()
                payload = response.read(65537)
                expected = image_family(selected.service)
                backend = "gpu" if expected == "wgpu" else expected
                health = json.loads(payload) if len(payload) <= 65536 else {}
                return response.status == 200 and isinstance(health, dict) and health.get("status") == "ok" and health.get("backend") == backend
            finally:
                connection.close()
        except (OSError, ValueError, http.client.HTTPException):
            return False

    # Only auto-verify the built-in local loopback deployment. A custom
    # proxy or public authenticated domain needs operator-side verification.
    if uri.hostname not in ("localhost", "127.0.0.1", "::1"):
        print("Домен/приватная сеть: проверьте HTTPS и доверие с клиентского устройства.")
        return
    verified = False
    for _ in range(20):
        root = docker.compose(["exec", "-T", "https", "cat", "/data/caddy/pki/authorities/local/root.crt"], timeout=10)
        if not root.returncode:
            try:
                tls = ssl.create_default_context(cadata=root.stdout)
                if healthy(tls):
                    verified = True
                    break
            except (ssl.SSLError, ValueError):
                pass
        time.sleep(1)
    if not verified:
        raise LaunchError("HTTPS edge запущен, но проверка сертификата/healthz не прошла; HTTP-порт renderer закрыт.")
    print("HTTPS: цепочка сертификатов и выбранный renderer подтверждены.")
    if open_browser:
        # Never disable validation, and don't open a browser that has not
        # yet trusted this installation's root.
        if not healthy():
            print("После доверия публичному корневому CA откройте Studio вручную.")
            return
        try:
            webbrowser.open(url)
        except webbrowser.Error:
            print("Откройте Studio вручную по этому адресу.")


def strict_from_config(config: dict, mode: str, require_gpu: bool) -> bool:
    raw = str(compose_environment(config).get("MAP_REQUIRE_HARDWARE_GPU", "0"))
    if raw not in ("0", "1"):
        raise LaunchError("MAP_REQUIRE_HARDWARE_GPU должен быть 0 или 1.")
    if mode == "cpu" and require_gpu:
        raise LaunchError("--mode cpu несовместим с --require-gpu.")
    # Explicit CPU mode is a deliberate user choice; auto respects an
    # already-configured strict requirement rather than silently overriding it.
    return mode not in ("auto", "cpu") or require_gpu or (mode == "auto" and raw == "1")


def selection_from_config(config: dict, mode: str, require_gpu: bool) -> tuple[str, bool, str]:
    env = compose_environment(config)
    strict = strict_from_config(config, mode, require_gpu)
    if mode == "cpu":
        return "cpu", False, "auto"
    renderer = str(env.get("MAP_RENDERER", "auto"))
    vendor = str(env.get("MAP_GPU_VENDOR", "any"))
    backend = str(env.get("MAP_GPU_BACKEND", "auto"))
    if renderer not in ("auto", "cpu", "gpu", "cuda"):
        raise LaunchError("MAP_RENDERER должен быть auto, cpu, gpu или cuda.")
    if vendor not in ("any", *VENDORS):
        raise LaunchError("MAP_GPU_VENDOR должен быть any, nvidia, amd или intel.")
    if backend not in ("auto", "vulkan", "gl"):
        raise LaunchError("MAP_GPU_BACKEND должен быть auto, vulkan или gl.")
    if mode == "auto":
        if renderer == "cuda":
            mode, strict = "cuda", True
        if renderer == "cpu":
            if strict:
                raise LaunchError("MAP_RENDERER=cpu несовместим со строгим GPU. Выберите GPU явно либо отключите требование сами.")
            return "cpu", False, "auto"
        # MAP_RENDERER=gpu has always failed instead of falling back to CPU.
        strict = strict or renderer == "gpu"
        if vendor != "any" and mode != "cuda":
            mode = vendor
    if mode == "wgpu":
        return "auto", True, backend
    # Explicit WSLg is an intentional request for GL; other explicit GPU
    # modes override vendor/renderer, not an already configured backend.
    return mode, strict, "gl" if mode == "wslg-gl" else backend


def daemon_facts(docker: Docker) -> tuple[bool, bool]:
    result = docker.cli(["info", "--format", "{{json .}}"], timeout=30)
    if result.returncode:
        raise LaunchError("Docker daemon недоступен. Запустите Docker Desktop/Engine.")
    try:
        info = json.loads(result.stdout)
    except ValueError as e:
        raise LaunchError("Не удалось прочитать состояние Docker daemon.") from e
    if not isinstance(info, dict) or str(info.get("OSType", "")).lower() != "linux":
        raise LaunchError("Нужны Linux-контейнеры Docker, не Windows containers.")
    kernel = str(info.get("KernelVersion", "")).lower()
    os_name = str(info.get("OperatingSystem", "")).lower()
    client_wsl = platform.system() == "Linux" and "microsoft" in platform.release().lower()
    wsl = "microsoft" in kernel or "wsl" in kernel or (
        "docker desktop" in os_name and (platform.system() == "Windows" or client_wsl))
    # Client-side /dev paths are only evidence for a local Unix daemon.
    # An ssh/tcp remote daemon has its own files and devices.
    context = docker.cli(["context", "inspect", "--format",
                          '{{(index .Endpoints "docker").Host}}'], timeout=20)
    local_paths = platform.system() == "Linux" and context.returncode == 0 and (
        context.stdout.strip().startswith("unix://")) and not os.environ.get("DOCKER_HOST", "").startswith(("tcp://", "ssh://"))
    return wsl, local_paths


def enumerate_drm(local_paths: bool, explicit_node: str | None, explicit_gid: int | None):
    if explicit_node:
        if not DRM_NODE.fullmatch(explicit_node):
            raise LaunchError("--drm-device должен быть /dev/dri/renderD<number>.")
        nodes = [Path(explicit_node)]
    elif local_paths:
        nodes = sorted(Path("/dev/dri").glob("renderD*"))
    else:
        return []
    found = []
    for path in nodes:
        if not DRM_NODE.fullmatch(str(path)):
            continue
        gid = explicit_gid if explicit_node else None
        vendor = None
        if local_paths:
            try:
                actual = path.stat()
                if not stat.S_ISCHR(actual.st_mode):
                    if explicit_node:
                        raise LaunchError("Указанный DRM путь не является символьным устройством.")
                    continue
                gid = actual.st_gid if gid is None else gid
            except FileNotFoundError:
                if not explicit_node:
                    continue
                if gid is None:
                    raise LaunchError("DRM устройство не найдено; укажите корректный путь и GID.")
            try:
                vendor = PCI_TO_VENDOR.get((Path("/sys/class/drm") / path.name / "device/vendor").read_text().strip().lower())
            except OSError:
                pass
        if gid is None:
            raise LaunchError("Для DRM пути удалённого Docker daemon укажите --render-gid.")
        if not 0 <= gid <= 2**31 - 1:
            raise LaunchError("Некорректный числовой GID render node.")
        found.append((str(path), gid, vendor))
    return found


def wslg_present(wsl: bool, local_paths: bool) -> bool:
    if not wsl or not local_paths:
        return False
    try:
        return (stat.S_ISCHR(Path("/dev/dxg").stat().st_mode)
                and Path("/usr/lib/wsl/lib").is_dir()
                and Path("/mnt/wslg/.X11-unix").is_dir())
    except OSError:
        return False


def candidates(mode: str, local_paths: bool, wsl: bool, allow_wslg: bool,
               drm_device: str | None = None, render_gid: int | None = None,
               drm_nodes=None, wslg_ready: bool | None = None, backend: str = "auto") -> list[Candidate]:
    if mode == "cpu":
        return []
    if mode == "cuda":
        return [Candidate("renderer-cuda", "NVIDIA CUDA compute", "nvidia", backend="Cuda")]
    out = []
    if mode in ("auto", "nvidia") and drm_device is None:
        out.append(Candidate("renderer-nvidia", "NVIDIA (Vulkan/OpenGL)", "nvidia"))
    if mode != "wslg-gl":
        # Explicit node selection never silently tries a different GPU or node.
        actual_nodes = enumerate_drm(local_paths, drm_device, render_gid) if drm_nodes is None else drm_nodes
        for path, gid, detected in actual_nodes:
            wanted = None if mode == "auto" else mode
            if wanted and detected and detected != wanted:
                continue
            vendor = wanted or detected
            out.append(Candidate("renderer-drm", f"DRM {path} ({vendor or 'auto'})",
                                 vendor, {"MAP_DRM_DEVICE": path, "RENDER_GROUP_ID": str(gid),
                                          "MAP_AUTO_DRM_VENDOR": vendor or "any"}))
    if drm_device is None and backend != "vulkan" and (mode == "wslg-gl" or (mode in ("auto", "nvidia") and allow_wslg)):
        ready = wslg_present(wsl, local_paths) if wslg_ready is None else wslg_ready
        if ready:
            out.append(Candidate("renderer-wslg", "WSLg OpenGL (экспериментальный)", "nvidia", backend="Gl"))
        elif mode == "wslg-gl":
            raise LaunchError("WSLg недоступен: запустите из WSL2 Linux shell с локальным Docker daemon, /dev/dxg и WSLg mounts.")
        else:
            print("WSLg probe пропущен: daemon/WSL mounts недоступны.", file=sys.stderr)
    expected_backend = {"auto": None, "vulkan": "Vulkan", "gl": "Gl"}[backend]
    return [replace(item, env={**item.env, "MAP_GPU_BACKEND": backend},
                    backend=expected_backend)
            if item.service != "renderer-wslg" else item for item in out]


def choose(docker: Docker, choices: list[Candidate], mode: str, strict: bool) -> Candidate:
    if mode == "cpu":
        print("Выбран CPU по явному запросу.")
        return CPU
    for item in choices:
        print("Проверка:", item.label, flush=True)
        passed, reason = docker.actual_probe(item)
        if passed:
            print("Аппаратный рендер подтверждён:", reason, flush=True)
            return item
        print("Не выбран:", reason, file=sys.stderr, flush=True)
    if strict:
        raise LaunchError("Подходящий аппаратный GPU не подтверждён; строгий запуск остановлен. Существующий renderer не менялся.")
    print("Аппаратный GPU не подтверждён. Автоматический режим явно выбирает CPU.", file=sys.stderr)
    return CPU


def active_renderers(docker: Docker, env: dict[str, str] | None = None) -> set[str]:
    result = docker.compose(["--profile", "*", "ps", "--services",
                             "--status", "running", "--status", "restarting", "--status", "paused"],
                            env, timeout=30)
    if result.returncode:
        raise LaunchError("Не удалось безопасно определить работающие сервисы проекта.")
    return set(result.stdout.splitlines()) & RENDERERS


def restore(docker: Docker, prior: set[str], selected: Candidate, new_may_exist: bool) -> None:
    # Do not recreate old containers with new settings. Stop only our newly
    # started renderer, then start the stopped existing renderer as-is.
    try:
        if new_may_exist and selected.service not in prior:
            stop = docker.compose(["--profile", "*", "stop", selected.service], selected.env,
                                  capture=False, timeout=60)
            if stop.returncode:
                print("Не удалось остановить новый renderer; проверьте docker compose ps.", file=sys.stderr)
        if prior:
            result = docker.compose(["--profile", "*", "start", *sorted(prior)], timeout=60, capture=False)
            if result.returncode:
                print("Не удалось восстановить ранее запущенный renderer; проверьте docker compose ps.", file=sys.stderr)
    except (LaunchError, subprocess.TimeoutExpired):
        print("Восстановление renderer не подтверждено; проверьте docker compose ps.", file=sys.stderr)


def manual_legacy_source(config: dict, example_dir: Path) -> dict[str, str]:
    """Translate a legacy manual host PBF to the unified Compose bind mount.

    Only explicit --import-only calls use this. A legacy OSM_PBF on normal
    startup must never be promoted to MAP_PBF_FILE: that would opt into
    selecting a region and could unexpectedly switch an existing map.
    """
    env = config.get("services", {}).get("importer", {}).get("environment", {})
    if isinstance(env, list):
        env = dict(v.split("=", 1) for v in env if isinstance(v, str) and "=" in v)
    legacy = str(env.get("RMS_LEGACY_OSM_PBF") or "").strip()
    if not legacy or env.get("MAP_PBF_FILE") or env.get("RMS_PBF_CUSTOM_DIR"):
        return {}  # preserve explicit new config and bootstrap conflict checks
    normalized = legacy.replace("\\", "/")
    if any(normalized.startswith(prefix) and "/" not in normalized[len(prefix):]
           for prefix in ("./store/vector/", "store/vector/")):
        return {}  # default directory compatibility stays with bootstrap
    if normalized.endswith("/") or "\x00" in legacy or "\n" in legacy or "\r" in legacy:
        raise LaunchError("Некорректный путь OSM_PBF.")
    # Path semantics are those of the launcher's host OS. Relative paths
    # retain the former examples Compose project-directory convention.
    # Do not dereference or open the input file: the actor-visible container
    # validates the source and rejects symlinks before explicit import.
    if os.name != "nt" and ("\\" in legacy or re.match(r"^[A-Za-z]:", legacy)):
        raise LaunchError("Укажите путь OSM_PBF в формате текущей ОС либо MAP_PBF_DIRECTORY/MAP_PBF_FILE.")
    path = Path(legacy)
    if path.drive and not path.is_absolute():
        raise LaunchError("Укажите абсолютный путь OSM_PBF с диском.")
    name = path.name
    if not name.endswith(".osm.pbf") or len(name) > 240 or "/" in name or "\\" in name:
        raise LaunchError("OSM_PBF должен указывать на файл *.osm.pbf.")
    parent = os.path.abspath(example_dir / path.parent)
    return {"MAP_PBF_DIRECTORY": parent, "MAP_PBF_FILE": name, "OSM_PBF": ""}


def regional_limits(config: dict) -> tuple[bool,int]:
    env=config.get("services",{}).get("importer",{}).get("environment",{})
    if isinstance(env,list):env=dict(v.split("=",1) for v in env if isinstance(v,str) and "=" in v)
    cap=int(env.get("OSM_MAX_PBF_GIB","2"))
    seconds=int(env.get("OSM_JOB_TIMEOUT_SECS","10800"))
    node_mode=env.get("OSM_NODE_STORE","auto")
    if not 1<=cap<=512 or not 60<=seconds<=604800 or node_mode not in ("auto","postgres","flat"):
        raise LaunchError("Некорректные лимиты большого PBF (проверьте OSM_MAX_PBF_GIB, OSM_JOB_TIMEOUT_SECS, OSM_NODE_STORE).")
    return cap>2 or node_mode=="flat",seconds


def postgres_free_bytes(docker: Docker) -> int:
    # Query only the filesystem capacity from the already-running database
    # container. No DB file reads, Docker socket mount or user-supplied shell.
    result=docker.compose(["exec","-T","db","df","-Pk","/var/lib/postgresql/data"],timeout=30)
    lines=result.stdout.strip().splitlines()
    fields=lines[-1].split() if len(lines)==2 else []
    if result.returncode or len(fields)<6 or not fields[3].isdigit():
        raise LaunchError("Не удалось измерить свободное место тома PostGIS; большой импорт не начат.")
    available=int(fields[3])*1024
    if not 0<available<10**18:
        raise LaunchError("Некорректная ёмкость тома PostGIS.")
    return available


def import_region(server: Docker, importer: Docker, large_import: bool=False, import_seconds: int=10800, fresh_only: bool=False) -> None:
    # Separate explicit lifecycle. Never stop or replace a running renderer
    # implicitly; its active generation might be retired on successful import.
    if active_renderers(server):
        raise LaunchError("Перед импортом остановите renderer: --example --stop.")
    db=importer.compose(["up","-d","--wait","--wait-timeout","120","db"],capture=False,timeout=150)
    if db.returncode:
        raise LaunchError("PostGIS не прошёл healthcheck.")
    name="map-region-import-"+uuid.uuid4().hex[:12]
    args=["run","--rm","--no-deps","-T","--name",name]
    # Fresh setup may repair a pre-existing identical DB state, but it never
    # passes a caller's replace policy through automatically.
    if fresh_only:args+=["-e","IMPORT_MODE=auto"]
    if large_import:
        available=postgres_free_bytes(importer)
        print("Свободно в томе PostGIS:",available,"байт (предварительная проверка, не квота).",flush=True)
        args+=["-e","MAP_PG_FREE_BYTES="+str(available)]
    try:
        imported=importer.compose(args+["importer"]+([] if fresh_only else ["manual"]),capture=False,timeout=import_seconds+300)
    except subprocess.TimeoutExpired:
        # Stop only the uniquely named one-off that this invocation created.
        importer.cli(["stop","--time","30",name],timeout=45)
        raise
    if imported.returncode:
        raise LaunchError("Импорт региона не завершён; предыдущая карта сохранена.")
    print("Импорт завершён. PostGIS оставлен запущенным."+ ("" if fresh_only else " Запустите сервер отдельно (--example)."))


def fresh_region_required(resolved: dict) -> bool:
    """Fresh-only explicit setup: never treat an unreadable or damaged store as empty."""
    mounts=resolved.get("services",{}).get("renderer",{}).get("volumes",[])
    source=next((v.get("source") for v in mounts if isinstance(v,dict) and v.get("type")=="bind" and v.get("target")=="/generations"),None)
    if not isinstance(source,str) or not source:raise LaunchError("Не подтверждён локальный каталог поколений; автоматический импорт не начат.")
    root=Path(source)
    if root.is_symlink() or not root.is_dir():raise LaunchError("Каталог поколений отсутствует или недоступен; автоматический импорт не начат.")
    pointer=root/"active"
    if pointer.exists() or pointer.is_symlink():
        if pointer.is_symlink() or not pointer.is_file() or pointer.stat().st_size>32:raise LaunchError("Некорректный active pointer; прежние данные не изменены.")
        generation=pointer.read_text(encoding="ascii").strip()
        if not re.fullmatch(r"[a-f0-9]{16}",generation) or (root/generation).is_symlink() or not (root/generation).is_dir():raise LaunchError("Поколение active не подтверждено; прежние данные не изменены.")
        return False
    if any(v.name!='.gitkeep' and not (v.name=='.dem-cache' and v.is_dir() and not v.is_symlink()) for v in root.iterdir()):raise LaunchError("Каталог поколений не пуст, но active отсутствует; используйте явный --import-only после проверки.")
    return True


def verify_fresh_default(docker:Docker,selected:Candidate)->None:
    result=docker.compose(["exec","-T",selected.service,"curl","-fsS","http://127.0.0.1:8080/api/projects"],selected.env,timeout=30)
    try:summary=json.loads(result.stdout)
    except (ValueError,TypeError):raise LaunchError("Не подтверждена готовая карта Tegola; проверьте журнал renderer.") from None
    if result.returncode or not isinstance(summary,dict) or summary.get("default_project")!="example-tegola-base" or not any(p.get("id")=="example-tegola-base" for p in summary.get("projects",[]) if isinstance(p,dict)):
        raise LaunchError("Импорт сохранён, но карта Tegola не прошла проверку готовности; проверьте журнал renderer. Данные не удалены.")
    print("Готова базовая карта Tegola: проверены поколение источника, PBF и PNG.")


def launch(docker: Docker, selected: Candidate, wait_seconds: int = 300, restart_for_selection: bool=False) -> None:
    prior = active_renderers(docker, selected.env)
    # An explicit Store region selection changes the immutable generation
    # after staging. Stop the old renderer even if the device profile is the
    # same; it otherwise holds the old MAP_CONFIG/source provenance.
    obsolete = prior if restart_for_selection else prior - {selected.service}
    if obsolete:
        print("Переключение региона; останавливается только:" if restart_for_selection else "Переключение рендера; останавливается только:", ", ".join(sorted(obsolete)), flush=True)
        try:
            result = docker.compose(["--profile", "*", "stop", *sorted(obsolete)],
                                    selected.env, capture=False, timeout=60)
            if result.returncode or (restart_for_selection and active_renderers(docker,selected.env)):
                raise LaunchError("Не удалось остановить прежний renderer; новый не запущен.")
        except (LaunchError, subprocess.TimeoutExpired):
            restore(docker, prior, selected, new_may_exist=False)
            raise
    try:
        # The unified regional Compose owns its one-shot fresh/validated
        # importer dependency; the launcher never invokes a separate import.
        result = docker.compose(["up", "-d", "--no-build", "--wait", "--wait-timeout", str(wait_seconds), selected.service],
                                selected.env, capture=False, timeout=wait_seconds+60)
        if result.returncode:
            raise LaunchError("Запуск выбранного renderer не прошёл healthcheck.")
        if active_renderers(docker, selected.env) != {selected.service}:
            raise LaunchError("В проекте не подтверждён единственный активный renderer.")
    except (LaunchError, subprocess.TimeoutExpired):
        restore(docker, prior, selected, new_may_exist=True)
        raise
    print("Готово: запущен", selected.service, "(база данных и volumes не удалялись).")


def stop_renderers(docker: Docker) -> None:
    active = active_renderers(docker)
    if active:
        result = docker.compose(["--profile", "*", "stop", *sorted(active)], capture=False, timeout=60)
        if result.returncode or active_renderers(docker):
            raise LaunchError("Не все renderer остановлены; проверьте docker compose ps.")
    print("Renderer остановлен; PostGIS и volumes не затронуты.")


def store_selection_id(path: str | None, encoded: str | None) -> str:
    """The UI uses an opaque shell-safe token; the CLI also accepts plain Store paths."""
    if path is not None:
        if not path.startswith("store:") or len(path.encode("utf-8"))>1030:
            raise LaunchError("Нужен путь из Store вида store:data/region.osm.pbf.")
        encoded=base64.urlsafe_b64encode(path.encode("utf-8")).decode().rstrip("=")
    if encoded is None:return ""
    if not re.fullmatch(r"[A-Za-z0-9_-]{1,1384}",encoded):
        raise LaunchError("Некорректный идентификатор PBF из Store.")
    return encoded


def preflight_store_selection(docker:Docker) -> None:
    """Read only the selected source header using the actual importer image.

    No service dependencies, no changed database, no renderer shutdown.
    The one-shot startup dependency performs the actual import after this.
    """
    result=docker.compose(["run","--rm","--no-deps","-T","importer","check-store"],capture=False,timeout=90)
    if result.returncode:
        raise LaunchError("PBF из Store не прошёл проверку; renderer не остановлен, прежний регион сохранён.")


def main(argv: list[str] | None = None) -> int:
    argv = list(sys.argv[1:] if argv is None else argv)
    if argv == ["--menu"]:
        try:
            argv = guided_arguments()
        except (LaunchError, EOFError, KeyboardInterrupt) as e:
            print("Запуск отменён:", e, file=sys.stderr)
            return 2
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--https", action="store_true", help="опциональный HTTPS edge (локальная CA по умолчанию)")
    p.add_argument("--example", action="store_true", help="единый региональный Compose (новый регион готовится только при пустом store)")
    p.add_argument("--import-only", action="store_true", help="явный импорт региона без запуска renderer; требует --example")
    store_pick=p.add_mutually_exclusive_group()
    store_pick.add_argument("--pbf-store", metavar="STORE_PATH", help="выбрать общий PBF и запустить регион через тот же Compose, сохранив прежний")
    store_pick.add_argument("--pbf-store-id", metavar="ID", help="безопасный идентификатор выбранного в Studio PBF из Store")
    p.add_argument("--setup", action="store_true", help="совместимый режим первого запуска того же регионального Compose")
    p.add_argument("--mode", choices=["auto", "cpu", "wgpu", "nvidia", "amd", "intel", "wslg-gl", "cuda"], default="auto")
    p.add_argument("--require-gpu", action="store_true", help="запрет CPU fallback в auto")
    p.add_argument("--allow-wslg", action="store_true", help="разрешить экспериментальный WSLg probe с X11 socket")
    p.add_argument("--drm-device", help="явный render node daemon (вместо локального поиска)")
    p.add_argument("--render-gid", type=int, help="явный GID устройства, в частности удалённого daemon")
    p.add_argument("--probe-only", action="store_true", help="проверить GPU без запуска/остановки renderer")
    p.add_argument("--stop", action="store_true", help="остановить только renderer этого проекта, не базу данных")
    build = p.add_mutually_exclusive_group()
    build.add_argument("--skip-build", "--no-build", dest="skip_build", action="store_true", help="только существующий локальный образ, без сборки")
    build.add_argument("--build", action="store_true", help="явно обновить образ выбранного режима")
    build.add_argument("--release", metavar="vX.Y.Z", help="загрузить проверенный версионный образ GHCR без локальной сборки")
    p.add_argument("--open", action="store_true", help="открыть Studio после проверки готовности")
    p.add_argument("--menu", action="store_true", help="интерактивное меню (без других аргументов)")
    p.add_argument("--project-name", help="явное имя существующего Compose проекта")
    args = p.parse_args(argv)
    if args.menu:
        p.error("--menu используется без других аргументов")
    if (args.pbf_store is not None or args.pbf_store_id is not None) and (not args.example or args.import_only or args.stop or args.probe_only or args.setup):
        p.error("Выбор PBF из Store требует --example и обычного запуска renderer.")
    if args.setup and (not args.example or args.import_only or args.stop or args.probe_only):p.error("--setup требует --example и не совмещается с --import-only, --stop или --probe-only")
    if args.import_only and (args.https or not args.example or args.stop or args.probe_only or args.require_gpu or args.mode != "auto" or args.drm_device or args.allow_wslg):
        p.error("--import-only требует --example и не совмещается с выбором/диагностикой renderer")
    if args.stop and (args.probe_only or args.require_gpu or args.mode != "auto" or args.drm_device or args.allow_wslg or args.release):
        p.error("--stop не совмещается с выбором/диагностикой GPU")
    if args.project_name and not re.fullmatch(r"[a-z0-9][a-z0-9_-]*", args.project_name):
        p.error("некорректное Compose project name")
    if args.render_gid is not None and not args.drm_device:
        p.error("--render-gid требует --drm-device")
    if args.drm_device and args.mode in ("cpu", "wslg-gl", "cuda"):
        p.error("--drm-device несовместим с выбранным режимом")
    root = Path(__file__).resolve().parents[1]
    file = root / ("examples/compose.yml" if args.example else "compose.yml")
    docker = Docker(file, args.project_name)
    if args.https:
        docker.enable_https()
    try:
        selection=store_selection_id(args.pbf_store,args.pbf_store_id)
        if selection:
            # Never reinterpret a user Store token as a host bind mount.
            # Explicit old source selectors are overridden for this run only.
            docker.source_env.update({"MAP_PBF_STORE_ID":selection,"MAP_PBF_FILE":"","MAP_PBF_DIRECTORY":"","OSM_PBF":""})
        if args.release:
            docker.release_env=release_environment(args.release)
        if args.import_only:
            importer = docker  # explicit manual import through the same Compose
            config = importer.compose(["config", "--format", "json"], timeout=30)
            if config.returncode:
                raise LaunchError("Compose config импортёра не прошёл проверку.")
            resolved_import=json.loads(config.stdout)
            legacy_source=manual_legacy_source(resolved_import,file.parent)
            if legacy_source:
                importer.source_env.update(legacy_source)
                # Revalidate the exact mapped Compose configuration before
                # any DB startup, image build, or import action.
                mapped=importer.compose(["config","--format","json"],timeout=30)
                if mapped.returncode:
                    raise LaunchError("Compose config для OSM_PBF не прошёл проверку.")
                resolved_import=json.loads(mapped.stdout)
            large_import, import_seconds = regional_limits(resolved_import)
            if args.release:
                # Refuse before a potentially large pull when a renderer is
                # active; import still rechecks the lifecycle before DB work.
                if active_renderers(docker):
                    raise LaunchError("Перед импортом остановите renderer: --example --stop.")
                name=resolved_import.get("services",{}).get("importer",{}).get("image")
                pull_release_image(importer,name,"importer",args.release)
            elif not args.skip_build and importer.compose(["build", "importer"],capture=False).returncode:
                raise LaunchError("Сборка Docker образа импортёра не прошла.")
            import_region(docker, importer, large_import, import_seconds)
            return 0
        wsl, local_paths = daemon_facts(docker)
        if args.stop:
            if args.https:
                stopped = docker.compose(["stop", "https"], capture=False, timeout=60)
                if stopped.returncode:
                    raise LaunchError("HTTPS edge не остановлен.")
            stop_renderers(docker)
            return 0
        config = docker.compose(["--profile", "*", "config", "--format", "json"], timeout=30)
        if config.returncode:
            raise LaunchError("Compose config не прошёл проверку.")
        resolved=json.loads(config.stdout)
        setup_fresh=False
        # This host check is only an optional first-run UI assertion. The
        # container bootstrap, not the host filesystem, authorizes import.
        if args.setup and local_paths:
            try:setup_fresh=fresh_region_required(resolved)
            except LaunchError:pass
        if args.https:
            https_url(resolved)
        mode, strict, backend = selection_from_config(resolved, args.mode, args.require_gpu)
        if mode in ("cpu", "cuda") and args.drm_device:
            raise LaunchError("Профиль CPU несовместим с --drm-device; выберите GPU явно.")
        strict = strict or bool(args.drm_device)
        choices = candidates(mode, local_paths, wsl, args.allow_wslg, args.drm_device, args.render_gid, backend=backend)
        names = renderer_images(resolved)
        prepared = choices[0].service if choices else CPU.service
        if choices or not strict:
            if args.release:pull_release_image(docker,names[image_family(prepared)],image_family(prepared),args.release)
            else:ensure_image(docker, names, prepared, args.skip_build, args.build)
        selected = choose(docker, choices, mode, strict)
        if image_family(selected.service) != image_family(prepared):
            # Auto fallback may need a missing CPU tag; do not overwrite an
            # existing CPU image or compile the same standard binary twice.
            if args.release:pull_release_image(docker,names[image_family(selected.service)],image_family(selected.service),args.release)
            else:ensure_image(docker, names, selected.service, args.skip_build)
        if args.probe_only:
            print("Только диагностика. Сервис не запускался и не останавливался:", selected.service)
            return 0
        if args.example:
            # Prepare the importer image for --no-build up. No host downloader,
            # separate compose file or importer run: dependency bootstrap
            # validates existing state before opening the input PBF.
            importer_name=resolved.get("services",{}).get("importer",{}).get("image")
            if not isinstance(importer_name,str) or not importer_name or any(c.isspace() for c in importer_name):
                raise LaunchError("Compose не содержит корректного образа importer.")
            if args.release:pull_release_image(docker,importer_name,"importer",args.release)
            elif args.build or local_image_id(docker,importer_name) is None:
                if args.skip_build:raise LaunchError("Локальный образ importer отсутствует; запустите без --no-build.")
                if docker.compose(["build","importer"],capture=False).returncode:
                    raise LaunchError("Сборка Docker образа импортёра не прошла.")
            if selection:
                preflight_store_selection(docker)
            large_import,import_seconds=regional_limits(resolved)
            if large_import:
                # Preserve the explicit large-source disk preflight; startup
                # still has one importer dependency, never a separate import.
                db=docker.compose(["up","-d","--wait","--wait-timeout","120","db"],capture=False,timeout=150)
                if db.returncode:raise LaunchError("PostGIS не прошёл healthcheck.")
                available=postgres_free_bytes(docker)
                selected=replace(selected,env={**selected.env,"MAP_PG_FREE_BYTES":str(available)})
            if selection:
                launch(docker,selected,wait_seconds=import_seconds+1200,restart_for_selection=True)
            else:
                launch(docker,selected,wait_seconds=import_seconds+1200)
        else:
            launch(docker,selected)
        if setup_fresh and resolved.get("services",{}).get(selected.service,{}).get("environment",{}).get("MAP_TEGOLA_EXAMPLE_BOOTSTRAP")=="1":verify_fresh_default(docker,selected)
        if args.https:
            launch_https(docker, resolved, selected, args.open)
        else:
            if args.open:
                open_ready_ui(docker, resolved, selected)
            print("Адрес настроен в Compose (региональный пример по умолчанию :8082, основной :8080).")
        return 0
    except (LaunchError, ReleaseError, ValueError, OSError, subprocess.TimeoutExpired) as e:
        print("Ошибка запуска:", e, file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
