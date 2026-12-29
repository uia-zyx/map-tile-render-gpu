# Distribution scope and third-party content

The root MIT license applies to project-owned source code and associated
documentation. It does not purport to change any licenses or terms of external
software, map datasets, fonts, symbols, photographs or reference publications.

- The Python package (native ctypes wrapper and optional HTTP client) has no third-party Python runtime dependencies. Its source/wheel ship its own MIT notice and no native binary, map data, fonts or images. The Go/PHP bindings use platform FFI and the separate Rust shared library; audit its actual target dependencies before redistribution.
- The Rust crate uses dependencies declared in Cargo.lock. Their individual
  license and notice files remain authoritative. Before a public binary release,
  audit the complete target-specific dependency tree and include required
  notices, including transitive native dependencies.
- System/operator-provided fonts are not bundled. See
  [font documentation](../docs/label-fonts.md) and
  [historical font notes](../docs/HISTORICAL_FONTS.md) where applicable.
- The regional example imports operator-supplied third-party geographic data;
  keep the data provider's attribution and license. Never upload local
  project stores, PBF inputs, credentials, or downloaded font archives as SDK
  release assets.
- Example JSON/SVG assets and documentation fixtures must be independently
  checked for redistributable provenance before a public Rust crate/release.
  The crate excludes the visual showcase, all environment files, project/store directories and regional example store; this
  does not by itself establish the rights to every remaining packaged file.

Publication remains disabled in Cargo.toml pending registry ownership and
third-party review.

## Preliminary manifest inventory (0.1.0, lockfile at 8fdeb33)

A local manifest inventory examined 326 of the 329 registry packages in
Cargo.lock. All 326 had declared license expressions; the locally unavailable
manifests were metal 0.31.0, windows 0.58.0 and windows-sys 0.52.0.
Most expressions permit MIT or Apache-2.0. Other declared licenses include
Unicode-3.0, BSD, ISC, Zlib, BSL, CC0, Unlicense and CDLA-Permissive-2.0
(webpki-roots 1.0.12). r-efi 7.2.0 offers MIT OR Apache-2.0 OR
LGPL-2.1-or-later; this is an alternative expression, not a conclusion about
the chosen release license. Unicode-ident, unicode-normalization and
unicode-properties declare combined Unicode-3.0 requirements. This metadata
review is not a complete notice, source-file or platform audit.

- The optional sdk-gdal feature dynamically loads the operator-installed GDAL >=3.7 <4 library and its drivers; this repository does not bundle them. GDAL/PROJ/SQLite and their transitive libraries retain their own licenses. Review target-specific notices before distributing any native GDAL binaries separately.
