# Contributing to Ára Alert (`ara-meteo-py`)

Thank you for your interest in contributing to **Ára Alert** — an open-source, public-service nowcasting and severe-weather alerting prototype for Paraguay ([www.ara-alert.com](https://www.ara-alert.com)).

## Guiding Principles

1. **Public service first:** All code is licensed under **AGPL-3.0-or-later** to guarantee that improvements and hosted instances remain open to the community.
2. **Scientific honesty & traceability:** Never fabricate meteorological metrics, station data, or verification scores. Every derived figure or threshold must trace back to verifiable sources.
3. **Respect official authority:** Ára Alert complements — never replaces — the **Dirección de Meteorología e Hidrología (DMH / DINAC)**.
4. **Privacy by design:** Never commit phone numbers, exact user GPS coordinates, API keys, or personal data.

## Local Development Setup

### Prerequisites
- **Rust** toolchain (`cargo`, `rustc`) for `crates/clima-core`, `clima-server`, `clima-wasm`
- **Node.js 20+** and `npm` for `web/` (Svelte 5 + Vite + MapLibre GL)
- **Python 3.10+** (optional, for data ingestion/audit scripts) or **Nix** (`flake.nix`)

### Running the Backend (`clima-server`)
```bash
cargo test --workspace
cargo run -p clima-server
```

### Running the Frontend (`web/`)
```bash
cd web
npm ci
npm run dev   # starts Vite on port 8766
```

## Areas Where Help Is Needed

- **Meteorology & Verification:** Validating wake-low, downburst, hail, and *raudal* proxies against field observations (`docs/VERIFICATION_PROTOCOL.md`).
- **Localisation (ES / GN):** Improving Guaraní and Paraguayan Spanish phrasing in CAP messages and UI banners.
- **Open Feeds & Integrations:** Consumers for `/api/alerts.cap.xml`, `/api/alerts.rss`, and `/api/alerts.json` (e.g., community radio, Telegram/Matrix bots, volunteer firefighter dashboards).
- **Frontend & Accessibility:** Mobile PWA performance on low-bandwidth connections.

## Commit & Pull Request Guidelines

- Follow **Conventional Commits** (`feat(rust): ...`, `fix(web): ...`, `docs: ...`, `test: ...`).
- Keep PRs focused and include tests (`cargo test --workspace` and `npm run build`) before submitting.
- Do not include files larger than 50 MB in Git.
- By submitting a contribution, you agree that your work will be licensed under **AGPL-3.0-or-later** with attribution preserved in `AUTHORS.md` / Git history.
