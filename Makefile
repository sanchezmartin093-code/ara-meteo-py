export TZ=UTC
export LC_ALL=C.UTF-8

PROJ := $(CURDIR)
CASE := auditoria/fase0_linea_base/2026-12-08

.PHONY: all check-env freeze analyze manifest hashes test seo indexnow audit clean help

all: audit

help:
	@echo "Targets: check-env freeze analyze manifest hashes test seo indexnow audit clean"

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
	Rscript scripts/analyze_goes.R

manifest:
	python3 scripts/build_manifest.py

hashes: manifest
	shasum -a 256 -c auditoria/HASHES.sha256

test:
	python3 -m unittest discover -s tests -v

seo:
	python3 scripts/verify_seo.py

indexnow:
	python3 scripts/indexnow.py

audit: check-env test hashes seo
	@echo "audit: ok"

clean:
	find . -name "__pycache__" -type d -prune -exec rm -rf {} +
	rm -rf .quarto .Rhistory
