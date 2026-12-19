#!/usr/bin/env Rscript
# Fetch ONE WRF-SMN 4 km precipitation lead and write a small 165x165 artifact.
#
# Why one lead
#   A WRF-SMN file is ~35-38 MB. Fetching 0-6 h every cycle would add ~25-30
#   GB/month. This script downloads one lead (default f006, matching the
#   operational wrapper), extracts `PP`, converts the accumulated amount to a
#   mean hourly rate, and writes a compact JSON. It is opt-in: the server only
#   loads the artifact, it never runs this script automatically.
#
# Usage
#   Rscript scripts/fetch_wrf_smn.R --selftest
#   Rscript scripts/fetch_wrf_smn.R --fetch --lead 6
#   Rscript scripts/fetch_wrf_smn.R --fetch --lead 6 --out /tmp/wrf_smn.json
#
# Exit codes
#   0  artifact written (including "no cycle found")
#   2  bad command line
#   1  unexpected error

suppressPackageStartupMessages({
  library(jsonlite)
})

S3_BASE <- "https://smn-ar-wrf.s3.amazonaws.com"
DEFAULT_OUT <- "datos/archive/nwp/wrf_smn_latest.json"
DEFAULT_LEAD <- 6L
PY_BBOX <- c(xmin = -63.5, ymin = -28.5, xmax = -53.5, ymax = -19.0)
PY_NROW <- 165L
PY_NCOL <- 165L

cli <- list(selftest = FALSE, fetch = FALSE, lead = DEFAULT_LEAD, out = DEFAULT_OUT)

parse_args <- function(args) {
  i <- 1L
  while (i <= length(args)) {
    a <- args[[i]]
    if (a == "--selftest") {
      cli$selftest <<- TRUE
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
      cat("Usage: Rscript scripts/fetch_wrf_smn.R [--selftest|--fetch] [--lead N] [--out FILE]\n")
      quit(status = 0)
    } else {
      stop(sprintf("Unknown argument: %s", a), call. = FALSE)
    }
    i <- i + 1L
  }
  if (cli$selftest && cli$fetch) {
    stop("--selftest cannot be combined with --fetch", call. = FALSE)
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
      out[[length(out) + 1L]] <- list(ymd = strftime(d, "%Y%m%d", tz = "UTC"), hh = hh)
    }
  }
  out
}

http_status <- function(url) {
  if (!nzchar(Sys.which("curl"))) return(NA_integer_)
  out <- suppressWarnings(system2(
    "curl", c("-sS", "-I", "-o", "/dev/null", "-w", "%{http_code}", "--max-time", "30", url),
    stdout = TRUE, stderr = FALSE
  ))
  if (!length(out)) return(NA_integer_)
  suppressWarnings(as.integer(out[[1]]))
}

download_file <- function(url, dest) {
  if (!nzchar(Sys.which("curl"))) return(FALSE)
  status <- system2("curl", c(
    "-sS", "-L", "--fail", "--max-time", "300", "-o", dest, url
  ))
  identical(status, 0L) && file.exists(dest) && file.info(dest)$size > 1e6
}

select_cycle <- function(now_utc = Sys.time()) {
  for (cy in cycle_candidates(now_utc)) {
    st <- http_status(wrf_url(cy$ymd, cy$hh, cli$lead))
    if (!is.na(st) && st == 200L) return(cy)
  }
  NULL
}

template_grid <- function() {
  terra::rast(
    nrows = PY_NROW, ncols = PY_NCOL,
    ext = terra::ext(PY_BBOX["xmin"], PY_BBOX["xmax"], PY_BBOX["ymin"], PY_BBOX["ymax"]),
    crs = "EPSG:4326"
  )
}

rain_mmh_from_pp <- function(pp, lead_hours) {
  pp <- as.numeric(pp)
  if (!is.finite(lead_hours) || lead_hours <= 0) stop("lead must be positive", call. = FALSE)
  rate <- pp / lead_hours
  rate[!is.finite(rate)] <- NA_real_
  round(rate, 2)
}

write_artifact <- function(path, cycle, lead, valid, rain_mmh, rain_accum) {
  payload <- list(
    product = "wrf_smn_precip",
    schema_version = "1.0.0",
    generated_utc = fmt_utc(Sys.time()),
    source = "SMN Argentina WRF 4 km (AWS Open Data), PP accumulated over the lead",
    cycle_utc = cycle,
    valid_utc = valid,
    lead_hours = lead,
    bbox = unname(PY_BBOX[c("xmin", "ymin", "xmax", "ymax")]),
    nx = PY_NCOL,
    ny = PY_NROW,
    order = "row-major: rows north to south, columns west to east",
    rain_mmh = rain_mmh,
    rain_accum_mm = rain_accum,
    accum_hours = lead,
    note = paste(
      "PP is accumulated over the lead; rain_mmh = PP / lead. This is a 4 km",
      "deterministic prior, not a probability and not an official SMN product."
    )
  )
  dir.create(dirname(path), recursive = TRUE, showWarnings = FALSE)
  tmp <- paste0(path, ".tmp")
  jsonlite::write_json(payload, tmp, auto_unbox = TRUE, pretty = FALSE,
                       na = "null", null = "null", digits = NA)
  file.rename(tmp, path)
}

