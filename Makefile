export TZ=UTC
export LC_ALL=C.UTF-8

PROJ := $(CURDIR)
CASE := auditoria/fase0_linea_base/2026-12-08
NOW_UTC ?= $(shell date -u +%Y-%m-%dT%H:%M:%SZ)
THRESHOLD ?= 0.5
BOOT ?= 1000
GEFS_MEMBERS ?= 31

.PHONY: all check-env freeze analyze manifest hashes rehash test assistant-test seo llms-full icons sync-schemas indexnow healthcheck notify-test telegram-setup verify verify-demo verify-publish verify-spatial data-check nwp nwp-test gefs motion-test optical-test goes-test ecmwf-test ecmwf-fetch ecmwf-bias ecmwf-station-test weathernext-test weathernext flood-gauges-test flood-gauges verify-dataset-test calibrate-test calibrate-raudal-mock raudal-static-test raudal-static raudal-local-test raudal-local raudal-hydro-test raudal-hydro raudal-pilot-test raudal-pilot raudal-kernel-test raudal-calibration-test raudal-calibration raudal-calibrate-model-test raudal-calibrate-model raudal-dmh-history-test raudal-dmh-history deploy-vps-dry deploy-vps-verify deploy-vps catalog-test catalog baseline-test baseline nowcast-inputs-test nowcast-inputs deterministic-nowcast-test deterministic-nowcast nowcast-ablation-test nowcast-ablation short-range-ensemble-test short-range-ensemble ensemble-verify-test ensemble-verify sectoral-test sectoral sector-layers-test sector-layers live-verify-test live-verify station-verify-test station-verify ema-units-test ema-units shadow-status-test shadow-status shadow-check governance-test governance-check imerg-test imerg-fetch sinarame-test sinarame-record wrf-test wrf-probe wrf-fetch wrf-nwp-test wrf-nwp hindcast-catalog hindcast-fetch hindcast-dataset hindcast-verify hindcast hindcast-full hindcast-test hindcast-w1 hindcast-gefs hindcast-gefs-members hindcast-w1-blend hindcast-w1-blend-members hindcast-w1-blend-glm monitor-test ingest-worker archive-retention audit clean help

all: audit

help:
	@echo "Targets: check-env freeze analyze manifest hashes rehash test assistant-test seo llms-full icons sync-schemas indexnow healthcheck notify-test telegram-setup verify verify-demo verify-publish verify-spatial data-check nwp nwp-test gefs motion-test optical-test goes-test ecmwf-test ecmwf-fetch ecmwf-bias ecmwf-station-test verify-dataset-test calibrate-test calibrate-raudal-mock raudal-static-test raudal-static raudal-local-test raudal-local raudal-hydro-test raudal-hydro raudal-pilot-test raudal-pilot raudal-kernel-test raudal-calibration-test raudal-calibration raudal-calibrate-model-test raudal-calibrate-model raudal-dmh-history-test raudal-dmh-history deploy-vps-dry deploy-vps-verify deploy-vps catalog-test catalog baseline-test baseline nowcast-inputs-test nowcast-inputs deterministic-nowcast-test deterministic-nowcast nowcast-ablation-test nowcast-ablation short-range-ensemble-test short-range-ensemble ensemble-verify-test ensemble-verify sectoral-test sectoral sector-layers-test sector-layers live-verify-test live-verify station-verify-test station-verify ema-units-test ema-units shadow-status-test shadow-status shadow-check governance-test governance-check imerg-test imerg-fetch sinarame-test sinarame-record wrf-test wrf-probe wrf-fetch wrf-nwp-test wrf-nwp hindcast-catalog hindcast-fetch hindcast-dataset hindcast-verify hindcast hindcast-full hindcast-test hindcast-w1 hindcast-gefs hindcast-gefs-members hindcast-w1-blend hindcast-w1-blend-members hindcast-w1-blend-glm monitor-test ingest-worker archive-retention audit clean"

check-env:
	@command -v Rscript >/dev/null || (echo "ERROR: Rscript not found"; exit 1)
	@command -v python3 >/dev/null || (echo "ERROR: python3 not found"; exit 1)
	@Rscript -e 'pkgs <- c("readr","dplyr","stringr","jsonlite","lubridate","ggplot2","patchwork","terra"); miss <- pkgs[!vapply(pkgs, requireNamespace, logical(1), quietly=TRUE)]; if (length(miss)) stop("Missing R packages: ", paste(miss, collapse=", "))'
	@python3 -c "import sys; assert sys.version_info >= (3, 11)"
	@echo "check-env: ok"

