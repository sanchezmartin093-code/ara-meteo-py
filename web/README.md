# `web/` — Ára Alert public prototype

Map-first nowcasting UI (Svelte 5 + Vite + MapLibre GL) and the static SEO/GEO surface
served at **https://www.ara-alert.com/**.

The prototype is an exploration and decision-support tool. It is **not** an official
warning service: the DMH-DINAC remains the competent authority. `shadow_mode: true`
means the repository does not issue public alerts.

## Build

```bash
npm install
npm run dev      # http://localhost:5173 (proxies /api to the Rust server on :8766)
npm run build    # local / Rust-server build (live /api)
VITE_STATIC_MODE=false npm run build  # production build; Pages proxies /api to ARA_API_ORIGIN
```

`web/dist/` is a build artifact and must not be edited by hand. Cloudflare Pages is
connected to this repository, but if the Cloudflare GitHub App is not granted access to
this repo, trigger the deployment manually from `web/` (so `functions/` is included):

```bash
npx wrangler pages deploy dist --project-name ara-alert --branch main
```

## Structure

| Path | Content |
|---|---|
| `index.html` | App shell plus SEO/GEO head (canonical, Open Graph, JSON-LD, `<noscript>`) |
| `src/App.svelte` | Map, layers, meteogram, departments and site links |
| `src/lib/` | Alerts, bulletin, report and science modals; geo and department helpers |
| `public/` | Static assets copied verbatim to `dist/`: `robots.txt`, `sitemap.xml`, `llms.txt`, `_redirects`, `_headers`, `404.html`, icons, OG image, PWA manifest, service worker |
| `public/{sobre,metodologia,comparativa,verificacion,impacto,faq,datos,estado,accesibilidad,privacidad}/` | Pre-rendered text pages for search and answer engines. `comparativa/` documents how Ára Alert relates to Paraguay's DMH/SEN and to the official systems of Latin America |
| `functions/api/[[path]].js` | Pages Function for `/api/*`: proxy to `ARA_API_ORIGIN` or demo CAP/RSS/JSON feeds |

## SEO & GEO

The map is a client-rendered SPA, so the crawlable content lives in the static pages and
`llms.txt`. The public contract is documented in `../docs/SEO_GEO.md` and enforced by:

```bash
make seo                    # python3 scripts/verify_seo.py
python3 scripts/verify_seo.py --dist
```

Rules of thumb:

- One canonical host: `https://www.ara-alert.com` (with `www`).
- Every page: one `<h1>`, title 15–65 chars, description 110–160 chars, canonical.
- FAQ visible text and `FAQPage` JSON-LD must match.
- Never block `/assets/` in `robots.txt`; Googlebot needs it to render the SPA.
- Every public message and page keeps `NO OFICIAL DMH-DINAC`.

## Planned routes (product plan)

| Route | Content |
|---|---|
| `/` | map, current level, next 60 min, actions |
| `/alerta/[id]` | alert detail, evidence, confidence, CAP link |
| `/suscribirse` | channels, location, language, quiet hours |
| `/estado` | data freshness, incidents, kill switch state |
