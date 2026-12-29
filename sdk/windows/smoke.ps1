# Run from the extracted Windows x64 development archive.
[CmdletBinding()]
param([ValidateSet('all','rust','python','go','php')][string]$Language = 'all',
      [string]$OutputDir = '')
$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot
function Check-Exit([string]$Label) { if ($LASTEXITCODE -ne 0) { throw "$Label failed ($LASTEXITCODE)" } }
if (!$OutputDir) { $OutputDir = Join-Path $root 'smoke-output' }
New-Item -ItemType Directory -Force $OutputDir | Out-Null
$out = (Resolve-Path $OutputDir).Path
$bin = Join-Path $root 'bin'
$fixture = Join-Path $root 'native/fixture.json'
$keys = @('RUSTMAP_LIBRARY','PATH','RUSTMAP_POSTGIS_DSN','RUSTMAP_RASTER_FIXTURE','CGO_ENABLED','CC','CGO_LDFLAGS','GOPROXY','GOSUMDB','GOTOOLCHAIN','GOWORK')
$saved = @{}
foreach ($key in $keys) { $saved[$key] = [Environment]::GetEnvironmentVariable($key,'Process') }
$selected = if ($Language -eq 'all') { @('rust','python','go','php') } else { @($Language) }
Push-Location $root
try {
    $env:RUSTMAP_LIBRARY = Join-Path $bin 'map_tile_render_gpu.dll'
    $env:PATH = "$bin;$($saved['PATH'])"
    # The smoke is only the bundled local vector fixture, not optional sources.
    Remove-Item Env:RUSTMAP_POSTGIS_DSN,Env:RUSTMAP_RASTER_FIXTURE -ErrorAction SilentlyContinue
    foreach ($line in Get-Content (Join-Path $root 'SHA256SUMS')) {
        if ($line -notmatch '^([0-9A-Fa-f]{64})  (.+)$') { throw 'Malformed SHA256SUMS' }
        $hash = $Matches[1]; $name = $Matches[2]
        $full = [IO.Path]::GetFullPath((Join-Path $root $name))
        $prefix = [IO.Path]::GetFullPath($root).TrimEnd([IO.Path]::DirectorySeparatorChar) + [IO.Path]::DirectorySeparatorChar
        if (!$full.StartsWith($prefix,[StringComparison]::OrdinalIgnoreCase)) { throw "Unsafe checksum path: $name" }
        if ((Get-FileHash $full -Algorithm SHA256).Hash -ne $hash) { throw "Checksum mismatch: $name" }
    }
    foreach ($lang in $selected) {
        switch ($lang) {
            rust {
                & (Join-Path $bin 'sdk-embedded-oracle.exe') "$out/rust"
                Check-Exit 'Rust native oracle'
            }
            python {
                python -m venv "$out/venv"
                Check-Exit 'Python environment'
                $py = Join-Path $out 'venv/Scripts/python.exe'
                $wheel = @(Get-ChildItem (Join-Path $root 'python') -Filter '*.whl' -File)
                if ($wheel.Count -ne 1) { throw 'Expected one pinned SDK wheel' }
                & $py -I -m pip --disable-pip-version-check install --no-index --no-deps $wheel[0].FullName
                Check-Exit 'Offline local wheel install'
                & $py -I (Join-Path $root 'native/python_smoke.py') "$out/python"
                Check-Exit 'Python FFI'
            }
            go {
                $env:CGO_ENABLED = '1'
                $env:CC = (Get-Command gcc -ErrorAction Stop).Source
                $env:CGO_LDFLAGS = '"-L' + $bin.Replace('\','/') + '"'
                $env:GOPROXY = 'off'
                $env:GOSUMDB = 'off'
                $env:GOTOOLCHAIN = 'local'
                $env:GOWORK = 'off'
                Push-Location (Join-Path $root 'go')
                try {
                    go build -mod=readonly -o "$out/rustmap-go.exe" ./cmd/render
                    Check-Exit 'Offline local cgo build'
                } finally { Pop-Location }
                & "$out/rustmap-go.exe" $fixture "$out/go"
                Check-Exit 'Go native FFI'
            }
            php {
                $php = (Get-Command php -ErrorAction Stop).Source
                $opts = @('-d','ffi.enable=true','-d','allow_url_fopen=0')
                & $php @opts -r 'exit(class_exists("FFI") ? 0 : 1);'
                if ($LASTEXITCODE -ne 0) {
                    $ext = Join-Path (Split-Path $php) 'ext'
                    $opts += @('-d',"extension_dir=$ext",'-d','extension=ffi')
                    & $php @opts -r 'exit(class_exists("FFI") ? 0 : 1);'
                    Check-Exit 'PHP FFI extension'
                }
                & $php @opts (Join-Path $root 'php/render.php') $fixture "$out/php"
                Check-Exit 'PHP FFI'
            }
        }
        foreach ($ext in @('png','rgba')) {
            $expected = (Get-FileHash (Join-Path $root "native/expected.$ext") -Algorithm SHA256).Hash
            $actual = (Get-FileHash "$out/$lang.$ext" -Algorithm SHA256).Hash
            if ($actual -ne $expected) { throw "$lang $ext parity failed" }
            Write-Host "$lang $ext SHA256=$actual"
        }
    }
    Write-Host "WINDOWS_EXTRACTED_NATIVE_SDK_PASS languages=$($selected -join ',') output=$out"
} finally {
    Pop-Location
    foreach ($key in $keys) { [Environment]::SetEnvironmentVariable($key,$saved[$key],'Process') }
}
