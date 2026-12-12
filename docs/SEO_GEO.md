# SEO & GEO for Ára Alert

Search Engine Optimization (SEO) and Generative Engine Optimization (GEO) for the public
product at **https://www.ara-alert.com/**. GEO is the practice of making the site easy for
answer engines (ChatGPT Search, Perplexity, Google AI Overviews, Claude) to retrieve,
understand and cite.

## Canonical identity

| Field | Value |
|---|---|
| Canonical host | `https://www.ara-alert.com` (with `www`) |
| Product name | Ára Alert |
| Language | `es-PY` (Spanish, Paraguay) |
| Scope | Asunción, Departamento Central and Paraguay |
| Status | Phase 0, experimental, shadow mode |
| Mandatory disclaimer | `NO OFICIAL DMH-DINAC` |

> The repository historically used `araalert.com`, which does not resolve. All public
> references now point to `www.ara-alert.com`. Do not introduce the old domain again; the SEO
> gate (`scripts/verify_seo.py`) fails on it.

## What is implemented

| Asset | Purpose |
|---|---|
| `web/index.html` | Title, description, canonical, hreflang, Open Graph, Twitter Card, geo meta, JSON-LD (`Organization`, `WebSite`, `WebApplication`, `Place`, `Dataset`), `<noscript>` fallback |
| `web/public/robots.txt` | Crawl policy; allows search and generative engines; never blocks `/assets/` |
| `web/public/sitemap.xml` | Canonical URLs with `lastmod` and priorities |
| `web/public/llms.txt` | GEO index for LLMs: summary, key facts, page map, sources, limits, contact |
| `web/public/{sobre,metodologia,verificacion,impacto,faq,datos,estado,accesibilidad,privacidad}/` | Server-rendered static pages with real text, one `<h1>`, canonical and JSON-LD (`AboutPage`, `TechArticle`, `FAQPage`, `DataCatalog`, `WebPage`) |
| `web/public/404.html` | Human-readable, `noindex` fallback (used by static hosts) |
| `web/public/_redirects` | Forces `ara-alert.com/*` → `www.ara-alert.com/*` (Cloudflare Pages) |
| `web/public/_headers` | Security headers and long-lived caching for hashed assets (Cloudflare Pages) |
| `web/public/favicon.ico` | Legacy favicon fallback (48×48) |
| `web/public/<indexnow-key>.txt` | IndexNow key file for Bing/Yandex submission |
| `web/functions/api/[[path]].js` | Pages Function: proxies `/api/*` to `ARA_API_ORIGIN` or serves demo CAP/RSS/JSON feeds |
| `web/public/og-image.png` | 1200×630 social card |
| `web/public/icon*.png`, `icon.svg`, `apple-touch-icon.png` | Favicon and PWA icons |
| `web/public/site.css` | Shared stylesheet for static pages |
| `web/public/manifest.webmanifest` | PWA metadata, icons and shortcuts |
| `web/src/App.svelte` | Visible links to the content pages plus an `sr-only` `<h1>` and project links |
| `scripts/verify_seo.py` | Reproducible SEO/GEO gate (`make seo`) |

## API and feeds

`web/functions/api/[[path]].js` handles `/api/*` on Cloudflare Pages:

- If `ARA_API_ORIGIN` is set, every request is proxied to the Rust `clima-server`
  (live GFS/GOES/CAP/RSS/JSON).
- Otherwise, it returns valid demo/shadow responses: `mvp_hourly.json`, `sources`,
  `stations/live`, `goes/glm.json`, `verification`, `alerts.json`, `alerts.rss`,
  `alerts.cap.xml`, `reports`, `search` and `reverse`. No `/api/*` 404s.

The UI stays on local demo data because the Pages build uses `VITE_STATIC_MODE=true`.
To use live data in the UI, set `ARA_API_ORIGIN` and build with `VITE_STATIC_MODE=false`.

## IndexNow

