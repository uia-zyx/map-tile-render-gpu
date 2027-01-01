# OSGeo project listing readiness

**Status:** preparation only; RustMap Studio is independent and is not represented here as an official OSGeo project or Community project.

Review: 1 January 2027, public `main` commit `a9dd9024e70f8adaca74f6bff6009c1708b8fa8b`. This is a preliminary source and documentation review, not a legal opinion, OSGeo approval or complete dependency audit.

## Official requirements and next steps

The current [OSGeo add-a-project guide](https://www.osgeo.org/community/getting-started-osgeo/add-a-project/) distinguishes a website listing from later Community recognition. A geospatial project, an OSI-approved license and a clear contribution process are the initial criteria. For a listing:

1. Create an OSGeo UserID (account verification may require assistance), then sign in to the OSGeo WordPress admin once.
2. Join the Incubator mailing list and request project-author access with that UserID.
3. Prepare the project page as type None, use the official centered 740×412 logo tile, and submit for OSGeo review.
4. Do not use a Community designation or an OSGeo affiliation badge before acceptance. An optional screenshot should use OSGeo's browser-frame template.

[Community projects](https://wiki.osgeo.org/wiki/OSGeo_Community_Projects) are a separate step. The [Incubation Committee](https://www.osgeo.org/about/committees/incubation/) identifies source-code licensing, documentation, a contribution policy, conduct policy and demonstrable community collaboration as areas to review.

| Area | Evidence / status |
|---|---|
| Geospatial focus | Native cartographic rendering, PostGIS and GDAL integration, map editor, OSM workflows, MVT/PBF, PNG XYZ and WMS; clearly geospatial. |
| Main project license | Root MIT license, an [OSI-approved license](https://opensource.org/license/mit). Separate data and dependency terms apply. |
| Contributor guidance | Existing code-layout and development docs. A dedicated [contribution policy](../../CONTRIBUTING.md) is supplied with this review. |
| User documentation | English/Russian README, example, embedded docs, SDK README and release history. Verify a fresh documented startup before submitting. |
| Code of conduct | An interim [Code of Conduct](../../CODE_OF_CONDUCT.md) is supplied with this review. Publish a verified private reporting route; no such route was identified in the reviewed repository. |
| Source license header review | Preliminary scan: 696 tracked code files outside vendor paths using common source extensions. Two had a possible licensing/copyright string in the first 1,500 characters. This is not a provenance audit or proof of licensing for the remaining files. Review each origin and preserve upstream notices; add SPDX to confirmed project-owned sources. |
| Public community | Public repository page showed one star and no forks; issue and PR search did not return existing submissions. Authorship labels are not evidence of independent community. Welcome authentic external reports and patches; do not manufacture activity. |
| Current metadata | Public repository About did not show a description, website or topics at review. Add an accurate description and discoverable technical topics; no deployed demo URL is assumed. |
| OSGeo listing and Community status | Not verified or claimed. Owner UserID, author permissions and OSGeo review remain necessary. |

## License and distribution inventory

| Material | Observed evidence | Remaining work |
|---|---|---|
| Native source and SDK | Root MIT; Cargo and Python package license metadata MIT; Python SDK has a separate matching LICENSE. SDK third-party notes distinguish project-owned material. | Audit origin of individual sources, notices and target-specific external dependencies. No claim that all dependencies are MIT. |
| Rust/native/container dependency distributions | SDK third-party inventory is explicitly preliminary and pertains to an older release. Root license and some included source notices are copied into Docker documentation. | Regenerate exact current target inventories, include required notices and satisfy applicable redistribution obligations for the actual GitHub release assets, SDK distributions and delivered container images. Review system packages, GDAL, Tegola, Osmium, ClickHouse and DuckDB where delivered. |
| Web dependency distribution | Current lockfile has 336 package entries with declared licenses; these include MIT, ISC, MPL-2.0, Apache-2.0, BSD, CC-BY/OFL and others. Exact vendored Liquid Glass upstream and MIT notice recorded; Liquid Glass and Three.js license copies exposed under web public third-party files. | Audit what enters the actual production bundle, including Lucide and any incorporated font/icon assets, then include all applicable notices and terms. Lockfile metadata alone is not proof of compliance. |
| Built-in 3D assets | Kenney Nature Kit CC0 notice retained; manifest lists 11 normalized model derivatives, asset sources and hashes. All 11 derivative hashes matched. [Nature Kit](https://kenney.nl/assets/nature-kit) lists CC0. Other Kenney source kits are recorded in manifest as CC0, but each exact upstream license still needs independent verification. | Preserve source records and notices; verify other original kit records. |
| Material textures and leaf cutout | [Poly Haven's license](https://polyhaven.com/license) covers its assets as CC0. Exact source records and derivative hashes are in source manifests. All 25 described material-map checks and leaf-cutout hash matched. Some derivative entries share a file; integrity is not ownership evidence. | Preserve provenance and distinguish licensed assets from website images/logos. |
| OSM showcase | [OpenStreetMap copyright and ODbL](https://www.openstreetmap.org/copyright); OSM attribution in source manifests and README. Seven published Monaco media digests matched their recorded SHA-256. | Ensure attribution in every public derivative/screenshot context, and review database redistribution/share-alike requirements for any future data or cache bundles. |
| DEM and external sources | [Copernicus DEM license](https://documentation.dataspace.copernicus.eu/APIs/SentinelHub/Data/DEM/resources/license/License-COPDEM-30.pdf), explicit opt-in and attribution in example docs. Natural Earth describes [public-domain terms](https://www.naturalearthdata.com/about/terms-of-use/). External catalogs and weather services are not licensed by the root MIT file. | Verify provider-specific conditions, notices and any actual bundled or published derivatives. Do not assume that access to an API or a file authorizes redistribution. Keep imagery simulation clearly marked as synthetic; DSM is not necessarily a bare-earth DTM. |
| Symbol and font sets | Civil symbols described as project-drawn based on generic civil vocabulary. Historical fonts docs explicitly do not bundle proprietary Panorama TopoFonts. Synthetic demo generated in code. | Review source provenance file-by-file, including 84 preset SVG symbols and test fixtures. Keep proprietary operator-only fonts out of releases. Verify system font redistribution terms when included. |

These observations establish a useful basis for a **website listing**, but do not complete OSGeo Community recognition or a full incubation/IP audit. The approved maintainers should complete unresolved checks before making compliance or affiliation claims. Maintain current notices and inventories for releases rather than rewriting the license of third-party material.

## Practical promotion

- Use an accurate GitHub description and topics (`gis`, `geospatial`, `rust`, `map-rendering`, `map-tiles`, `postgis`, `maplibre`, `wgpu`, `wms`, `vector-tiles`, `cartography`, `gdal`, `tegola`).
- Link to the genuine README gallery and pinned source manifests; avoid synthetic screenshots presented as observations.
- Publish a reproducible quickstart and invite real bug reports and contribution proposals. Explain what the renderer is good at and what still requires additional services, data or hardware.
- Submit a factual listing after owner account/access and approval. Do not buy stars or simulate outside participation.
