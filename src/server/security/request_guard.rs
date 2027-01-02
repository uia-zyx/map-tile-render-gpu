//! Local/trusted-operator perimeter guard, not authentication. Host allowlist
//! blocks DNS rebinding to local API; browser writes require the canonical
//! same origin (HTTPS only when explicitly declared for a TLS reverse proxy).
//! Never trust X-Forwarded-Host/Proto or arbitrary Host/Origin claims as auth.
use axum::{
    extract::{Request, State},
    http::{header, uri::Authority, HeaderMap, HeaderName, Method, StatusCode, Uri},
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::json;
use std::{net::IpAddr, sync::Arc};

#[derive(Clone, Debug, PartialEq, Eq)]
struct Host {
    name: String,
    port: Option<u16>,
}
impl Host {
    fn parse(raw: &str) -> Option<Self> {
        if raw.is_empty()
            || raw.len() > 320
            || !raw.is_ascii()
            || raw.contains('@')
            || raw
                .bytes()
                .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
        {
            return None;
        }
        let authority: Authority = raw.parse().ok()?;
        let host = authority.host();
        let bracketed = raw.starts_with('[');
        let (name, port_present) = if bracketed {
            let end = raw.find(']')?;
            let address = raw.get(1..end)?.parse::<std::net::Ipv6Addr>().ok()?;
            let suffix = raw.get(end + 1..)?;
            if !suffix.is_empty() && !suffix.starts_with(':') {
                return None;
            }
            (IpAddr::V6(address).to_string(), !suffix.is_empty())
        } else {
            // HTTP IPv6 literals must be bracketed. No userinfo, wildcard,
            // percent escapes or ambiguous DNS label syntax.
            if host.contains(':') || raw.matches(':').count() > 1 {
                return None;
            }
            let name = host.strip_suffix('.').unwrap_or(host).to_ascii_lowercase();
            if name.is_empty()
                || name.len() > 253
                || name.split('.').any(|label| {
                    label.is_empty()
                        || label.len() > 63
                        || label.starts_with('-')
                        || label.ends_with('-')
                        || !label
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                })
            {
                return None;
            }
            let name = name
                .parse::<std::net::Ipv4Addr>()
                .map(|ip| ip.to_string())
                .unwrap_or(name);
            (name, raw.contains(':'))
        };
        let port = authority.port_u16();
        if port_present && (port.is_none() || port == Some(0)) {
            return None;
        }
        Some(Self { name, port })
    }
    fn effective_port(&self, scheme: &str) -> u16 {
        self.port
            .unwrap_or(if scheme == "https" { 443 } else { 80 })
    }
    fn same(&self, other: &Self, scheme: &str) -> bool {
        self.name == other.name && self.effective_port(scheme) == other.effective_port(scheme)
    }
    fn allows(&self, actual: &Self) -> bool {
        self.name == actual.name
            && self.port.is_none_or(|p| {
                actual.port == Some(p) || actual.port.is_none() && matches!(p, 80 | 443)
            })
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct Origin {
    scheme: String,
    host: Host,
}
impl Origin {
    fn parse(raw: &str) -> Option<Self> {
        if raw.len() > 350
            || raw.contains('#')
            || raw.contains('?')
            || raw
                .bytes()
                .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
        {
            return None;
        }
        let uri: Uri = raw.parse().ok()?;
        let scheme = uri.scheme_str()?;
        if !matches!(scheme, "http" | "https") || uri.path() != "/" {
            return None;
        }
        Some(Self {
            scheme: scheme.into(),
            host: Host::parse(uri.authority()?.as_str())?,
        })
    }
    fn same(&self, other: &Self) -> bool {
        self.scheme == other.scheme && self.host.same(&other.host, &self.scheme)
    }
}

/// None = missing; Err = duplicate/non-text/malformed. HeaderMap::get alone
/// would silently choose one of multiple attacker-supplied values.
fn one_header<'a>(headers: &'a HeaderMap, name: HeaderName) -> Result<Option<&'a str>, ()> {
    let all = headers.get_all(name);
    let mut values = all.iter();
    let Some(value) = values.next() else {
        return Ok(None);
    };
    if values.next().is_some() {
        return Err(());
    }
    Ok(Some(value.to_str().map_err(|_| ())?))
}
fn fetch_same_site(headers: &HeaderMap) -> bool {
    one_header(headers, HeaderName::from_static("sec-fetch-site"))
        .is_ok_and(|v| v.is_none_or(|s| matches!(s, "same-origin" | "none")))
}
fn host_header(headers: &HeaderMap) -> Result<Option<Host>, ()> {
    one_header(headers, header::HOST)?
        .map(|s| Host::parse(s).ok_or(()))
        .transpose()
}
fn origin_header(headers: &HeaderMap) -> Result<Option<Origin>, ()> {
    one_header(headers, header::ORIGIN)?
        .map(|s| Origin::parse(s).ok_or(()))
        .transpose()
}
/// Used by AI endpoints too (the perimeter middleware additionally enforces
/// declared scheme and allowed Host). Allows native clients without Origin.
pub(crate) fn same_origin(headers: &HeaderMap) -> bool {
    if !fetch_same_site(headers) {
        return false;
    }
    match (host_header(headers), origin_header(headers)) {
        (Ok(Some(host)), Ok(Some(origin))) => host.same(&origin.host, &origin.scheme),
        (Ok(_), Ok(None)) => true,
        _ => false,
    }
}

/// Narrow tokenless local-operator perimeter for the Blender job capability.
/// Unlike the general Host allowlist, this only accepts canonical loopback
/// HTTP authorities. The transport peer is checked too: a remote native
/// client cannot gain access by merely forging `Host: localhost`.
fn canonical_loopback_authority(raw:&str)->bool {
    for name in ["localhost","127.0.0.1","[::1]"] {
        if raw==name{return true;}
        if let Some(port)=raw.strip_prefix(name).and_then(|s|s.strip_prefix(':')) {
            return port.parse::<u16>().is_ok_and(|p|p!=0&&p.to_string()==port);
        }
    }
    false
}
fn local_peer(peer:std::net::SocketAddr,trusted_gateway:Option<std::net::Ipv4Addr>)->bool {
    // Docker may present its exact host-publishing bridge gateway. Never
    // accept a private subnet or loopback Host as transport authentication.
    let check=|ip:std::net::Ipv4Addr|ip.is_loopback()||trusted_gateway.is_some_and(|gateway|gateway.is_private()&&gateway==ip);
    match peer.ip(){IpAddr::V4(ip)=>check(ip),IpAddr::V6(ip)=>ip.is_loopback()||ip.to_ipv4_mapped().is_some_and(check)}
}
pub(crate) fn blender_local_operator(headers:&HeaderMap,peer:std::net::SocketAddr,trusted_gateway:Option<std::net::Ipv4Addr>,mutation:bool)->bool {
    if !local_peer(peer,trusted_gateway)||!fetch_same_site(headers) {return false;}
    if headers.keys().any(|key|{
        let name=key.as_str();
        matches!(name,"forwarded"|"via"|"x-real-ip"|"x-original-host"|"x-original-url"|"x-rewrite-url"|"cf-connecting-ip"|"true-client-ip"|"x-client-ip"|"x-forwarded")||name.starts_with("x-forwarded-")||name.starts_with("proxy-")
    }){return false;}
    let Ok(Some(host))=one_header(headers,header::HOST) else{return false;};
    if !canonical_loopback_authority(host){return false;}
    match one_header(headers,header::ORIGIN) {
        Ok(None)=>!mutation,
        Ok(Some(origin))=>{
            // RustMap's local listener is HTTP. TLS/reverse proxies are not
            // supported by this capability; canonical default ports compare normally.
            let Some(authority)=origin.strip_prefix("http://")else{return false;};
            canonical_loopback_authority(authority)&&Host::parse(host).zip(Host::parse(authority)).is_some_and(|(a,b)|a.same(&b,"http"))
        },
        Err(_)=>false,
    }
}

#[cfg(test)]
mod blender_local_tests {
    use super::*;
    fn headers(host:&str,origin:Option<&str>)->HeaderMap {
        let mut h=HeaderMap::new();h.insert(header::HOST,host.parse().unwrap());
        if let Some(origin)=origin{h.insert(header::ORIGIN,origin.parse().unwrap());}h
    }
    fn peer(value:&str)->std::net::SocketAddr{value.parse().unwrap()}
    #[test]fn tokenless_requires_actual_loopback_or_one_exact_gateway() {
        let h=headers("127.0.0.1:8082",Some("http://127.0.0.1:8082"));
        let gateway=Some(std::net::Ipv4Addr::new(172,18,0,1));
        assert!(blender_local_operator(&h,peer("127.0.0.1:50000"),None,true));
        assert!(blender_local_operator(&h,peer("[::ffff:127.0.0.1]:50000"),None,true));
        assert!(!blender_local_operator(&h,peer("172.18.0.1:50000"),None,true));
        assert!(blender_local_operator(&h,peer("172.18.0.1:50000"),gateway,true));
        assert!(!blender_local_operator(&h,peer("172.18.0.2:50000"),gateway,true));
        assert!(!blender_local_operator(&h,peer("8.8.8.8:50000"),Some(std::net::Ipv4Addr::new(8,8,8,8)),true));
        let v6=headers("[::1]:8082",Some("http://[::1]:8082"));assert!(blender_local_operator(&v6,peer("[::1]:50000"),None,true));
    }
    #[test]fn canonical_host_origin_and_proxy_headers_are_checked() {
        let p=peer("127.0.0.1:50000");
        for host in ["localhost.","LOCALHOST:8082","127.0.0.2:8082","localhost:08082","example.com","[0:0:0:0:0:0:0:1]:8082"]{
            assert!(!blender_local_operator(&headers(host,None),p,None,false),"{host}");
        }
        let missing=headers("localhost:8082",None);assert!(blender_local_operator(&missing,p,None,false));assert!(!blender_local_operator(&missing,p,None,true));
        for origin in ["http://127.0.0.1:8082","https://localhost:8082","http://localhost:8083","http://evil.example","null"]{
            assert!(!blender_local_operator(&headers("localhost:8082",Some(origin)),p,None,true),"{origin}");
        }
        let good=headers("localhost:8082",Some("http://localhost:8082"));assert!(blender_local_operator(&good,p,None,true));
        for proxy in ["forwarded","x-forwarded-host","x-forwarded-for","x-forwarded-proto","x-real-ip","via","x-original-url","proxy-connection"]{
            let mut h=good.clone();h.insert(HeaderName::from_static(proxy),"127.0.0.1".parse().unwrap());assert!(!blender_local_operator(&h,p,None,true),"{proxy}");
        }
        let mut h=good.clone();h.insert(HeaderName::from_static("sec-fetch-site"),"cross-site".parse().unwrap());assert!(!blender_local_operator(&h,p,None,false));
        let mut h=good;h.append(header::HOST,"localhost:8082".parse().unwrap());assert!(!blender_local_operator(&h,p,None,true));
    }
}