freeze:
	bash scripts/freeze_case.sh

analyze:
	Rscript scripts/parse_metar.R $(CASE)
	Rscript scripts/analyze_mechanism.R
	Rscript scripts/analyze_goes.R datos/outputs/goes19_parallax_2026-12-08 .

nwp:
	Rscript scripts/fetch_nwp_gfs.R datos/archive/nwp/gfs_live_latest.json

nwp-test:
	Rscript scripts/fetch_nwp_gfs.R --selftest

gefs:
	GEFS_MEMBERS=$(GEFS_MEMBERS) Rscript scripts/fetch_nwp_gefs.R datos/archive/nwp/gefs_live_latest.json

motion-test:
	Rscript scripts/nowcast_motion.R --selftest

optical-test:
	Rscript scripts/nowcast_optical_flow.R --selftest

goes-test:
	Rscript scripts/fetch_goes_products.R --selftest

ecmwf-test:
	Rscript scripts/fetch_nwp_ecmwf_open.R --selftest

ecmwf-fetch:
	Rscript scripts/fetch_nwp_ecmwf_open.R --fetch --leads 0,3,6 --out datos/archive/nwp/ecmwf_open_latest.json

ecmwf-bias:
	Rscript scripts/fetch_nwp_ecmwf_open.R --bias --out datos/outputs/ecmwf_bias_report.json

ecmwf-station-test:
	Rscript scripts/validate_ecmwf_stations.R --selftest

ecmwf-station-validate:
	Rscript scripts/validate_ecmwf_stations.R --out datos/outputs/ecmwf_station_validation.json

weathernext-test:
	python3 scripts/fetch_weathernext.py --selftest

weathernext:
	python3 scripts/fetch_weathernext.py --out datos/outputs/weathernext_medium_range.json

flood-gauges-test:
	python3 scripts/fetch_flood_gauges.py --selftest

flood-gauges:
	python3 scripts/fetch_flood_gauges.py --out datos/outputs/flood_gauges.json

verify-dataset-test:
	Rscript scripts/build_verification_dataset.R --selftest

hindcast-catalog:
	python3 scripts/hindcast_catalog.py --catalog datos/hindcast/events.csv --out-observations datos/hindcast/observations.csv --out-audit datos/hindcast/catalog_audit.json

hindcast-fetch:
	python3 scripts/hindcast_fetch.py --catalog datos/hindcast/events.csv --out-dir datos/hindcast/raw

hindcast-dataset: hindcast-catalog catalog
	Rscript scripts/build_verification_dataset.R --snapshots-dir datos/hindcast/snapshots --observations datos/hindcast/observations.csv --field wind_gust --out datos/hindcast/verification_dataset.csv --audit-out datos/hindcast/verification_dataset_audit.json

hindcast-verify: hindcast-dataset
	Rscript scripts/verify_forecasts.R --input datos/hindcast/verification_dataset.csv --threshold 0.5 --boot 1000 --out datos/hindcast/verification_report.json

hindcast:
	python3 scripts/hindcast_run.py --skip-fetch

hindcast-full:
	python3 scripts/hindcast_run.py

hindcast-test:
	python3 -m unittest tests.test_hindcast -v

hindcast-w1:
	python3 scripts/hindcast_fetch.py --catalog datos/hindcast/events_w1_2021_2026.csv --out-dir datos/hindcast/w1_run/raw --lead-mode nearest --download-gfs --gfs-only --field-set gust
	python3 scripts/hindcast_run.py --catalog datos/hindcast/events_w1_2021_2026.csv --out-dir datos/hindcast/w1_run --skip-fetch --field gust_kmh --value-mode deterministic_exceedance --event-threshold 90 --snapshot-fields gust_kmh --threshold 0.5 --boot 1000

hindcast-gefs:
	python3 scripts/hindcast_gefs_run.py --catalog datos/hindcast/events_w1_2021_2026.csv --out-dir datos/hindcast/gefs_run --workers 12 --threshold-kmh 90 --max-gap-min 90 --boot 1000

