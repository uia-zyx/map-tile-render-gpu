# Contributing to RustMap Studio

Thanks for helping improve an independent, open-source cartographic renderer and GIS editor. Contributions are welcome, including documentation corrections, reproducible bug reports, translations, test fixtures and code.

## Before opening an issue or pull request

- Search [existing issues](https://github.com/uia-zyx/rust-map-studio/issues) for the same problem.
- Use issues to discuss larger changes, new dependencies or incompatible API changes before investing in them. A small bug fix can go straight to a pull request.
- Describe the expected and actual result, version or commit, operating system, CPU/GPU and driver (where relevant), browser, data source, zoom level and minimal reproduction. Include relevant logs, not entire data stores. Use synthetic or redistributable fixtures.
- Do not post passwords, tokens, database connection strings, private map data or logs containing personal information. Redact screenshots and configuration.

## Local development

Start with the [English README](README.en.md), [code layout](docs/CODE_LAYOUT.md) and [release notes](docs/releases.md). Rust 1.89 or newer, Node.js 22, Python 3 and Docker Compose are useful for reproducing the current development workflow. Docker is optional for many unit tests; the PostgreSQL/PostGIS and GPU paths require their respective runtime services or hardware.

From the repository root, a local CPU example can be launched with:

```sh
python3 tools/start_renderer.py --mode cpu
```

Open the URL printed by the launcher. Keep generated data, downloaded tiles and secrets out of Git.

Use a focused test first, then the relevant broader checks:

```sh
cargo check --locked --all-targets --features ai-provider
cargo test --locked --features ai-provider
npm ci --prefix web
npm test --prefix web
npm run build --prefix web
python3 -m unittest discover -s tests -p test_start_renderer.py -q
```

Keep formatting consistent with the affected code; avoid a repository-wide reformat in an unrelated change. If a dependency, database or GPU is unavailable, state which checks you could not run. Do not equate software GPU tests with hardware validation. For renderer and cache changes, provide reproducible visual or correctness checks and representative before/after timings (including cold/warm conditions). For UI changes, show an actual browser capture and verify keyboard behavior and narrow screens where applicable.

## Pull requests

1. Fork the repository, make an isolated branch from current `main`, and keep the change focused.
2. Follow existing data-source, style, renderer and application boundaries; avoid unrelated formatting churn and new dependencies without a practical benefit.
3. Include tests or an explicit regression reproduction. Update relevant documentation, examples, API compatibility notes and RU/EN text if affected.
4. Describe why the change is needed, what was tested and what remains unverified. Discuss compatibility or migration risks explicitly.
5. Open a pull request against `main`. Be available for review and revisions.

Maintainers review proposed changes according to correctness, compatibility, maintainability, security and demonstrated benefit. This guide describes the contribution process; it does not promise a response time or merge and does not claim that repository branch protection enforces particular checks.

## Licensing and provenance

Project-owned code is released under the [MIT license](LICENSE). By submitting your own changes, you agree to make them available under that license and confirm you have the right to submit them. Third-party dependencies and assets keep their own terms; add their source, version, license, required notices and modifications. Do not submit copyrighted map styles, fonts, data or models without a redistribution basis. Local use rights are not necessarily redistribution rights. See [SDK third-party notes](sdk/THIRD_PARTY.md) and source manifests in [the showcase](docs/showcase/).

Respect provider attribution, rate limits and data terms. Generated geographic or satellite-like previews must be identified as synthetic where appropriate.

All contributors are expected to follow the [Code of Conduct](CODE_OF_CONDUCT.md).

---

По-русски: приветствуются баг-репорты, документация, тесты, переводы и код. Приложите минимальное воспроизведение и результаты проверок; не публикуйте секреты и частные геоданные. Крупные изменения лучше предварительно обсудить в issue. Собственный код принимается под MIT; сторонние материалы сохраняют свои условия лицензирования.
