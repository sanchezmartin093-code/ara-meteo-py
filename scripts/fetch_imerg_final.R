#!/usr/bin/env Rscript
# Fetch one GPM IMERG Final daily field and write a compact Paraguay grid.
#
# IMERG Final is an independent areal truth source for post-season verification,
# not an operational trigger: the Final run lags about 3.5 months.
#
# Credentials
#   NASA GES DISC requires an Earthdata login. Set:
#     EARTHDATA_USERNAME=...
#     EARTHDATA_PASSWORD=...
#   The script writes a temporary netrc (mode 0600) and never prints the password.
#
# Usage
#   Rscript scripts/fetch_imerg_final.R --selftest
#   Rscript scripts/fetch_imerg_final.R --fetch --date 2026-09-15
#   Rscript scripts/fetch_imerg_final.R --fetch --date 2026-09-15 --out /tmp/imerg.json
#
# Exit codes
#   0  artifact written
#   2  bad command line / missing credentials
#   1  unexpected error

suppressPackageStartupMessages({
  library(jsonlite)
})

BASE <- "https://gpm1.gesdisc.eosdis.nasa.gov/data/GPM_L3/GPM_3IMERGDF.07"
PY_BBOX <- c(xmin = -63.5, ymin = -28.5, xmax = -53.5, ymax = -19.0)
PY_NROW <- 165L
PY_NCOL <- 165L
DEFAULT_OUT <- "datos/archive/truth/imerg_final_latest.json"

cli <- list(selftest = FALSE, fetch = FALSE, date = NULL, out = DEFAULT_OUT)

parse_args <- function(args) {
  i <- 1L
  while (i <= length(args)) {
    a <- args[[i]]
    if (a == "--selftest") {
      cli$selftest <<- TRUE
    } else if (a == "--fetch") {
      cli$fetch <<- TRUE
    } else if (a == "--date") {
      if (i == length(args)) stop("Missing value for --date", call. = FALSE)
      i <- i + 1L
      cli$date <<- args[[i]]
    } else if (a == "--out") {
      if (i == length(args)) stop("Missing value for --out", call. = FALSE)
      i <- i + 1L
      cli$out <<- args[[i]]
    } else if (a %in% c("-h", "--help")) {
      cat("Usage: Rscript scripts/fetch_imerg_final.R [--selftest|--fetch] [--date YYYY-MM-DD] [--out FILE]\n")
      quit(status = 0)
    } else {
      stop(sprintf("Unknown argument: %s", a), call. = FALSE)
    }
    i <- i + 1L
  }
  if (cli$selftest && cli$fetch) stop("--selftest cannot be combined with --fetch", call. = FALSE)
  if (cli$fetch && is.null(cli$date)) stop("--fetch requires --date YYYY-MM-DD", call. = FALSE)
  cli
}

fmt_utc <- function(t) {
  if (is.null(t) || !length(t) || !is.finite(as.numeric(t))) return(NULL)
  format(as.POSIXct(t, origin = "1970-01-01", tz = "UTC"),
         "%Y-%m-%dT%H:%M:%SZ", tz = "UTC")
}

parse_date <- function(x) {
  if (is.null(x) || !nzchar(x)) return(NULL)
  d <- tryCatch(as.Date(x), error = function(e) NA)
  if (is.na(d)) NULL else d
}

imerg_url <- function(d) {
  ymd <- format(d, "%Y%m%d")
  sprintf(
    "%s/%s/%s/3B-DAY.MS.MRG.3IMERG.%s-S000000-E235959.V07B.nc4",
    BASE, format(d, "%Y"), format(d, "%m"), ymd
  )
}

imerg_local_name <- function(d) {
  sprintf("imerg_final_%s.nc4", format(d, "%Y%m%d"))
}

template_grid <- function() {
  terra::rast(
    nrows = PY_NROW, ncols = PY_NCOL,
    ext = terra::ext(PY_BBOX["xmin"], PY_BBOX["xmax"], PY_BBOX["ymin"], PY_BBOX["ymax"]),
    crs = "EPSG:4326"
  )
}