hindcast-w1-blend:
	python3 scripts/fetch_gfs_env_hindcast.py --catalog datos/hindcast/events_w1_2021_2026.csv --out-dir datos/hindcast/gfs_env/raw --workers 12
	Rscript scripts/build_w1_feature_table.R --catalog datos/hindcast/events_w1_2021_2026.csv --gfs-raw-dir datos/hindcast/gfs_env/raw --gefs-snapshots-dir datos/hindcast/gefs_run/snapshots --out datos/hindcast/w1_blend/w1_features.csv
	Rscript scripts/fit_w1_calibrated_blend.R --features datos/hindcast/w1_blend/w1_features.csv --out-dir datos/hindcast/w1_blend --threshold 0.5 --boot 1000

hindcast-gefs-members:
	python3 scripts/hindcast_gefs_members_run.py --catalog datos/hindcast/events_w1_2021_2026.csv --out-dir datos/hindcast/gefs_members_run --workers 8 --fetch-workers 32 --threshold-kmh 90 --max-gap-min 90 --boot 1000

hindcast-w1-blend-members:
	Rscript scripts/build_w1_feature_table.R --catalog datos/hindcast/events_w1_2021_2026.csv --gfs-raw-dir datos/hindcast/gfs_env/raw --gefs-snapshots-dir datos/hindcast/gefs_members_run/snapshots --out datos/hindcast/w1_blend/w1_features_members.csv
	Rscript scripts/fit_w1_calibrated_blend.R --features datos/hindcast/w1_blend/w1_features_members.csv --out-dir datos/hindcast/w1_blend_members --threshold 0.5 --boot 1000

hindcast-w1-blend-glm:
	python3 scripts/fetch_goes_glm_hindcast.py --catalog datos/hindcast/events_w1_2021_2026.csv --out-dir datos/hindcast/goes_glm_issue_run/raw --workers 24 --window-sec 20 --time-source cycle --gfs-raw-dir datos/hindcast/gfs_env/raw
	Rscript scripts/build_goes_glm_features.R --glm-raw-dir datos/hindcast/goes_glm_issue_run/raw --out datos/hindcast/w1_blend/glm_issue_features.csv
	Rscript scripts/build_w1_feature_table.R --catalog datos/hindcast/events_w1_2021_2026.csv --gfs-raw-dir datos/hindcast/gfs_env/raw --gefs-snapshots-dir datos/hindcast/gefs_members_run/snapshots --glm-features datos/hindcast/w1_blend/glm_issue_features.csv --out datos/hindcast/w1_blend/w1_features_members_glm_issue.csv
	Rscript scripts/fit_w1_calibrated_blend.R --features datos/hindcast/w1_blend/w1_features_members_glm_issue.csv --out-dir datos/hindcast/w1_blend_members_glm_issue --threshold 0.5 --boot 1000 --feature-names 'gfs_gust_kmh,gefs_mean_kmh,gfs_mucape_jkg,gfs_cin_jkg,gfs_shear_ms,gfs_sallj_flag,gfs_pwat_mm,gefs_spread_kmh,glm_flash_count_100km' 

calibrate-test:
	Rscript scripts/calibrate_thresholds.R --selftest

calibrate-mock:
	Rscript scripts/calibrate_thresholds.R --input tests/datos_mock/forecasts_mock.csv --out datos/outputs/calibration_report.json

calibrate-raudal-mock:
	Rscript scripts/calibrate_thresholds.R --input tests/datos_mock/raudal_events_mock.csv --boot 100 --out datos/outputs/calibration_raudal_mock.json

raudal-static-test:
	Rscript scripts/build_raudal_susceptibility.R --selftest

raudal-static:
	Rscript scripts/build_raudal_susceptibility.R --fetch

raudal-local-test:
	Rscript scripts/build_raudal_susceptibility_local.R --selftest

raudal-local:
	Rscript scripts/build_raudal_susceptibility_local.R --fetch

raudal-hydro-test:
	Rscript scripts/build_raudal_hydro_local.R --selftest

raudal-hydro:
	Rscript scripts/build_raudal_hydro_local.R --fetch

raudal-pilot-test:
	python3 -m unittest tests.test_raudal_pilot -v

raudal-pilot:
	python3 scripts/import_raudal_pilot.py

raudal-gran-asuncion:
	python3 scripts/build_raudal_gran_asuncion.py

raudal-kernel-test:
	cd web && npm run test:raudal

raudal-calibration-test:
	python3 -m unittest tests.test_raudal_calibration -v

raudal-calibration:
	python3 scripts/build_raudal_calibration.py

raudal-calibrate-model-test:
	Rscript scripts/fit_raudal_calibration.R --selftest

raudal-calibrate-model:
	Rscript scripts/fit_raudal_calibration.R --out datos/outputs/raudal_calibration_model.json

