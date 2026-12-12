#!/usr/bin/env Rscript
# Probe the SMN Argentina WRF 4 km open dataset on AWS.
#
# What it does
#   * Selects the newest published 00/12 UTC cycle by HTTP HEAD on the first
#     forecast file.
#   * Optionally downloads ONE forecast file (default lead 3 h) and reports the
#     variables, grid, and statistics for precipitation (`PP`) and soil
#     moisture (`SMOIS`).
#   * Writes a small JSON diagnostic. It never writes to datos/raw/.
#
# Why a probe and not an operational ingest
#   A single WRF-SMN file is ~35-38 MB. Fetching 0-6 h every cycle would add
#   ~25-30 GB/month, which is outside the zero-budget operating envelope. The
#   probe verifies the source and the variable names so a future subset/OPeNDAP
#   or lower-cadence integration can be designed with real evidence.
#
# Usage
#   Rscript scripts/probe_wrf_smn.R --selftest
#   Rscript scripts/probe_wrf_smn.R --probe
#   Rscript scripts/probe_wrf_smn.R --fetch --lead 3 --out /tmp/wrf_probe.json
#
# Exit codes
#   0  probe/fetch finished (including "no cycle found")
#   2  bad command line
#   1  unexpected error

suppressPackageStartupMessages({
  library(jsonlite)
})

S3_BASE <- "https://smn-ar-wrf.s3.amazonaws.com"
DEFAULT_OUT <- "datos/outputs/wrf_smn_probe.json"
DEFAULT_LEAD <- 3L
PY_BBOX <- c(xmin = -63.5, ymin = -28.5, xmax = -53.5, ymax = -19.0)
PY_NROW <- 165L
PY_NCOL <- 165L

cli <- list(
  selftest = FALSE,
  probe = FALSE,
  fetch = FALSE,
  lead = DEFAULT_LEAD,
  out = DEFAULT_OUT
)

parse_args <- function(args) {
  i <- 1L
  while (i <= length(args)) {
    a <- args[[i]]
    if (a == "--selftest") {
      cli$selftest <<- TRUE
    } else if (a == "--probe") {
      cli$probe <<- TRUE
    } else if (a == "--fetch") {
      cli$fetch <<- TRUE
    } else if (a == "--lead") {
      if (i == length(args)) stop("Missing value for --lead", call. = FALSE)
      i <- i + 1L
      cli$lead <<- as.integer(args[[i]])
    } else if (a == "--out") {
      if (i == length(args)) stop("Missing value for --out", call. = FALSE)
      i <- i + 1L
      cli$out <<- args[[i]]
    } else if (a %in% c("-h", "--help")) {
      cat("Usage: Rscript scripts/probe_wrf_smn.R [--selftest|--probe|--fetch] [--lead N] [--out FILE]\n")
      quit(status = 0)
    } else {
      stop(sprintf("Unknown argument: %s", a), call. = FALSE)
    }
    i <- i + 1L
  }
  if (cli$selftest && (cli$probe || cli$fetch)) {
    stop("--selftest cannot be combined with --probe/--fetch", call. = FALSE)
  }
  if (!is.finite(cli$lead) || cli$lead < 1L || cli$lead > 72L) {
    stop("--lead must be an integer in 1..72", call. = FALSE)
  }
  cli
}

fmt_utc <- function(t) {
  if (is.null(t) || !length(t) || !is.finite(as.numeric(t))) return(NULL)
  format(as.POSIXct(t, origin = "1970-01-01", tz = "UTC"),
         "%Y-%m-%dT%H:%M:%SZ", tz = "UTC")
}

wrf_key <- function(ymd, hh, lead) {
  sprintf("DATA/WRF/DET/%s/%s/%s/%s/WRFDETAR_01H_%s_%s_%03d.nc",
          substr(ymd, 1, 4), substr(ymd, 5, 6), substr(ymd, 7, 8), hh,
          ymd, hh, as.integer(lead))
}

wrf_url <- function(ymd, hh, lead) paste0(S3_BASE, "/", wrf_key(ymd, hh, lead))

