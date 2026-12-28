"""HTTP client for the Studio server API; no hidden retries or DB credentials."""
from __future__ import annotations

import copy
from dataclasses import dataclass
import json
import http.client
import math
import re
import urllib.error
import urllib.parse
import urllib.request
from typing import Any, Literal, Mapping, Sequence, TypedDict

JsonObject = dict[str, Any]
Renderer = Literal["auto", "cpu", "gpu"]
BlendMode = Literal["normal", "multiply", "screen", "overlay", "soft-light", "darken", "lighten", "color-dodge", "color-burn", "hard-light", "difference", "exclusion", "hue", "saturation", "color", "luminosity"]
_BLEND_MODES = frozenset(('normal', 'multiply', 'screen', 'overlay', 'soft-light', 'darken', 'lighten', 'color-dodge', 'color-burn', 'hard-light', 'difference', 'exclusion', 'hue', 'saturation', 'color', 'luminosity'))
_ID = re.compile(r"[A-Za-z0-9._-]{1,80}\Z")
_REVISION = re.compile(r"[1-9][0-9]{0,19}-[a-f0-9]{64}\Z")
_PNG = b"\x89PNG\r\n\x1a\n"


class PreviewLayer(TypedDict, total=False):
    id: str
    opacity: float
    blend_mode: BlendMode
    style: JsonObject


class TransportError(RuntimeError):
    """Network, protocol, invalid response or response size failure."""


class ApiError(RuntimeError):
    """A redacted HTTP failure. Stable error fields are available to callers."""
    def __init__(self, status: int, payload: Mapping[str, Any], request_id: str | None):
        self.status = status
        self.code = payload.get("code")
        self.request_id = request_id
        self.stage = payload.get("stage")
        self.layer_id = payload.get("layer_id")
        self.retryable = payload.get("retryable") is True
        self.details = dict(payload)
        # Never include arbitrary server bodies in exception text/logs.
        super().__init__(f"RustMap Studio HTTP {status}")


@dataclass(frozen=True)
class Tile:
    z: int
    x: int
    y: int
    def __post_init__(self) -> None:
        if any(type(n) is not int for n in (self.z, self.x, self.y)) or not (
            0 <= self.z <= 22 and 0 <= self.x < (1 << self.z) and 0 <= self.y < (1 << self.z)
        ):
            raise ValueError("Invalid XYZ tile")
    def path(self) -> str:
        return f"{self.z}/{self.x}/{self.y}.png"


@dataclass(frozen=True)
class RenderResult:
    data: bytes
    content_type: str
    cache: str | None
    partial: bool
    diagnostic_id: str | None
    request_id: str | None


@dataclass(frozen=True)
class Project:
    id: str
    active: JsonObject
    revision: str | None
    @classmethod
    def from_json(cls, value: JsonObject) -> Project:
        if not isinstance(value,dict) or not isinstance(value.get("id"),str) or not isinstance(value.get("active"),dict):
            raise TransportError("Invalid project response")
        revision=value.get("revision")
        if revision is not None and (not isinstance(revision,str) or not _REVISION.fullmatch(revision)):
            raise TransportError("Invalid project revision")
        return cls(value["id"],value["active"],revision)


class _NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


def _id(value: str) -> str:
    if not isinstance(value,str) or not _ID.fullmatch(value) or value in {".",".."}:
        raise ValueError("Invalid Studio identifier")
    return value


def _renderer(value: Renderer) -> str:
    if value not in ("auto","cpu","gpu"):
        raise ValueError("Renderer must be auto, cpu or gpu")
    return value


