# Hindcast candidates

This file is a **curation queue**, not a dataset. Only rows in `events.csv` with
`status=verified` are used for verification. A candidate becomes an event only when
the time, station, hazard and outcome can be traced to a source.

## Minimum evidence to promote a candidate

1. **Time** — UTC timestamp of the impact or station observation (not the day).
2. **Place** — station id or coordinates; department.
3. **Hazard** — one of `wind_gust`, `rain`, `storm`, `hail_proxy`, `flash_flood`.
4. **Outcome** — 0/1 for the hazard at that time, defined by `docs/SAP.md` §2.
5. **Impact** — `low|moderate|high|extreme` plus a one-line summary.
6. **Source** — URL, file path or archive hash; note whether it is primary
   (station, ANDE, municipality) or secondary (press, social media).
7. **Confidence** — `high|medium|low`, with the reason.

## Where to look (zero budget)

- ANDE outage releases and social posts.
- Municipal civil-protection reports and press releases.
- ABC Color, Última Hora, La Nación, Telefuturo, Radio Ñandutí.
- X/Twitter and Facebook posts from DMH, SEN, municipalities and radios.
- METAR/SPECI archives for SGAS, SGES, SARP, SARC, SARE.
- OMBG San Lorenzo (UNA) hourly file.
- Existing frozen case: `auditoria/fase0_linea_base/2026-12-08/`.

## Rules

- Never fill `observed` from a model or a press adjective; it must come from a
  station threshold or a documented impact.
- Do not duplicate the same `(station_id, event_time_utc)`.
- Mark uncertain rows `status=candidate` and leave `observed` blank until verified.
- Record the source URL even if it later disappears; keep the archive hash.

## Current candidates

_None yet._ Add rows here with the evidence above before moving them to
`events.csv` with `status=verified`.