cycle_candidates <- function(now_utc = Sys.time()) {
  now <- as.POSIXct(now_utc, tz = "UTC")
  days <- c(now, now - 86400)
  out <- list()
  for (d in days) {
    for (hh in c("12", "00")) {
      out[[length(out) + 1L]] <- list(
        ymd = strftime(d, "%Y%m%d", tz = "UTC"),
        hh = hh
      )
    }
  }
  out
}

http_status <- function(url) {
  if (!nzchar(Sys.which("curl"))) return(NA_integer_)
  out <- suppressWarnings(system2(
    "curl",
    c("-sS", "-I", "-o", "/dev/null", "-w", "%{http_code}", "--max-time", "30", url),
    stdout = TRUE, stderr = FALSE
  ))
  if (!length(out)) return(NA_integer_)
  suppressWarnings(as.integer(out[[1]]))
}

download_file <- function(url, dest) {
  if (!nzchar(Sys.which("curl"))) return(FALSE)
  status <- system2("curl", c(
    "-sS", "-L", "--fail", "--max-time", "300",
    "-o", dest, url
  ))
  identical(status, 0L) && file.exists(dest) && file.info(dest)$size > 1e6
}

pick_var <- function(names, preferred) {
  for (p in preferred) {
    hit <- grep(p, names, ignore.case = TRUE, value = TRUE)
    if (length(hit)) return(hit[[1]])
  }
  NULL
}

stat_block <- function(v) {
  v <- as.numeric(v)
  v <- v[is.finite(v)]
  if (!length(v)) {
    return(list(n = 0L, min = NULL, mean = NULL, max = NULL))
  }
  list(
    n = length(v),
    min = round(min(v), 3),
    mean = round(mean(v), 3),
    max = round(max(v), 3)
  )
}

select_cycle <- function(now_utc = Sys.time()) {
  for (cy in cycle_candidates(now_utc)) {
    st <- http_status(wrf_url(cy$ymd, cy$hh, 1L))
    if (!is.na(st) && st == 200L) return(cy)
  }
  NULL
}

probe_payload <- function(cy, lead, var_names = NULL, pp = NULL, smois = NULL,
                          file_bytes = NULL) {
  list(
    product = "wrf_smn_probe",
    schema_version = "1.0.0",
    generated_utc = fmt_utc(Sys.time()),
    source = "SMN Argentina WRF 4 km (AWS Open Data)",
    cycle_utc = if (is.null(cy)) NULL else sprintf("%s-%s-%sT%s:00:00Z",
      substr(cy$ymd, 1, 4), substr(cy$ymd, 5, 6), substr(cy$ymd, 7, 8), cy$hh),
    lead_hours = lead,
    key = if (is.null(cy)) NULL else wrf_key(cy$ymd, cy$hh, lead),
    file_bytes = file_bytes,
    variables = if (is.null(var_names)) NULL else as.list(var_names),
    precipitation = if (is.null(pp)) NULL else list(
      variable = "PP",
      unit = "mm (accumulated over the lead)",
      stats = stat_block(pp)
    ),
    soil_moisture = if (is.null(smois)) NULL else list(
      variable = "SMOIS",
      unit = "m3 m-3 (model layer)",
      stats = stat_block(smois)
    ),
    caveat = paste(
      "One ~35-38 MB file per lead. This is a probe, not an operational",
      "ingest; a subset/OPeNDAP or lower-cadence design is required before",
      "adding 0-6 h WRF-SMN to the alert pipeline."
    )
  )
}

write_json <- function(payload, out) {
  dir.create(dirname(out), recursive = TRUE, showWarnings = FALSE)
  tmp <- paste0(out, ".tmp")
  jsonlite::write_json(payload, tmp, auto_unbox = TRUE, pretty = TRUE,
                       null = "null", na = "null")
  file.rename(tmp, out)
}