class StudioClient:
    """Synchronous bounded client. HTTPS is recommended for non-local servers.
    Optional Authorization value is supplied by the caller, never persisted.
    Redirects are rejected to prevent forwarding credentials to another origin.
    """
    def __init__(self, base_url: str = "http://127.0.0.1:8080", *,
                 timeout: float = 65.0, max_response_bytes: int = 64*1024*1024,
                 authorization: str | None = None):
        parsed=urllib.parse.urlsplit(base_url)
        if parsed.scheme not in ("http","https") or not parsed.hostname or parsed.username or parsed.password or parsed.query or parsed.fragment:
            raise ValueError("Use an http(s) server URL without embedded credentials or query")
        if not math.isfinite(timeout) or timeout <= 0 or timeout > 600:
            raise ValueError("Invalid timeout")
        if type(max_response_bytes) is not int or not 1 <= max_response_bytes <= 512*1024*1024:
            raise ValueError("Invalid response byte limit")
        if authorization is not None and ("\r" in authorization or "\n" in authorization):
            raise ValueError("Invalid authorization header")
        self.base_url=base_url.rstrip("/")
        self.timeout=timeout
        self.max_response_bytes=max_response_bytes
        self._authorization=authorization
        self._opener=urllib.request.build_opener(_NoRedirect())

    def _request(self, method: str, path: str, *, query: Mapping[str,Any]|None=None,
                 body: JsonObject|None=None, raw: bytes|None=None,
                 revision: str|None=None) -> tuple[bytes, Mapping[str,str]]:
        if body is not None and raw is not None:
            raise ValueError("Choose JSON or raw body")
        url=self.base_url+path
        if query:
            url+="?"+urllib.parse.urlencode(query)
        headers={"Accept":"application/json, image/png, application/octet-stream, */*"}
        if self._authorization:
            headers["Authorization"]=self._authorization
        if revision is not None:
            if not _REVISION.fullmatch(revision):
                raise ValueError("Invalid expected revision")
            headers["If-Match"]='"'+revision+'"'
        data=raw
        if body is not None:
            data=json.dumps(body,ensure_ascii=False,allow_nan=False,separators=(",",":")).encode()
            headers["Content-Type"]="application/json"
        elif raw is not None:
            headers["Content-Type"]="application/octet-stream"
        request=urllib.request.Request(url,data=data,headers=headers,method=method)
        try:
            with self._opener.open(request,timeout=self.timeout) as response:
                result=response.read(self.max_response_bytes+1)
                if len(result)>self.max_response_bytes:
                    raise TransportError("Response exceeds configured byte limit")
                return result,{k.lower():v for k,v in response.headers.items()}
        except urllib.error.HTTPError as error:
            with error:
                try:
                    value=json.loads(error.read(64*1024))
                    if not isinstance(value,dict):
                        value={}
                except (ValueError,UnicodeError,OSError):
                    value={}
            raise ApiError(error.code,value,error.headers.get("X-Map-Request-Id")) from None
        except (urllib.error.URLError,TimeoutError,OSError,http.client.HTTPException):
            raise TransportError("Studio request failed") from None

    def _json(self, method: str, path: str, **kwargs: Any) -> Any:
        data,_=self._request(method,path,**kwargs)
        try:
            return json.loads(data)
        except (ValueError,UnicodeError):
            raise TransportError("Invalid Studio JSON response") from None

    def _image(self, method: str, path: str, **kwargs: Any) -> RenderResult:
        data,h=self._request(method,path,**kwargs)
        mime=h.get("content-type","").split(";",1)[0].strip().lower()
        if mime!="image/png" or not data.startswith(_PNG):
            raise TransportError("Expected PNG response")
        return RenderResult(data,mime,h.get("x-map-cache"),h.get("x-map-partial")=="true",
                            h.get("x-map-diagnostic"),h.get("x-map-request-id"))

    @staticmethod
    def _scope(project: str|None) -> str:
        if project is None: return ""
        if project=="status" or not re.fullmatch(r"[A-Za-z0-9_-]{1,80}",project):
            raise ValueError("Invalid project slug")
        return "/api/projects/"+project

    def health(self, project: str|None=None) -> JsonObject:
        return self._json("GET",self._scope(project)+"/healthz")

    def projects(self) -> JsonObject:
        return self._json("GET","/api/projects")

    def project(self, project: str) -> Project:
        return Project.from_json(self._json("GET",self._scope(project)))

    def create_project(self, project: str, title: str, *, clone_configured: bool=False,
                       preset: str|None=None) -> Project:
        body: JsonObject={"title":title,"clone_configured":clone_configured}
        if preset is not None: body["preset"]=preset
        return Project.from_json(self._json("POST",self._scope(project),body=body))

    def save_project(self, project: str, active: JsonObject, *, expected_revision: str) -> Project:
        """Atomically activate an entire draft using the server revision fence."""
        if not isinstance(expected_revision,str) or not _REVISION.fullmatch(expected_revision):
            raise ValueError("A valid expected revision is required")
        return Project.from_json(self._json("PUT",self._scope(project),body=active,revision=expected_revision))

    def set_layer_style(self, project: str, layer: str, patch: JsonObject) -> Project:
        """Update only a layer's style, preserving source/group/other fields.
        Linked library styles require editing their shared definition explicitly.
        No retry after a competing project's update.
        """
        snapshot=self.project(project)
        if snapshot.revision is None:
            raise TransportError("Project revision history is unavailable")
        active=copy.deepcopy(snapshot.active)
        def walk(nodes):
            for node in nodes:
                if node.get("kind")=="layer" and node.get("id")==_id(layer): return node
                if node.get("kind")=="group":
                    found=walk(node.get("children",[]))
                    if found is not None: return found
            return None
        selected=walk(active.get("nodes",[]))
        if selected is None: raise ValueError("Unknown layer")
        if selected.get("style_ref") is not None: raise ValueError("Edit linked style library explicitly")
        selected["style"]={**selected.get("style",{}),**copy.deepcopy(patch)}
        return self.save_project(project,active,expected_revision=snapshot.revision)

    def layers(self, project: str|None=None) -> list[JsonObject]:
        return self._json("GET",self._scope(project)+"/layers")

    def sources(self, project: str) -> JsonObject:
        return self._json("GET",self._scope(project)+"/sources")

    def available_sources(self, project: str) -> JsonObject:
        return self._json("GET",self._scope(project)+"/available-sources")

    def catalog(self, project: str|None=None) -> JsonObject:
        return self.available_sources(project)["catalog"] if project is not None else self._json("GET","/api/catalog")

    def source_metadata(self, source: str, table: str, *, project: str|None=None) -> JsonObject:
        prefix="/api/catalog" if project is None else self._scope(project)+"/catalog"
        return self._json("GET",prefix+"/"+_id(source)+"/"+_id(table))

    def query_preview(self, project: str, layer: str, *, filter: JsonObject|None=None,
                      columns: Sequence[str]|None=None, limit: int=100) -> JsonObject:
        body: JsonObject={"limit":limit}
        if filter is not None: body["filter"]=filter
        if columns is not None: body["columns"]=list(columns)
        return self._json("POST",self._scope(project)+"/layers/"+_id(layer)+"/query-preview",body=body)

    def attributes(self, layer: str, *, project: str|None=None, offset: int=0, limit: int=20) -> JsonObject:
        return self._json("GET",self._scope(project)+"/layers/"+_id(layer)+"/attributes",query={"offset":offset,"limit":limit})

    def legend(self, project: str|None=None) -> list[JsonObject]:
        return self._json("GET",self._scope(project)+"/legend")

    def tilejson(self, layer: str, *, project: str|None=None) -> JsonObject:
        return self._json("GET",self._scope(project)+"/tilejson/"+_id(layer))

    def tile(self, layer: str, tile: Tile, *, project: str|None=None, renderer: Renderer="auto") -> RenderResult:
        return self._image("GET",self._scope(project)+"/tiles/"+_id(layer)+"/"+tile.path(),query={"renderer":_renderer(renderer)})

    def composite(self, tile: Tile, layers: Sequence[str|PreviewLayer], *, project: str|None=None,
                  renderer: Renderer="auto", buffer: float=4.0, priorities: Sequence[int]|None=None,
                  recover_sources: bool=False, fresh: bool=False) -> RenderResult:
        if not 1<=len(layers)<=128: raise ValueError("Select 1–128 layers")
        entries=[{"id":_id(layer)} if isinstance(layer,str) else {**layer,"id":_id(layer["id"])} for layer in layers]
        if len({l["id"] for l in entries}) != len(entries): raise ValueError("Duplicate layers")
        if any("blend_mode" in l and (not isinstance(l["blend_mode"], str) or l["blend_mode"] not in _BLEND_MODES) for l in entries): raise ValueError("Invalid layer blend mode")
        body: JsonObject={"layers":entries,"renderer":_renderer(renderer),"buffer":buffer,
                          "recover_sources":recover_sources,"fresh":fresh}
        if priorities is not None: body["priorities"]=list(priorities)
        return self._image("POST",self._scope(project)+"/composite/"+tile.path(),body=body)

    def wms(self, parameters: Mapping[str,Any], *, project: str|None=None) -> RenderResult:
        """Render WMS GetMap with explicit caller parameters; PNG only."""
        return self._image("GET",self._scope(project)+"/wms",query=parameters)

    def diagnostics(self, receipt: str, *, project: str|None=None) -> JsonObject:
        return self._json("GET",self._scope(project)+"/diagnostics/"+_id(receipt))

    def assets(self, project: str) -> JsonObject:
        return self._json("GET",self._scope(project)+"/assets")

    def start_cog(self, project: str, source_id: str, *, kind: str="imagery",
                  compression: str="deflate", block_size: int=512, mode: bool=False) -> JsonObject:
        """Start a bounded server-owned COG job for a saved physical GeoTIFF source.
        Creates a new asset; never changes the source or active project.
        """
        if kind not in ("imagery","dem","categorical") or compression not in ("deflate","zstd","jpeg"):
            raise ValueError("Invalid raster kind/compression")
        if compression=="jpeg" and kind!="imagery": raise ValueError("JPEG only for explicit imagery")
        if block_size not in (128,256,512,1024): raise ValueError("Unsupported block size")
        return self._json("POST",self._scope(project)+"/assets/cog",
                          body={"source_id":_id(source_id),"options":{"kind":kind,"compression":compression,
                                "block_size":block_size,"jpeg_quality":85,"categorical_nearest":not mode}})

    def cog_status(self, project: str, job_id: str) -> JsonObject:
        return self._json("GET",self._scope(project)+"/assets/cog/"+_id(job_id))

    def cancel_cog(self, project: str, job_id: str) -> JsonObject:
        return self._json("DELETE",self._scope(project)+"/assets/cog/"+_id(job_id))

    def upload_asset(self, project: str, name: str, data: bytes, *, layer: str|None=None) -> JsonObject:
        """Upload data bytes only; the engine validates and returns a project asset.
        Attach it to a layer by saving the returned asset path in active sources.
        """
        if not isinstance(data,bytes) or not 0<len(data)<=64*1024*1024:
            raise ValueError("Asset must be nonempty bytes, at most 64 MiB")
        if not name or "/" in name or "\\" in name or len(name)>200:
            raise ValueError("Asset name must be a basename")
        query={"name":name}
        if layer is not None: query["layer"]=layer
        return self._json("POST",self._scope(project)+"/assets/import",query=query,raw=data)