raudal-dmh-history-test:
	python3 scripts/fetch_dmh_rain_history.py --selftest

raudal-dmh-history:
	python3 scripts/fetch_dmh_rain_history.py

deploy-vps-dry:
	bash scripts/redeploy_vps.sh --dry-run

deploy-vps-verify:
	bash scripts/redeploy_vps.sh --verify

deploy-vps:
	bash scripts/redeploy_vps.sh

catalog-test:
	python3 scripts/build_verification_catalog.py --selftest

catalog:
	python3 scripts/build_verification_catalog.py

baseline-test:
	python3 scripts/build_baseline_report.py --selftest

baseline: catalog
	python3 scripts/build_baseline_report.py

nowcast-inputs-test:
	python3 scripts/build_nowcast_inputs.py --selftest

nowcast-inputs:
	python3 scripts/build_nowcast_inputs.py --now-utc "$(NOW_UTC)"

deterministic-nowcast-test:
	python3 scripts/build_deterministic_nowcast.py --selftest

deterministic-nowcast: nowcast-inputs
	python3 scripts/build_deterministic_nowcast.py

nowcast-ablation-test:
	Rscript scripts/evaluate_nowcast_ablation.R --selftest

nowcast-ablation:
	Rscript scripts/evaluate_nowcast_ablation.R

short-range-ensemble-test:
	python3 scripts/build_short_range_ensemble.py --selftest

short-range-ensemble: nowcast-inputs
	python3 scripts/build_short_range_ensemble.py

ensemble-verify-test:
	Rscript scripts/verify_short_range_ensemble.R --selftest

ensemble-verify:
	Rscript scripts/verify_short_range_ensemble.R --calibrate

sectoral-test:
	python3 scripts/build_sectoral_impacts.py --selftest

sectoral:
	python3 scripts/build_sectoral_impacts.py

sector-layers-test:
	Rscript scripts/build_sector_layers.R --selftest

sector-layers:
	Rscript scripts/build_sector_layers.R --fetch

live-verify-test:
	python3 scripts/verify_live_stations.py --selftest

live-verify:
	python3 scripts/verify_live_stations.py

station-verify-test:
	python3 scripts/build_station_verification.py --selftest
	Rscript scripts/score_station_verification.R --selftest

station-verify:
	bash scripts/run_station_verification.sh

ema-units-test:
	python3 scripts/check_ema_units.py --selftest

ema-units:
	python3 scripts/check_ema_units.py --fetch --out datos/outputs/ema_units_report.json

shadow-status-test:
	python3 scripts/shadow_status.py --selftest

shadow-status:
	python3 scripts/shadow_status.py --out datos/outputs/shadow_status.json

shadow-check:
	python3 scripts/shadow_status.py --strict --min-days 30 --out datos/outputs/shadow_status.json

governance-test:
	python3 scripts/verify_governance.py --selftest

governance-check:
	python3 scripts/verify_governance.py --strict --out datos/outputs/governance_status.json

imerg-test:
	Rscript scripts/fetch_imerg_final.R --selftest

imerg-fetch:
	@test -n "$(DATE)" || (echo "Usage: make imerg-fetch DATE=YYYY-MM-DD [OUT=path]"; exit 1)
	Rscript scripts/fetch_imerg_final.R --fetch --date $(DATE) --out $(or $(OUT),datos/archive/truth/imerg_final_$(DATE).json)

sinarame-test:
	python3 scripts/record_sinarame.py --selftest

sinarame-record:
	@test -n "$(URLS)" || (echo "Usage: SINARAME_TOKEN=... make sinarame-record URLS='https://...?...{token}'"; exit 1)
	python3 scripts/record_sinarame.py $(foreach u,$(URLS),--url '$(u)')

wrf-test:
	Rscript scripts/probe_wrf_smn.R --selftest

wrf-probe:
	Rscript scripts/probe_wrf_smn.R --probe --out datos/outputs/wrf_smn_probe.json

wrf-fetch:
	Rscript scripts/probe_wrf_smn.R --fetch --lead 3 --out datos/outputs/wrf_smn_probe.json

wrf-nwp-test:
	Rscript scripts/fetch_wrf_smn.R --selftest

wrf-nwp:
	Rscript scripts/fetch_wrf_smn.R --fetch --lead 6 --out datos/archive/nwp/wrf_smn_latest.json

monitor-test:
	python3 scripts/monitor_sources.py --selftest

monitor:
	python3 scripts/monitor_sources.py --base-url $(BASE_URL)