credentials <- function() {
  user <- Sys.getenv("EARTHDATA_USERNAME", "")
  pass <- Sys.getenv("EARTHDATA_PASSWORD", "")
  if (!nzchar(user) || !nzchar(pass)) return(NULL)
  list(user = user, pass = pass)
}

download_imerg <- function(url, dest, creds) {
  if (!nzchar(Sys.which("curl"))) stop("curl is required", call. = FALSE)
  netrc <- tempfile(fileext = ".netrc")
  on.exit(unlink(netrc), add = TRUE)
  writeLines(
    c(
      "machine urs.earthdata.nasa.gov login %s password %s",
      "machine gpm1.gesdisc.eosdis.nasa.gov login %s password %s"
    ) |> sprintf(creds$user, creds$pass),
    netrc
  )
  Sys.chmod(netrc, mode = "0600")
  status <- system2("curl", c(
    "-sS", "-L", "--fail", "--max-time", "300",
    "--netrc-file", netrc, "-o", dest, url
  ))
  identical(status, 0L) && file.exists(dest) && file.info(dest)$size > 1e5
}

read_precip <- function(path) {
  r <- terra::rast(path)
  idx <- grep("precipitation", names(r), ignore.case = TRUE)
  if (!length(idx)) stop("precipitation variable not found", call. = FALSE)
  r[[idx[1]]]
}

write_artifact <- function(path, d, values, raw_values, meta = list()) {
  payload <- c(
    list(
      product = "imerg_final_daily",
      schema_version = "1.0.0",
      generated_utc = fmt_utc(Sys.time()),
      date = format(d, "%Y-%m-%d"),
      source = "NASA GPM IMERG Final V07B daily (GES DISC)",
      bbox = unname(PY_BBOX[c("xmin", "ymin", "xmax", "ymax")]),
      nx = PY_NCOL,
      ny = PY_NROW,
      order = "row-major: rows north to south, columns west to east",
      precip_mm = round(as.numeric(values), 2),
      raw_precip_mm = round(as.numeric(raw_values), 2),
      note = paste(
        "Daily IMERG Final accumulation for post-season verification;",
        "Final lags about 3.5 months and is not an operational trigger."
      )
    ),
    meta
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
  d <- as.Date("2026-09-15")
  check("imerg_url builds the daily Final URL",
        grepl("2026/09/3B-DAY.MS.MRG.3IMERG.20260915-S000000-E235959.V07B.nc4$",
              imerg_url(d)))
  check("imerg_local_name is stable",
        identical(imerg_local_name(d), "imerg_final_20260915.nc4"))
  check("template is 165x165", terra::ncell(template_grid()) == PY_NROW * PY_NCOL)
  check("parse_date rejects garbage", is.null(parse_date("not-a-date")))
  check("credentials are absent by default",
        is.null(credentials()) || nzchar(Sys.getenv("EARTHDATA_USERNAME")))
  cat(sprintf("selftest: %d checks passed\n", checks))
  invisible(TRUE)
}

main <- function() {
  if (!requireNamespace("terra", quietly = TRUE)) stop("terra is required", call. = FALSE)
  d <- parse_date(cli$date)
  if (is.null(d)) stop("--date must be YYYY-MM-DD", call. = FALSE)
  creds <- credentials()
  if (is.null(creds)) {
    cat("Missing EARTHDATA_USERNAME/EARTHDATA_PASSWORD; no request made.\n")
    return(2L)
  }
  dest <- tempfile(fileext = ".nc4")
  on.exit(unlink(dest), add = TRUE)
  if (!download_imerg(imerg_url(d), dest, creds)) {
    stop("IMERG download failed (check credentials and date availability)", call. = FALSE)
  }
  r <- read_precip(dest)
  raw <- terra::values(r, mat = FALSE)
  proj <- terra::resample(r, template_grid(), method = "bilinear")
  values <- terra::values(proj, mat = FALSE)
  write_artifact(cli$out, d, values, raw, list(
    raw_n = sum(is.finite(raw)),
    raw_max_mm = if (any(is.finite(raw))) max(raw, na.rm = TRUE) else NULL
  ))
  cat(sprintf("IMERG %s: max %.1f mm/day; JSON %s\n",
              format(d), max(values, na.rm = TRUE), cli$out))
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
