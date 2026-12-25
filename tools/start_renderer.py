#!/usr/bin/env python3
"""Build once, probe actual Docker GPU exposure, and start one renderer service.

Compose cannot use a container-discovered device to retroactively grant
it access. The launcher selects an explicit profile target after an actual
strict WGPU pipeline probe. CPU is only an explicit mode/auto fallback.
"""
from __future__ import annotations

import argparse
from dataclasses import dataclass, field, replace
import json
import os
from pathlib import Path
import platform
import re
import stat
import subprocess
import sys
import uuid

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
        self.prefix = ["docker", "compose", "-f", str(self.file)]
        # Load the public regional defaults first and optional ignored
        # operator overrides second, without printing either file.
        local = self.file.parent / ".env.local"
        if local.is_file():
            defaults = self.file.parent / ".env"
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
                    for f in (self.file.parent/".env",local)
                )
                if not explicitly_set:
                    self.host_ids[name]=str(value)
        if project:
            self.prefix += ["--project-name", project]

    def _run(self, argv: list[str], env: dict[str, str] | None = None,
             capture: bool = True, timeout: int | None = None) -> subprocess.CompletedProcess:
        try:
            return subprocess.run(argv, cwd=self.file.parent, env={**self.host_ids, **os.environ, **(env or {})},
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


def import_region(server: Docker, importer: Docker, large_import: bool=False, import_seconds: int=10800) -> None:
    # Separate explicit lifecycle. Never stop or replace a running renderer
    # implicitly; its active generation might be retired on successful import.
    if active_renderers(server):
        raise LaunchError("Перед импортом остановите renderer: --example --stop.")
    db=importer.compose(["up","-d","--wait","--wait-timeout","120","db"],capture=False,timeout=150)
    if db.returncode:
        raise LaunchError("PostGIS не прошёл healthcheck.")
    name="map-region-import-"+uuid.uuid4().hex[:12]
    args=["run","--rm","--no-deps","-T","--name",name]
    if large_import:
        available=postgres_free_bytes(importer)
        print("Свободно в томе PostGIS:",available,"байт (предварительная проверка, не квота).",flush=True)
        args+=["-e","MAP_PG_FREE_BYTES="+str(available)]
    try:
        imported=importer.compose(args+["importer"],capture=False,timeout=import_seconds+300)
    except subprocess.TimeoutExpired:
        # Stop only the uniquely named one-off that this invocation created.
        importer.cli(["stop","--time","30",name],timeout=45)
        raise
    if imported.returncode:
        raise LaunchError("Импорт региона не завершён; предыдущая карта сохранена.")
    print("Импорт завершён. PostGIS оставлен запущенным. Запустите сервер отдельно (--example).")


def launch(docker: Docker, selected: Candidate) -> None:
    prior = active_renderers(docker, selected.env)
    obsolete = prior - {selected.service}
    if obsolete:
        print("Переключение рендера; останавливается только:", ", ".join(sorted(obsolete)), flush=True)
        try:
            result = docker.compose(["--profile", "*", "stop", *sorted(obsolete)],
                                    selected.env, capture=False, timeout=60)
            if result.returncode:
                raise LaunchError("Не удалось остановить прежний renderer; новый не запущен.")
        except (LaunchError, subprocess.TimeoutExpired):
            restore(docker, prior, selected, new_may_exist=False)
            raise
    try:
        # Both server Compose files contain only rendering dependencies; the
        # regional DB service is shared and the importer is never invoked here.
        result = docker.compose(["up", "-d", "--no-build", "--wait", "--wait-timeout", "300", selected.service],
                                selected.env, capture=False, timeout=360)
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


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--example", action="store_true", help="запуск сервера регионального примера (без импорта)")
    p.add_argument("--import-only", action="store_true", help="явный импорт региона без запуска renderer; требует --example")
    p.add_argument("--mode", choices=["auto", "cpu", "nvidia", "amd", "intel", "wslg-gl", "cuda"], default="auto")
    p.add_argument("--require-gpu", action="store_true", help="запрет CPU fallback в auto")
    p.add_argument("--allow-wslg", action="store_true", help="разрешить экспериментальный WSLg probe с X11 socket")
    p.add_argument("--drm-device", help="явный render node daemon (вместо локального поиска)")
    p.add_argument("--render-gid", type=int, help="явный GID устройства, в частности удалённого daemon")
    p.add_argument("--probe-only", action="store_true", help="проверить GPU без запуска/остановки renderer")
    p.add_argument("--stop", action="store_true", help="остановить только renderer этого проекта, не базу данных")
    p.add_argument("--skip-build", action="store_true", help="использовать ранее собранный образ")
    p.add_argument("--project-name", help="явное имя существующего Compose проекта")
    args = p.parse_args(argv)
    if args.import_only and (not args.example or args.stop or args.probe_only or args.require_gpu or args.mode != "auto" or args.drm_device or args.allow_wslg):
        p.error("--import-only требует --example и не совмещается с выбором/диагностикой renderer")
    if args.stop and (args.probe_only or args.require_gpu or args.mode != "auto" or args.drm_device or args.allow_wslg):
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
    try:
        if args.import_only:
            importer = Docker(root / "examples/compose.import.yml", args.project_name)
            config = importer.compose(["config", "--format", "json"], timeout=30)
            if config.returncode:
                raise LaunchError("Compose config импортёра не прошёл проверку.")
            large_import, import_seconds = regional_limits(json.loads(config.stdout))
            if not args.skip_build and importer.compose(["build", "importer"],capture=False).returncode:
                raise LaunchError("Сборка Docker образа импортёра не прошла.")
            import_region(docker, importer, large_import, import_seconds)
            return 0
        wsl, local_paths = daemon_facts(docker)
        if args.stop:
            stop_renderers(docker)
            return 0
        config = docker.compose(["config", "--format", "json"], timeout=30)
        if config.returncode:
            raise LaunchError("Compose config не прошёл проверку.")
        resolved=json.loads(config.stdout)
        mode, strict, backend = selection_from_config(resolved, args.mode, args.require_gpu)
        if mode in ("cpu", "cuda") and args.drm_device:
            raise LaunchError("Профиль CPU несовместим с --drm-device; выберите GPU явно.")
        strict = strict or bool(args.drm_device)
        choices = candidates(mode, local_paths, wsl, args.allow_wslg, args.drm_device, args.render_gid, backend=backend)
        if not args.skip_build:
            services = ["renderer-cuda" if mode == "cuda" else "renderer"]
            print("Сборка образа(ов) один раз:", ", ".join(services), flush=True)
            if docker.compose(["build", *services], capture=False).returncode:
                raise LaunchError("Сборка Docker образа не прошла.")
        selected = choose(docker, choices, mode, strict)
        if args.probe_only:
            print("Только диагностика. Сервис не запускался и не останавливался:", selected.service)
            return 0
        launch(docker, selected)
        print("Адрес настроен в Compose (региональный пример по умолчанию :8082, основной :8080).")
        return 0
    except (LaunchError, ValueError, OSError, subprocess.TimeoutExpired) as e:
        print("Ошибка запуска:", e, file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