run_selftest <- function() {
  checks <- 0L
  check <- function(name, cond) {
    if (!isTRUE(cond)) stop(sprintf("selftest FAILED: %s", name), call. = FALSE)
    checks <<- checks + 1L
    cat(sprintf("  ok  %s\n", name))
  }
  check("wrf_key includes the cycle hour directory",
        identical(wrf_key("20261212", "00", 3),
                  "DATA/WRF/DET/2026/12/12/00/WRFDETAR_01H_20261212_00_003.nc"))
  check("rain_mmh_from_pp divides by the lead",
        identical(rain_mmh_from_pp(c(0, 6, 30), 3), c(0, 2, 10)))
  check("rain_mmh_from_pp keeps missing values missing",
        is.na(rain_mmh_from_pp(c(3, NA), 3)[2]))
  check("template grid is 165 x 165", terra::ncell(template_grid()) == PY_NROW * PY_NCOL)
  check("cycle candidates include today and yesterday",
        length(cycle_candidates(as.POSIXct("2026-12-12 09:00:00", tz = "UTC"))) == 4L)
  cat(sprintf("selftest: %d checks passed\n", checks))
  invisible(TRUE)
}

main <- function() {
  if (!requireNamespace("terra", quietly = TRUE)) {
    stop("terra is required for --fetch", call. = FALSE)
  }
  cy <- select_cycle()
  if (is.null(cy)) {
    write_artifact(cli$out, NULL, cli$lead, NULL, NULL, NULL)
    cat("No WRF-SMN cycle found in the last 48 h. Empty artifact written.\n")
    return(0L)
  }
  cat(sprintf("WRF-SMN cycle %s-%s-%s %sZ, lead %d h\n",
              substr(cy$ymd, 1, 4), substr(cy$ymd, 5, 6), substr(cy$ymd, 7, 8),
              cy$hh, cli$lead))
  dest <- tempfile(fileext = ".nc")
  on.exit(unlink(dest), add = TRUE)
  if (!download_file(wrf_url(cy$ymd, cy$hh, cli$lead), dest)) {
    write_artifact(cli$out, NULL, cli$lead, NULL, NULL, NULL)
    cat("Download failed; empty artifact written.\n")
    return(0L)
  }
  r <- tryCatch(terra::rast(dest), error = function(e) NULL)
  if (is.null(r)) {
    write_artifact(cli$out, NULL, cli$lead, NULL, NULL, NULL)
    cat("NetCDF could not be read; empty artifact written.\n")
    return(0L)
  }
  idx <- grep("^PP$", names(r), ignore.case = TRUE)
  if (!length(idx)) {
    write_artifact(cli$out, NULL, cli$lead, NULL, NULL, NULL)
    cat("PP variable not found; empty artifact written.\n")
    return(0L)
  }
  # The file has no classic geotransform. Read the 2D lat/lon arrays and use a
  # nearest-neighbour interpolation to the 165x165 grid; bilinear/IDW over 1.2M
  # points is unnecessary for a 4 km source resampled to ~6 km.
  lat <- tryCatch(terra::rast(paste0('NETCDF:"', dest, '":lat')), error = function(e) NULL)
  lon <- tryCatch(terra::rast(paste0('NETCDF:"', dest, '":lon')), error = function(e) NULL)
  if (is.null(lat) || is.null(lon)) {
    write_artifact(cli$out, NULL, cli$lead, NULL, NULL, NULL)
    cat("lat/lon arrays not found; empty artifact written.\n")
    return(0L)
  }
  pp <- r[[idx[1]]]
  la <- terra::values(lat, mat = FALSE)
  lo <- terra::values(lon, mat = FALSE)
  pv <- terra::values(pp, mat = FALSE)
  ok <- is.finite(la) & is.finite(lo) & is.finite(pv) &
    lo >= PY_BBOX["xmin"] - 0.5 & lo <= PY_BBOX["xmax"] + 0.5 &
    la >= PY_BBOX["ymin"] - 0.5 & la <= PY_BBOX["ymax"] + 0.5
  if (!any(ok)) {
    write_artifact(cli$out, NULL, cli$lead, NULL, NULL, NULL)
    cat("No WRF points inside the Paraguay window; empty artifact written.\n")
    return(0L)
  }
  pts <- terra::vect(
    data.frame(lon = lo[ok], lat = la[ok], pp = pv[ok]),
    geom = c("lon", "lat"), crs = "EPSG:4326"
  )
  proj <- tryCatch(
    terra::interpNear(template_grid(), pts, field = "pp", radius = 0.5, fill = NA),
    error = function(e) NULL
  )
  if (is.null(proj)) {
    write_artifact(cli$out, NULL, cli$lead, NULL, NULL, NULL)
    cat("Interpolation to the 165x165 grid failed; empty artifact written.\n")
    return(0L)
  }
  vals <- terra::values(proj, mat = FALSE)
  rain_mmh <- rain_mmh_from_pp(vals, cli$lead)
  rain_accum <- round(as.numeric(vals), 2)
  cycle_iso <- sprintf("%s-%s-%sT%s:00:00Z", substr(cy$ymd, 1, 4),
                       substr(cy$ymd, 5, 6), substr(cy$ymd, 7, 8), cy$hh)
  cycle_t <- as.POSIXct(cycle_iso, format = "%Y-%m-%dT%H:%M:%SZ", tz = "UTC")
  valid_iso <- fmt_utc(cycle_t + cli$lead * 3600)
  write_artifact(cli$out, cycle_iso, cli$lead, valid_iso, rain_mmh, rain_accum)
  cat(sprintf("PP max %.1f mm / %d h; rain_mmh max %.1f; cells %d\n",
              max(vals, na.rm = TRUE), cli$lead, max(rain_mmh, na.rm = TRUE),
              length(rain_mmh)))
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