pub(crate) fn public_viewer_enabled() -> bool {
    std::env::var("MAP_PUBLIC_VIEWER").as_deref() == Ok("1")
}

// This mode is only for a public sample. A transient root composite preview
// may render user-selected visible styles without persisting any operator data.
fn is_root_composite_preview(path: &str) -> bool {
    path.strip_prefix("/composite/")
        .is_some_and(|suffix| {
            let parts: Vec<_> = suffix.split('/').collect();
            parts.len() == 3 && parts.iter().all(|part| !part.is_empty())
        })
}

#[derive(Clone, Debug)]
pub(crate) struct RequestPolicy {
    hosts: Vec<Host>,
    origins: Vec<Origin>,
    public_viewer: bool,
}
impl RequestPolicy {
    pub(crate) fn from_env() -> anyhow::Result<Arc<Self>> {
        fn read(name: &str) -> anyhow::Result<String> {
            match std::env::var(name) {
                Ok(value) => Ok(value),
                Err(std::env::VarError::NotPresent) => Ok(String::new()),
                Err(_) => Err(anyhow::anyhow!("invalid HTTP host/origin configuration")),
            }
        }
        let hosts = read("MAP_ALLOWED_HOSTS")?;
        let origins = read("MAP_ALLOWED_ORIGINS")?;
        Self::new(&hosts,&origins).map(|mut policy| {
            policy.public_viewer = public_viewer_enabled();
            Arc::new(policy)
        }).map_err(|_|anyhow::anyhow!("invalid MAP_ALLOWED_HOSTS or MAP_ALLOWED_ORIGINS; use explicit comma-separated hosts/origins (no wildcard)"))
    }
    fn new(additional_hosts: &str, additional_origins: &str) -> Result<Self, ()> {
        if additional_hosts.len() > 8192 || additional_origins.len() > 8192 {
            return Err(());
        }
        let mut hosts: Vec<_> = ["localhost", "127.0.0.1", "[::1]"]
            .iter()
            .map(|s| Host::parse(s).unwrap())
            .collect();
        let mut origins = Vec::new();
        for raw in additional_hosts
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            hosts.push(Host::parse(raw).ok_or(())?);
            if hosts.len() > 64 {
                return Err(());
            }
        }
        for raw in additional_origins
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let origin = Origin::parse(raw).ok_or(())?;
            // Declaring an origin does not bypass Host allowlisting.
            if !hosts.iter().any(|h| {
                h.name == origin.host.name
                    && h.port
                        .is_none_or(|p| p == origin.host.effective_port(&origin.scheme))
            }) {
                return Err(());
            }
            origins.push(origin);
            if origins.len() > 64 {
                return Err(());
            }
        }
        Ok(Self { hosts, origins, public_viewer: false })
    }
    fn check(&self, req: &Request) -> Result<(), (StatusCode, &'static str)> {
        let bad = (StatusCode::BAD_REQUEST, "Invalid or missing Host/Origin");
        let host = host_header(req.headers()).map_err(|_| bad)?;
        let uri_host = req
            .uri()
            .authority()
            .map(|a| Host::parse(a.as_str()).ok_or(bad))
            .transpose()?;
        let actual = match (host, uri_host) {
            (Some(h), Some(u)) => {
                if !h.same(&u, req.uri().scheme_str().unwrap_or("http")) {
                    return Err(bad);
                }
                h
            }
            (Some(h), None) | (None, Some(h)) => h,
            (None, None) => return Err(bad),
        };
        if !self.hosts.iter().any(|h| h.allows(&actual)) {
            return Err((
                StatusCode::FORBIDDEN,
                "Host is not allowed. Configure MAP_ALLOWED_HOSTS on the server.",
            ));
        }
        let read = matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);
        if self.public_viewer {
            let path = req.uri().path();
            // The public free-plan viewer is a small interactive XYZ sample,
            // not a public WMS/ZIP batch renderer or arbitrary analysis API.
            if path == "/wms"
                || path == "/wmts" || path == "/ogc" || path.starts_with("/ogc/")
                || (path.starts_with("/api/projects/") && (path.ends_with("/wmts") || path.ends_with("/ogc") || path.contains("/ogc/")))
                || (path.starts_with("/api/projects/") && path.ends_with("/wms"))
                // Catalog and job GETs expose local project download receipts,
                // not only the public provider list.
                || (path.starts_with("/api/projects/") && path.contains("/assets/online"))
                || path == "/api/store/files" || path.starts_with("/api/store/")
                || path.starts_with("/mvt/")
                || (!read
                    && (*req.method() != Method::POST || !is_root_composite_preview(path)))
            {
                return Err((
                    StatusCode::FORBIDDEN,
                    "Public sample is read-only; run the local studio for saved projects, WMS, ZIP, MVT or analysis.",
                ));
            }
        }
        if read {
            return Ok(());
        }
        let cross = (
            StatusCode::FORBIDDEN,
            "Cross-site browser write is not allowed",
        );
        if !fetch_same_site(req.headers()) {
            return Err(cross);
        }
        if let Some(origin) = origin_header(req.headers()).map_err(|_| cross)? {
            if !actual.same(&origin.host, &origin.scheme) {
                return Err(cross);
            }
            if let Some(scheme) = req.uri().scheme_str() {
                if scheme != origin.scheme {
                    return Err(cross);
                }
            }
            // Direct standalone service is plain HTTP. For HTTPS termination
            // use explicit public origin and preserve its Host in the trusted
            // authenticated proxy. Never infer scheme from forwarded headers.
            let configured = self.origins.iter().any(|o| o.host.name == actual.name);
            if configured {
                if !self.origins.iter().any(|o| o.same(&origin)) {
                    return Err(cross);
                }
            } else if origin.scheme != "http" {
                return Err(cross);
            }
        }
        Ok(())
    }
}
pub(crate) async fn guard(
    State(policy): State<Arc<RequestPolicy>>,
    mut req: Request,
    next: Next,
) -> Response {
    // Operator/project data and all write/failed requests are not eligible for
    // shared intermediary caches. Global successful raster handlers can still
    // use private browser caching; builds/static assets retain normal caching.
    let path = req.uri().path();
    let no_store = !matches!(*req.method(), Method::GET | Method::HEAD)
        || path == "/api/store/files" || path.starts_with("/api/store/")
        || path == "/api/projects"
        || path.starts_with("/api/projects/")
        || path == "/projects"
        || path.starts_with("/projects/")
        || path == "/ai/settings";
    let mut response = match policy.check(&req) {
        Ok(()) => {
            // HTTP/2 or absolute-form requests may carry only :authority.
            // Preserve a validated authority for endpoint-level origin checks.
            if !req.headers().contains_key(header::HOST) {
                if let Some(authority) = req.uri().authority() {
                    if let Ok(value) = authority.as_str().parse() {
                        req.headers_mut().insert(header::HOST, value);
                    }
                }
            }
            next.run(req).await
        }
        Err((status, message)) => (status, Json(json!({"error":message}))).into_response(),
    };
    if no_store || response.status().is_client_error() || response.status().is_server_error() {
        response.headers_mut().insert(
            header::CACHE_CONTROL,
            header::HeaderValue::from_static("no-store"),
        );
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::Body, routing::any, Router};
    use tower::ServiceExt;
    async fn test(
        app: &Router,
        method: Method,
        uri: &str,
        host: Option<&str>,
        origin: Option<&str>,
        fetch: Option<&str>,
    ) -> StatusCode {
        let mut req = Request::builder().method(method).uri(uri);
        if let Some(h) = host {
            req = req.header(header::HOST, h)
        }
        if let Some(o) = origin {
            req = req.header(header::ORIGIN, o)
        }
        if let Some(site) = fetch {
            req = req.header("sec-fetch-site", site)
        }
        app.clone()
            .oneshot(req.body(Body::empty()).unwrap())
            .await
            .unwrap()
            .status()
    }
    fn router(hosts: &str, origins: &str) -> Router {
        let policy = Arc::new(RequestPolicy::new(hosts, origins).unwrap());
        Router::new()
            .route("/", any(|| async { StatusCode::OK }))
            .layer(axum::middleware::from_fn_with_state(policy, guard))
    }
    #[test]
    fn public_viewer_only_allows_reads_and_transient_root_preview() {
        let host = "sample.onrender.com";
        let origin = "https://sample.onrender.com";
        let mut policy = RequestPolicy::new(host, origin).unwrap();
        assert!(!policy.public_viewer);
        policy.public_viewer = true;
        for (method, path, allowed) in [
            (Method::GET, "/", true),
            (Method::GET, "/docs", true),
            (Method::GET, "/tiles/buildings/14/1/1.png", true),
            (Method::GET, "/composite/14/1/1.png", true),
            (Method::POST, "/composite/14/1/1.png", true),
            (Method::POST, "/composite/14/1", false),
            (Method::POST, "/api/projects/demo/composite/14/1/1.png", false),
            (Method::POST, "/patterns", false),
            (Method::PUT, "/api/projects/demo", false),
            (Method::POST, "/api/projects/demo/assets/import", false),
            (Method::GET, "/api/projects/demo/assets/online", false),
            (Method::GET, "/api/store/files",false),
            (Method::HEAD, "/api/store/files",false),
            (Method::POST, "/api/store/files",false),
            (Method::GET, "/api/store/pbf/resolve",false),
            (Method::HEAD, "/api/projects/demo/assets/online", false),
            (Method::GET, "/api/projects/demo/assets/online/online-0000000000000001", false),
            (Method::POST, "/api/projects/demo/assets/online", false),
            (Method::DELETE, "/api/projects/demo/assets/online/online-0000000000000001", false),
            (Method::POST, "/exports/xyz", false),
            (Method::POST, "/terrain/derive", false),
            (Method::POST, "/ai/project-style", false),
            (Method::GET, "/wms", false),
            (Method::GET, "/wmts", false),
            (Method::GET, "/ogc/collections", false),
            (Method::GET, "/api/projects/demo/wmts", false),
            (Method::GET, "/mvt/buildings/14/1/1.pbf", false),
        ] {
            let req = Request::builder().method(method).uri(path)
                .header(header::HOST, host).header(header::ORIGIN, origin)
                .body(Body::empty()).unwrap();
            assert_eq!(policy.check(&req).is_ok(), allowed, "{path}");
        }
        let cross = Request::builder().method(Method::POST).uri("/composite/14/1/1.png")
            .header(header::HOST, host).header(header::ORIGIN, "https://wrong.example")
            .body(Body::empty()).unwrap();
        assert!(policy.check(&cross).is_err());
    }
    #[tokio::test]
    async fn scoped_and_error_responses_are_not_shared_cached() {
        async fn response() -> impl IntoResponse {
            ([(header::CACHE_CONTROL, "public, max-age=3600")], "fixture")
        }
        let policy = Arc::new(RequestPolicy::new("", "").unwrap());
        let app = Router::new()
            .route("/api/projects/demo/patterns/x", any(response))
            .route("/tiles/demo", any(response))
            .route("/failed", any(|| async { StatusCode::NOT_FOUND }))
            .layer(axum::middleware::from_fn_with_state(policy, guard));
        for (method, path, host, expected) in [
            (
                Method::GET,
                "/api/projects/demo/patterns/x",
                "localhost",
                "no-store",
            ),
            (Method::POST, "/tiles/demo", "localhost", "no-store"),
            (Method::GET, "/tiles/demo", "evil.invalid", "no-store"),
            (Method::GET, "/failed", "localhost", "no-store"),
            // Middleware does not override legitimate successful unscoped GET
            // policy; actual raster handlers provide their private cache header.
            (
                Method::GET,
                "/tiles/demo",
                "localhost",
                "public, max-age=3600",
            ),
        ] {
            let req = Request::builder()
                .method(method)
                .uri(path)
                .header(header::HOST, host)
                .body(Body::empty())
                .unwrap();
            let res = app.clone().oneshot(req).await.unwrap();
            assert_eq!(res.headers()[header::CACHE_CONTROL], expected);
        }
    }
    #[tokio::test]
    async fn rebinding_and_missing_or_malformed_host_rejected_all_routes() {
        let r = router("", "");
        for method in [Method::GET, Method::POST, Method::PUT] {
            assert_eq!(
                test(
                    &r,
                    method.clone(),
                    "/",
                    Some("evil.example:8080"),
                    Some("http://evil.example:8080"),
                    Some("same-origin")
                )
                .await,
                StatusCode::FORBIDDEN
            );
            assert_eq!(
                test(&r, method.clone(), "/", None, None, None).await,
                StatusCode::BAD_REQUEST
            );
            for invalid in [
                "localhost:",
                "localhost:bad",
                "localhost:999999",
                "user@localhost",
                "localhost/evil",
                "[::1]:bad",
                "127.0.0.1:0",
            ] {
                assert_eq!(
                    test(&r, method.clone(), "/", Some(invalid), None, None).await,
                    StatusCode::BAD_REQUEST,
                    "{invalid}"
                );
            }
        }
        assert_eq!(
            test(
                &r,
                Method::GET,
                "http://evil.example/",
                Some("localhost"),
                None,
                None
            )
            .await,
            StatusCode::BAD_REQUEST
        );
        let req = Request::builder()
            .uri("/")
            .header(header::HOST, "localhost")
            .header(header::HOST, "evil.example")
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            r.oneshot(req).await.unwrap().status(),
            StatusCode::BAD_REQUEST
        );
    }
    #[tokio::test]
    async fn native_clients_local_ipv6_and_canonical_same_origin() {
        let r = router("", "");
        for (host, origin) in [
            ("localhost:8080", "http://LOCALHOST:8080"),
            ("LOCALHOST:80", "http://localhost"),
            ("127.0.0.1:8080", "http://127.0.0.1:8080"),
            ("[0:0:0:0:0:0:0:1]:8080", "http://[::1]:8080"),
        ] {
            assert_eq!(
                test(
                    &r,
                    Method::PUT,
                    "/",
                    Some(host),
                    Some(origin),
                    Some("same-origin")
                )
                .await,
                StatusCode::OK
            );
        }
        assert_eq!(
            test(&r, Method::POST, "/", Some("localhost:8080"), None, None).await,
            StatusCode::OK
        );
        assert_eq!(
            test(
                &r,
                Method::GET,
                "/",
                Some("localhost"),
                Some("http://external.example"),
                Some("cross-site")
            )
            .await,
            StatusCode::OK
        );
        for origin in [
            "http://outside.example:8080",
            "http://localhost:9000",
            "https://localhost:8080",
            "null",
            "http://localhost:8080/invalid",
            "http://user@localhost:8080",
        ] {
            assert_eq!(
                test(
                    &r,
                    Method::POST,
                    "/",
                    Some("localhost:8080"),
                    Some(origin),
                    None
                )
                .await,
                StatusCode::FORBIDDEN,
                "{origin}"
            );
        }
        assert_eq!(
            test(
                &r,
                Method::POST,
                "/",
                Some("localhost:8080"),
                None,
                Some("cross-site")
            )
            .await,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            test(
                &r,
                Method::POST,
                "/",
                Some("localhost:8080"),
                Some("http://localhost:8080"),
                Some("same-site")
            )
            .await,
            StatusCode::FORBIDDEN
        );
    }
    #[tokio::test]
    async fn explicit_proxy_origin_and_lan_hosts_without_forwarded_trust() {
        let r = router(
            "maps.example,192.168.1.5,[fd00::1],locked.example:8443",
            "https://maps.example,https://locked.example:8443",
        );
        assert_eq!(
            test(
                &r,
                Method::POST,
                "/",
                Some("MAPS.EXAMPLE:443"),
                Some("https://maps.example"),
                Some("same-origin")
            )
            .await,
            StatusCode::OK
        );
        assert_eq!(
            test(
                &r,
                Method::POST,
                "/",
                Some("locked.example:8443"),
                Some("https://locked.example:8443"),
                None
            )
            .await,
            StatusCode::OK
        );
        assert_eq!(
            test(&r, Method::GET, "/", Some("locked.example:443"), None, None).await,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            test(
                &r,
                Method::PUT,
                "/",
                Some("192.168.1.5:8080"),
                Some("http://192.168.1.5:8080"),
                None
            )
            .await,
            StatusCode::OK
        );
        assert_eq!(
            test(&r, Method::GET, "/", Some("[fd00::1]:8080"), None, None).await,
            StatusCode::OK
        );
        assert_eq!(
            test(
                &r,
                Method::POST,
                "/",
                Some("maps.example:8443"),
                Some("https://maps.example:8443"),
                None
            )
            .await,
            StatusCode::FORBIDDEN
        );
        // A declared HTTPS origin must not silently accept the plain-HTTP
        // origin for the same proxy hostname.
        assert_eq!(
            test(
                &r,
                Method::POST,
                "/",
                Some("maps.example"),
                Some("http://maps.example"),
                None
            )
            .await,
            StatusCode::FORBIDDEN
        );
        let req = Request::builder()
            .method(Method::POST)
            .uri("/")
            .header(header::HOST, "evil.example")
            .header("x-forwarded-host", "maps.example")
            .header("x-forwarded-proto", "https")
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            r.oneshot(req).await.unwrap().status(),
            StatusCode::FORBIDDEN
        );
        assert!(RequestPolicy::new("*", "").is_err());
        assert!(RequestPolicy::new("example.net", "https://unlisted.example").is_err());
    }
}
