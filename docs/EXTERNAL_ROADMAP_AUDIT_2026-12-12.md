# External roadmap audit — 2026-12-12

**Scope:** an external, repository-blind technical roadmap for a radar-free nowcasting
system in Paraguay. This note checks each factual claim against primary sources and maps
it to what Ára Alert actually implements. It is not a change to the frozen SAP.

**Verdict in one line:** most of the roadmap is correct and already reflected in the
repository; three items needed correction (lightning-jump lead time, LightningCast lead
time, and the "ready-made radar labels" assumption), one overclaim was removed from our
own docs, and the genuinely missing pieces are the convective lightning-jump diagnostic
and an independent areal truth source.

---

## 1. Claim-by-claim verification

| # | External claim | Verdict | Evidence and correction |
|---|---|---|---|
| 1 | GOES-19 has been GOES-East since April 2025, full disk every 10 min, 2 km IR, 16 ABI bands, GLM every 20 s. | **Confirmed** | GOES-19 became operational GOES-East on 2025-04-04 (NOAA SCN 25-30). ABI full disk is 10 min; IR is 2 km; GLM LCFA files are produced every 20 s. |
| 2 | NOAA retired `ABI-L2-RRQPEF` on 2026-11-02 and the successor is `ABI-L2-FLDK-RRQPE-AWIPS`. | **Confirmed** | NOAA/NESDIS OSPO message of 2026-10-30: retirement on 2026-11-02 at 1500 UTC; successor short name `ABI-L2-FLDK-RRQPE-AWIPS`. |
| 3 | ECMWF Open Data publishes IFS at 0.1° since 2026-10-20, plus AIFS at 0.25°, under CC BY 4.0. | **Confirmed with nuance** | The 0.1° IFS stream started with the 2026-10-20 06 UTC cycle and is split into `-sfc`/`-pl`; AIFS remains 0.25° only, and AIFS ENS is a separate 0.25° stream. 0.1° is published about 2 h after 0.25°; the open archive is the last 12 runs. |
| 4 | Paraguay's only weather radar has been out of service since May 2026. | **Confirmed** | Multiple Paraguayan outlets (La Política Online, Crónica, El Nacional) report the San Lorenzo radar out of service since May 2026; DMH relies on neighbouring radars. |
| 5 | SINARAME radars at Resistencia, Las Lomitas, Bernardo de Irigoyen, Ituzaingó and Mercedes cover parts of Paraguay. | **Confirmed, with a caveat** | The radars exist and Ituzaingó has ~250 km nominal coverage. The public product is token-gated and has **no public archive**; the Asunción beam is too high for low-level rain. They are a future validation source, not a ready-made training set. |
| 6 | A lightning jump is the strongest radar-free severity signal, with a median lead of ~36 min. | **Partly correct; number wrong** | The jump is a strong convective severity predictor, but published mean lead times are ~21–23 min (Schultz et al. 2009; Gatlin & Goodman 2010) and >30 min in a GLM evaluation (Erdmann 2025). There is no single 36-min median. Lead time depends on the σ/FRa rule, cell tracking and the severe-report definition. |
| 7 | ProbSevere LightningCast predicts GLM lightning at 60 min with 10–35 min of lead. | **Partly correct; range too narrow** | LightningCast uses ABI images for a 0–60 min probability. Cintineo et al. (2022) report 5–30 min lead at the 75% threshold and 25–70 min at the 25% threshold. "10–35 min" is not the published range. |
| 8 | Global MetNet (arXiv 2510.13050) shows satellite + NWP fusion improves CSI/FSS in radar-sparse regions. | **Confirmed, with a wording fix** | The paper describes an operational 12 h, ~0.05°, 15 min nowcasting model trained on GPM CORRA + geostationary satellite + global NWP; it reports CSI/FSS gains and validates with radar and satellite. It is a nowcasting model, **not** a post-processor of high-resolution NWP. |
| 9 | Earthformer trained on GOES + lightning reconstructs synthetic radar for severe events. | **Not verified as stated** | Earthformer is a general spatiotemporal transformer evaluated mainly on SEVIR radar nowcasting. Satellite-to-radar reconstruction with GOES + lightning is a plausible research direction, not an established result that can be cited as fact. |
| 10 | Verification should use spatial FSS at 10/25/50 km rather than pixel-by-pixel scores. | **Correct principle; scales are a sensitivity choice** | Ára Alert already computes FSS, Brier/BSS, the reliability decomposition and CRPS. Its **pre-registered** scales are 20/40/60 km. 10/25/50 km is a valid supplementary set (`--fss-km 10,25,50`) but cannot replace the frozen primary scales after the fact. |
| 11 | Probabilities need Brier skill, CRPS and reliability diagrams, with isotonic/Platt calibration per horizon. | **Already implemented in principle** | `verify_forecasts.R` computes Brier/BSS, the reliability–resolution–uncertainty decomposition and empirical CRPS. Calibration is still pending because there is no multi-season archive; `calibrate_thresholds.R` provides leave-one-event-out calibration. |
| 12 | Use blocked cross-validation by event and independent truth. | **Already in the SAP** | The SAP specifies temporal blocking, a 50 km spatial buffer, prospective shadow mode and block bootstrap by event. The missing part is the archive, not the design. |
| 13 | Compare against persistence and raw ECMWF IFS 0.1°. | **Partially implemented** | Persistence, climatology, DMH CAP and a SALLJ-only rule are in the protocol. ECMWF IFS is probed at 0.25° and 0.1°, but the 0.1° field is not yet an operational baseline. |
| 14 | Use GPM IMERG Final and SINARAME radar as independent truth. | **Correct, with latency caveats** | IMERG Final is suitable for post-season verification but lags ~3.5 months; it is not an operational trigger. SINARAME has no public archive and needs a recorder. |