run_selftest <- function() {
  checks <- 0L
  check <- function(name, cond) {
    if (!isTRUE(cond)) stop(sprintf("selftest FAILED: %s", name), call. = FALSE)
    checks <<- checks + 1L
    cat(sprintf("  ok  %s\n", name))
  }
  key <- wrf_key("20261212", "00", 3)
  check("wrf_key builds the documented S3 path",
        identical(key, "DATA/WRF/DET/2026/12/12/00/WRFDETAR_01H_20261212_00_003.nc"))
  check("wrf_url prefixes the public bucket",
        startsWith(wrf_url("20261212", "00", 3), S3_BASE))
  check("cycle_candidates contains today and yesterday 00/12",
        length(cycle_candidates(as.POSIXct("2026-12-12 09:00:00", tz = "UTC"))) == 4L)
  check("pick_var finds PP and SMOIS",
        identical(pick_var(c("T2", "PP", "SMOIS"), c("^PP$")), "PP") &&
          identical(pick_var(c("T2", "PP", "SMOIS"), c("^SMOIS$")), "SMOIS"))
  check("pick_var returns NULL when the variable is absent",
        is.null(pick_var(c("T2", "PSFC"), c("^PP$"))))
  check("stat_block ignores non-finite values",
        identical(stat_block(c(1, NA, 3))$n, 2L))
  p <- probe_payload(NULL, 3L)
  check("probe payload is schema-tagged",
        identical(p$product, "wrf_smn_probe") &&
          identical(p$schema_version, "1.0.0"))
  cat(sprintf("selftest: %d checks passed\n", checks))
  invisible(TRUE)
}

main <- function() {
  cy <- select_cycle()
  if (is.null(cy)) {
    write_json(probe_payload(NULL, cli$lead), cli$out)
    cat("No WRF-SMN cycle found in the last 48 h. Diagnostic written.\n")
    return(0L)
  }
  cat(sprintf("WRF-SMN cycle %s-%s-%s %sZ, lead %d h\n",
              substr(cy$ymd, 1, 4), substr(cy$ymd, 5, 6), substr(cy$ymd, 7, 8),
              cy$hh, cli$lead))
  if (!cli$fetch) {
    write_json(probe_payload(cy, cli$lead), cli$out)
    cat("HEAD-only probe: cycle exists. Use --fetch to inspect PP/SMOIS.\n")
    return(0L)
  }
  if (!requireNamespace("terra", quietly = TRUE)) {
    stop("terra is required for --fetch", call. = FALSE)
  }
  dest <- tempfile(fileext = ".nc")
  on.exit(unlink(dest), add = TRUE)
  ok <- download_file(wrf_url(cy$ymd, cy$hh, cli$lead), dest)
  if (!ok) {
    write_json(probe_payload(cy, cli$lead), cli$out)
    cat("Download failed; diagnostic written.\n")
    return(0L)
  }
  r <- tryCatch(terra::rast(dest), error = function(e) NULL)
  if (is.null(r)) {
    write_json(probe_payload(cy, cli$lead), cli$out)
    cat("File downloaded but terra could not read it; diagnostic written.\n")
    return(0L)
  }
  pp_name <- pick_var(names(r), c("^PP$", "^RAINC$", "^RAINNC$"))
  sm_name <- pick_var(names(r), c("^SMOIS$"))
  pp <- if (!is.null(pp_name)) terra::values(r[[pp_name]], mat = FALSE) else NULL
  sm <- if (!is.null(sm_name)) terra::values(r[[sm_name]], mat = FALSE) else NULL
  payload <- probe_payload(
    cy, cli$lead, names(r), pp, sm,
    file_bytes = unname(file.info(dest)$size)
  )
  payload$grid <- list(
    nrow = terra::nrow(r), ncol = terra::ncol(r),
    crs = terra::crs(r, describe = TRUE)$name,
    resolution_m = terra::res(r)
  )
  write_json(payload, cli$out)
  cat(sprintf("Variables: %s\n", paste(names(r), collapse = ", ")))
  if (!is.null(pp)) {
    cat(sprintf("PP stats: min %.2f mean %.2f max %.2f mm\n",
                min(pp, na.rm = TRUE), mean(pp, na.rm = TRUE), max(pp, na.rm = TRUE)))
  }
  cat(sprintf("JSON: %s\n", cli$out))
  0L
}

cli <- parse_args(commandArgs(trailingOnly = TRUE))
if (cli$selftest) {
  run_selftest()
} else {
  status <- tryCatch(main(), error = function(e) {
    cat("error:", conditionMessage(e), "\n", file = stderr())
    1L
  })
  quit(status = status)
}
