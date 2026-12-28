# HTTPS / SSL

HTTP remains the default. HTTPS is an optional Caddy reverse proxy, independent
of CPU/WGPU/CUDA and the regional importer/database. It removes renderer host
ports, keeps the database private, and publishes only the HTTPS port on
127.0.0.1 by default. No certificate keys or trust-store changes are shipped.
Docker Compose v2 with support for `!reset` is required.

## Local development (Windows, Linux, WSL2)

From the repository root:

```powershell
python tools/start_renderer.py --mode cpu --https
# or --mode cuda / --mode auto / --mode wgpu
python tools/start_renderer.py --example --mode cuda --https
```

Open https://localhost:8443 (root) or https://localhost:8444 (example). Caddy
generates a **unique CA per Compose project** and renews its leaf automatically.
A fresh client must explicitly trust only that project's root certificate.
Export the public root, never its private key:

```powershell
docker compose -f compose.yml -f docker/https/root.yml cp https:/data/caddy/pki/authorities/local/root.crt ./rustmap-local-root.crt
certutil -hashfile rustmap-local-root.crt SHA256
```

From `examples`, use `-f compose.yml -f ../docker/https/example.yml` for the regional instance. Check
the fingerprint against your own container / deployment administrator before
trusting. Windows: choose *Current User* → *Trusted Root Certification
Authorities* in Certificate Import Wizard, or deliberately use
`certutil -user -addstore Root rustmap-local-root.crt`. Linux: follow your
distribution/browser's CA installation instructions. Firefox may have a separate
trust store. For curl, do not disable certificate verification:

```sh
curl --cacert rustmap-local-root.crt https://localhost:8443/healthz
```

Do not distribute the private CA key, mount Caddy's `/data` into unrelated
containers, or commit certificates/passwords. Keep the two HTTPS named volumes
across normal restarts. Recreating these volumes rotates the trust root and
requires removing the previous trusted root from clients.

Stop HTTPS and its selected renderer (not DB or data):
`python tools/start_renderer.py --https --stop` (add `--example` for regional).
To return to HTTP, stop that instance first, then launch without `--https`.

Equivalent manual Compose from repository root (choose **one** renderer):
```powershell
$env:MAP_HTTPS_UPSTREAM="renderer-cpu"
docker compose -f compose.yml -f docker/https/root.yml up -d --no-build renderer-cpu https
```
From examples use `-f compose.yml -f ../docker/https/example.yml` instead. For CUDA set upstream and service to `renderer-cuda`. Do not start multiple
renderers simultaneously. Default manual upstream is the base `renderer`.
Explicitly stop other running renderer profiles before manually switching.

Optional `.env.local` overrides: `MAP_HTTPS_HOST=localhost`,
`MAP_HTTPS_PORT=8443` (regional default 8444), `MAP_HTTPS_BIND=127.0.0.1`.
Changing the host to a private DNS name or LAN IPv4 requires name resolution,
the exact certificate name, and deliberate trust on every client. The proxy
uses that exact host/origin for same-origin writes and HTTPS TileJSON URLs;
TLS does not authorize users. Local mode is for a trusted network only.

## Publicly trusted certificate for a domain you control

Localhost/RFC1918 addresses are not eligible for publicly trusted certificates.
For an owned public DNS name (for example `maps.your-domain.tld`), Caddy can
manage public ACME issuance and renewal. This is separate from local mode;
**no public certificate is requested or public port exposed by default**.

The optional `docker/Caddyfile.acme` requires authenticated access with a
Caddy password hash. Generate the hash interactively with
`docker run --rm -it caddy:2.11.9-alpine caddy hash-password`.
Set these deliberately in ignored `.env.local` (single quote the hash to
preserve dollar signs; never paste credentials in logs or Git):

```dotenv
MAP_HTTPS_CADDYFILE=./docker/Caddyfile.acme
MAP_HTTPS_HOST=maps.your-domain.tld
MAP_HTTPS_PORT=443
MAP_HTTPS_BIND=127.0.0.1
MAP_HTTPS_USER=operator
# MAP_HTTPS_PASSWORD_HASH='actual bcrypt hash generated locally'
```

From examples use `../docker/Caddyfile.acme`. With **TLS-ALPN-01** the
domain must resolve to your server and ACME must reach TCP443; change the
bind and firewall/router only after deciding to make it reachable. The
example deliberately keeps loopback and will not successfully issue via
that validation until reachability is configured. Test ACME in the staging
environment before production. Basic auth protects the editable service;
do not expose the unprotected local Caddyfile to the Internet.

For a service that stays private but needs a public-trusted cert, use
**DNS-01** with your owned public DNS hostname. Install a Caddy build with
your DNS provider's official module, use a custom Caddyfile (`tls { dns
<provider> ... }`), and provide least-privilege DNS credentials using your
operator's secret mechanism. Keep the bind loopback or private/VPN-only.
Alternatively mount your operator-managed certificate/key read-only in a
custom Compose override and explicitly configure Caddy's `tls cert key`;
handle renewal yourself. DNS plugins and real issuance require the user's
actual provider/domain/credentials and are not exercised by local tests.

References: [Caddy automatic HTTPS](https://caddyserver.com/docs/automatic-https),
[Caddy reverse proxy](https://caddyserver.com/docs/caddyfile/directives/reverse_proxy),
[Let's Encrypt challenge types](https://letsencrypt.org/docs/challenge-types/),
[Compose merge](https://docs.docker.com/reference/compose-file/merge/).