---

## 2. What was applied to Ára Alert

### 2.1 Source and licence corrections

- `config.yml` no longer lists the retired `ABI-L2-RRQPEF`. It lists the Enterprise
  successor `ABI-L2-FLDK-RRQPE-AWIPS` and records the retirement explicitly. The alert
  engine still does **not** ingest rainfall rate; this is a source-inventory fix, not a
  new product claim.
- `docs/DATA_SOURCES_LICENSES.md` now names the Enterprise product, its retirement date,
  GPM IMERG Final as a verification-only source, and the SINARAME archive limitation.

### 2.2 GOES-19 diagnostics

`scripts/fetch_goes_products.R` now writes two research diagnostics to the numeric grid:

- `glm_flash_density_change`, `glm_flash_density_change_per_min` and
  `glm_lightning_jump_proxy`: a grid-cell flash-rate change against the previous numeric
  grid, with a transparent doubling-plus-floor rule. It is **not** a storm-cell tracked
  2σ lightning jump and it does **not** trigger alerts.
- `ot_proxy`: an overshooting-top proxy from BT ≤ −55 °C and BTD(C08−C13) ≥ 0 K. It is
  **not** an operational OT product.

Both are gated on data availability, return a status rather than an invented value, and
are covered by the offline `--selftest`.

### 2.3 Claim hygiene

- `docs/CAPABILITY_COMPARISON.md` no longer says that every alert carries a "GLM jump".
  It says "GLM flash density" and describes the new change proxy as a research
  diagnostic.
- `docs/CAPABILITY_MATURITY.md` no longer describes BTD/cooling as Phase 2; it records
  them as implemented diagnostics while keeping gridded FED/MFA/TOE as unavailable.
- `docs/SAP.md` and `docs/VERIFICATION_PROTOCOL.md` now state the limits of the
  grid-cell change, the optional 10/25/50 km FSS sensitivity set, and the IMERG/radar
  truth caveats.
- `docs/GOES_PRODUCTS.md` documents the new arrays, statuses, units and limitations.

---

## 3. What was deliberately not applied

| Item | Why not |
|---|---|
| LightningCast / ThunderCast CNN | Requires a multi-season labelled archive and GPU training; the SAP keeps ML as Phase 3. A grid-cell proxy is the honest intermediate step. |
| Storm-cell tracking and the 2σ lightning jump | Needs object tracking and a calibrated flash-rate history; the current proxy is grid-cell only. This is the next scientific step, not a documentation change. |
| Synthetic radar (Earthformer / satellite-to-radar) | No radar archive over Paraguay; SINARAME public images are token-gated and unarchived. Training now would leak or fabricate labels. |
| Operational ECMWF IFS 0.1° ingestion | The probe/fetch path exists (7/7 surface fields, 165×165), but it is not connected to `clima-server`; this remains a Phase-2 integration with a real station-validation period. |
| GPM IMERG fetcher | The source is documented as verification-only. A fetcher that silently mixes Final/Early or treats IMERG as station truth would violate the no-invented-truth rule. |
| Changing the frozen FSS scales | The SAP is pre-freeze but the scales are part of the protocol. 10/25/50 km is available as a supplementary sensitivity run, not a retroactive replacement. |

---

## 4. The one scientific warning that matters most

The roadmap treats a lightning jump as the strongest radar-free severity signal. That is
true for **convective** severe weather, but Ára Alert's motivating case (8 December 2026)
was a **wake low** in a stratiform shield. A lightning-jump trigger would have been
neutral or misleading there. The correct application is therefore branch-specific:

- convective / isolated cells: lightning jump, OT, cooling, CAPE/shear;
- organised MCS: motion, cold-cloud shield, GLM trend, pressure;
- wake low: pressure tendency, wind veer, cold cloud shield, **not** lightning jump.

This is already the structure of the SAP stratification; the new proxy must not be
promoted to a universal trigger.

---

## 5. Primary sources used

- NOAA SCN 25-30, operational transition of GOES-19 to GOES-East, 2025-04-04.
- NOAA/NESDIS OSPO message 2026-10-30, retirement of GOES-R RRQPE on 2026-11-02.
- ECMWF Open Data page and "What's new at 0.1°" (2026-10-20).
- Cintineo et al. (2022), *Weather and Forecasting*, ProbSevere LightningCast.
- Schultz et al. (2009), *Journal of Applied Meteorology and Climatology*, lightning jump.
- Gatlin & Goodman (2010), total-lightning trending algorithm.
- Erdmann (2025), *NHESS*, GLM lightning jumps and severe weather.
- Agrawal et al. (2025), arXiv:2510.13050, Global MetNet.
- Paraguayan press reports on the San Lorenzo radar outage (May 2026).
- SMN Argentina / SINARAME radar pages.