`make indexnow` submits every URL in `web/public/sitemap.xml` to
[IndexNow](https://www.indexnow.org/) (Bing, Yandex, Seznam and partners). The key file
lives in `web/public/<key>.txt` and is served at `https://www.ara-alert.com/<key>.txt`.
Run it after a deployment; `--dry-run` prints the URLs without submitting.

## Why static pages

The map is a client-rendered SPA. Search engines can execute JavaScript, but many answer
engines cannot, and the app itself exposes little indexable prose. The static pages give
crawlers and LLMs a complete, readable explanation of the product, its methodology, its
data sources and its limits, while the app remains the interactive product. All pages link
back to `/` and to each other.

## GEO guidelines

1. **Answer-first writing.** Each page answers a concrete question in the first paragraph
   (what it is, how it works, what it does not do).
2. **Facts in lists and tables.** Sources, latency, licences and limits are structured,
   not buried in prose.
3. **Explicit limits.** “No oficial DMH-DINAC”, “radar out since May 2026”, “hail is a
   proxy” appear on every relevant page. Answer engines cite pages that state their scope.
4. **Stable canonical URLs.** Trailing slashes, lowercase, one host. The sitemap is the
   single source of URLs.
5. **Structured data mirrors visible content.** FAQ JSON-LD and the `<details>` text must
   stay identical. Do not add FAQ markup for questions that are not on the page.
6. **Freshness.** Update `<lastmod>` in `sitemap.xml` and `dateModified` in JSON-LD when
   content changes.
7. **Citations.** The data page links to the original providers (NOAA, ECMWF, DWD, SMN,
   DMH, OMBG, OpenStreetMap).

## Local verification

```bash
cd web && VITE_STATIC_MODE=true npm run build   # regenerate dist/ for static Pages
cd .. && python3 scripts/verify_seo.py --dist
```

The gate checks titles, description lengths, canonicals, `h1` count, viewport zoom,
JSON-LD validity, internal links, sitemap-to-file consistency, robots policy, manifest
integrity and stale domains.

Lighthouse (local preview, Chrome headless) at the time of writing:

| Page | SEO | Accessibility | Best Practices |
|---|---|---|---|
| `/` | 100 | 100 | 100 (live Chromium with WebGL) |
| `/sobre/` | 100 | 100 | 100 |

## Deployment

The Cloudflare Pages project `ara-alert` is connected to GitHub
`sanchezmartin093-code/ara-meteo-py` (production branch `main`). Build settings:

| Setting | Value |
|---|---|
| Root directory | `web` |
| Build command | `npm ci && VITE_STATIC_MODE=true npm run build` |
| Output directory | `dist` |

If the Cloudflare GitHub App has access to this repository, a push to `main` deploys
production automatically. In this workspace deployments are triggered manually: the
GitHub check named `pages build and deployment` belongs to GitHub Pages (docs), not
Cloudflare. Manual deploy (run from `web/`, so `functions/` is included):

```bash
cd web && VITE_STATIC_MODE=true npm run build
npx wrangler pages deploy dist --project-name ara-alert --branch main
```

`VITE_STATIC_MODE=true` disables `/api/*` calls in the static demo, so the console stays
clean; the Rust server build omits it to keep live data and GOES-19. The canonical host is
enforced by a Cloudflare Redirect Rule (`ara-alert.com/*` → `https://www.ara-alert.com`,
301, path and query preserved). `web/public/_redirects` is kept as a fallback.

## Manual steps after deployment

These cannot be automated from the repository:

1. **Google Search Console** — verify the `https://www.ara-alert.com` property and submit
   `https://www.ara-alert.com/sitemap.xml`.
2. **Bing Webmaster Tools** — same sitemap; enables Bing/Copilot discovery.
3. **Rich Results Test** — validate `/`, `/faq/`, `/datos/` (JSON-LD).
4. **URL Inspection** — request indexing for `/` and the five content pages.
5. **Check the static routing.** The host must serve real files before the SPA fallback:
   `curl -I https://www.ara-alert.com/robots.txt` must return `text/plain`, not HTML.
   Same for `/sitemap.xml`, `/llms.txt` and `/sobre/`.
6. **Verify the canonical host.** The zone Redirect Rule sends `https://ara-alert.com/*`
   to `https://www.ara-alert.com/*` with a 301 (path and query preserved); `_redirects`
   is the fallback. Do not create a redirect back to the apex.

## Maintenance checklist

- [ ] New page added → add it to `PAGES` in `scripts/verify_seo.py` and to `sitemap.xml`.
- [ ] Content changed → update `lastmod` and `dateModified`.
- [ ] New hazard or data source → update `/metodologia/`, `/datos/`, `llms.txt` and the FAQ
      JSON-LD together.
- [ ] Never block `/assets/` in `robots.txt`; the SPA needs it to render.
- [ ] Keep `NO OFICIAL DMH-DINAC` in every public page and share card.