p2-readiness-test:
	python3 scripts/p2_readiness.py --selftest

p2-readiness:
	python3 scripts/p2_readiness.py --out datos/outputs/p2_readiness.json

python-test:
	python3 -m unittest tests.test_live_stations tests.test_deterministic_nowcast tests.test_short_range_ensemble tests.test_nowcast_inputs tests.test_sectoral_impacts tests.test_raudal_calibration tests.test_verification_catalog -v

ingest-worker:
	cargo run -p clima-server --bin clima-ingest -- $(ARGS)

manifest:
	python3 scripts/build_manifest.py

hashes:
	shasum -a 256 -c auditoria/HASHES.sha256

rehash: manifest hashes

test:
	python3 -m unittest discover -s tests -v

assistant-test:
	cargo test -p clima-server assistant -- --nocapture

seo:
	python3 scripts/build_llms_full.py --check
	python3 scripts/verify_seo.py

llms-full:
	python3 scripts/build_llms_full.py

icons:
	uv run --with pillow python3 scripts/build_favicons.py

sync-schemas:
	mkdir -p web/public/schemas
	cp schemas/alert.schema.json web/public/schemas/alert.schema.json
	cp schemas/CAP-v1.2.xsd web/public/schemas/CAP-v1.2.xsd
	cp schemas/goes_products.schema.json web/public/schemas/goes_products.schema.json
	cp schemas/nowcast_motion.schema.json web/public/schemas/nowcast_motion.schema.json
	cp schemas/nowcast_optical_flow.schema.json web/public/schemas/nowcast_optical_flow.schema.json

indexnow:
	python3 scripts/indexnow.py

healthcheck:
	python3 scripts/healthcheck.py

notify-test:
	@test -n "$(ARA_ADMIN_TOKEN)" || (echo "Usage: ARA_ADMIN_TOKEN=... make notify-test [BASE=http://localhost:8766]"; exit 1)
	curl -sS -X POST "$(or $(BASE),http://localhost:8766)/api/alerts/test" \
		-H "Authorization: Bearer $(ARA_ADMIN_TOKEN)" \
		-H "Content-Type: application/json" -d '{}'
	@echo

telegram-setup:
	@test -n "$(TELEGRAM_BOT_TOKEN)" || (echo "Usage: export TELEGRAM_BOT_TOKEN=...; make telegram-setup [BASE=https://www.ara-alert.com]"; exit 1)
	bash scripts/telegram_setup.sh "$(or $(BASE),https://www.ara-alert.com)"

verify:
	Rscript scripts/verify_forecasts.R --selftest
	Rscript scripts/verify_forecasts.R --input tests/datos_mock/forecasts_mock.csv --threshold 0.5 --boot 200 --out datos/outputs/verification_report.json

verify-spatial:
	Rscript scripts/verify_forecasts.R --input tests/datos_mock/forecasts_spatial_mock.csv --threshold 0.5 --boot 50 --out datos/outputs/verification_spatial_report.json

verify-demo:
	Rscript scripts/verify_forecasts.R --input tests/datos_mock/forecasts_mock.csv --threshold 0.5 --boot 200 --mock --generated-utc 2026-12-12T00:00:00Z --out web/public/data/verification_report.json

verify-publish:
	@test -n "$(INPUT)" || (echo "Usage: make verify-publish INPUT=path/to/forecasts.csv [THRESHOLD=0.5] [BOOT=1000]"; exit 1)
	Rscript scripts/verify_forecasts.R --input "$(INPUT)" --threshold $(THRESHOLD) --boot $(BOOT) --out web/public/data/verification_report.json

data-check:
	python3 scripts/data_quality.py

archive-retention:
	python3 scripts/archive_retention.py

audit: check-env test hashes seo verify verify-spatial nwp-test motion-test optical-test goes-test ecmwf-test ecmwf-station-test verify-dataset-test calibrate-test calibrate-raudal-mock raudal-static-test raudal-pilot-test catalog-test baseline-test nowcast-inputs-test deterministic-nowcast-test nowcast-ablation-test short-range-ensemble-test ensemble-verify-test sectoral-test sector-layers-test live-verify-test station-verify-test ema-units-test shadow-status-test governance-test imerg-test sinarame-test wrf-test wrf-nwp-test hindcast-test monitor-test p2-readiness-test
	@echo "audit: ok"

clean:
	find . -name "__pycache__" -type d -prune -exec rm -rf {} +
	rm -rf .quarto .Rhistory
