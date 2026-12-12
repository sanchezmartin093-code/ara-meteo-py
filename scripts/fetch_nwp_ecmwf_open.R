#!/usr/bin/env Rscript
# Probe ECMWF Open Data (IFS 0.25 deg and AIFS Single 0.25 deg) without
# pretending to run a full operational ingestion.
#
# What this script does with `--probe`:
#   1. Looks for the newest published cycle in the last 24 h by sending HTTP
#      HEAD requests for the small `.index` manifest of step 0.
#   2. Downloads the `.index` (tens of KB) and summarises the fields that are
#      really advertised by ECMWF for that cycle. Parameter codes are reported
#      verbatim; nothing is inferred or invented.
#   3. If terra has the GDAL GRIB driver, downloads ONE field (preferring 2 m
#      temperature) with an HTTP byte-range request, decodes it, and crops the
#      Paraguay bounding box from `config.yml`. The full step file (tens of MB)
#      is NOT downloaded: that belongs to Phase 2.
#   4. Writes a JSON report with the cycle found, URLs, fields, decode status,
#      bbox, limitations and errors.
#
# What it deliberately does not do:
#   * No multi-step, multi-level ingestion and no interpolation to a grid.
#   * No archive write under `datos/raw/` or `datos/archive/`.
#   * No claim of model calibration or skill. This is availability plumbing.
#
# Usage:
#   Rscript scripts/fetch_nwp_ecmwf_open.R --selftest
#   Rscript scripts/fetch_nwp_ecmwf_open.R --probe
#   Rscript scripts/fetch_nwp_ecmwf_open.R --probe --out /tmp/ecmwf_probe.json
#
# Exit codes:
#   0  probe finished (including "no GRIB support" and "no cycle found")
#   2  bad command line
#   1  unexpected internal error

suppressPackageStartupMessages({
  library(jsonlite)
})

# --- Constants -------------------------------------------------------------

DEFAULT_ROOT <- "https://data.ecmwf.int/forecasts"
DEFAULT_OUT <- "datos/outputs/ecmwf_open/ecmwf_open_probe.json"

# Matches `scope.bbox` in config.yml: W, S, E, N.
DEFAULT_BBOX <- c(-63.5, -30.5, -52.5, -19.5)

LOOKBACK_HOURS <- 24
CYCLE_HOURS <- 6

# IFS and AIFS are published under different model directories but share the
# same file-naming convention for the 0.25 deg tier.
MODELS <- list(
  ifs_0p25 = list(model = "ifs", label = "IFS 0.25"),
  aifs_0p25 = list(model = "aifs-single", label = "AIFS Single 0.25")
)

# Surface parameters that are cheap to fetch and meaningful for the product.
# Order matters: the first one present in the index is the decode probe.
PROBE_PARAMS <- c("2t", "10u", "10v", "msl", "sp", "tp")

# --- Small helpers ---------------------------------------------------------

`%||%` <- function(x, y) if (is.null(x) || length(x) == 0 || is.na(x[1])) y else x[1]

utc_stamp <- function(t = Sys.time()) {
  format(as.POSIXct(t, tz = "UTC"), "%Y-%m-%dT%H:%M:%SZ", tz = "UTC")
}

floor_cycle <- function(t) {
  seconds <- as.numeric(as.POSIXct(t, tz = "UTC"))
  as.POSIXct(floor(seconds / (CYCLE_HOURS * 3600)) * CYCLE_HOURS * 3600,
             origin = "1970-01-01", tz = "UTC")
}

# Newest cycle first, covering the last `hours` (inclusive).
cycle_candidates <- function(now = Sys.time(), hours = LOOKBACK_HOURS) {
  base <- floor_cycle(now)
  seq(base, base - hours * 3600, by = -CYCLE_HOURS * 3600)
}

cycle_parts <- function(cycle) {
  t <- as.POSIXct(cycle, tz = "UTC")
  list(
    ymd = format(t, "%Y%m%d", tz = "UTC"),
    hh = as.integer(format(t, "%H", tz = "UTC")),
    iso = utc_stamp(t)
  )
}

# `[ROOT]/[yyyymmdd]/[HH]z/[model]/[resol]/[stream]/
#   [yyyymmdd][HH]0000-[step][U]-[stream]-[type].[format]`
opendata_url <- function(root, cycle, model, ext = "index", step = 0L,
                         resol = "0p25", stream = "oper", type = "fc") {
  p <- cycle_parts(cycle)
  sprintf(
    "%s/%s/%02dz/%s/%s/%s/%s%02d0000-%dh-%s-%s.%s",
    sub("/+$", "", root), p$ymd, p$hh, model, resol, stream,
    p$ymd, p$hh, as.integer(step), stream, type, ext
  )
}

# Runs curl with a config file so URLs, ampersands and percent escapes are not
# interpreted by a shell. Returns stdout and the curl exit status.
run_curl <- function(cfg_lines, intern = TRUE) {
  cfg <- tempfile(fileext = ".curlrc")
  on.exit(unlink(cfg), add = TRUE)
  writeLines(cfg_lines, cfg, useBytes = TRUE)
  out <- suppressWarnings(system(
    paste("curl", "--config", shQuote(cfg)),
    intern = intern,
    ignore.stdout = !intern,
    ignore.stderr = TRUE
  ))
  status <- attr(out, "status")
  if (is.null(status)) status <- 0L
  list(output = out, exit = as.integer(status))
}

# Parses one or more header blocks (redirects) and keeps the last one.
parse_headers <- function(lines) {
  if (!length(lines)) {
    return(list(status = NA_integer_, content_length = NA_real_,
                last_modified = NA_character_, error = "empty response"))
  }
  status_idx <- grep("^HTTP/", lines)
  if (!length(status_idx)) {
    return(list(status = NA_integer_, content_length = NA_real_,
                last_modified = NA_character_, error = "no HTTP status line"))
  }
  code <- suppressWarnings(as.integer(sub(
    "^HTTP/[0-9.]+\\s+([0-9]{3}).*$", "\\1", lines[status_idx[length(status_idx)]]
  )))
  hdr <- lines[seq.int(status_idx[length(status_idx)], length(lines))]
  header <- function(name) {
    hit <- grep(paste0("^", name, ":"), hdr, ignore.case = TRUE, value = TRUE)
    if (!length(hit)) return(NA_character_)
    trimws(sub("^[^:]+:", "", hit[length(hit)]))
  }
  list(
    status = code,
    content_length = suppressWarnings(as.numeric(header("content-length"))),
    last_modified = header("last-modified"),
    error = NULL
  )
}

http_head <- function(url, timeout = 20, retries = 1) {
  res <- run_curl(c(
    sprintf('url = "%s"', url),
    "head",
    "silent",
    "show-error",
    "location",
    sprintf("max-time = %d", as.integer(timeout)),
    sprintf("retry = %d", as.integer(retries)),
    "retry-delay = 1",
    'dump-header = "-"',
    'output = "/dev/null"'
  ))
  info <- parse_headers(res$output)
  info$url <- url
  info$exit <- res$exit
  info
}

http_get <- function(url, dest, timeout = 180, retries = 2, range = NULL,
                     max_bytes = NULL) {
  cfg <- c(
    sprintf('url = "%s"', url),
    sprintf('output = "%s"', dest),
    "silent",
    "show-error",
    "location",
    sprintf("max-time = %d", as.integer(timeout)),
    sprintf("retry = %d", as.integer(retries)),
    "retry-delay = 2",
    'write-out = "%{http_code}"'
  )
  if (!is.null(range)) cfg <- c(cfg, sprintf('range = "%s"', range))
  if (!is.null(max_bytes)) cfg <- c(cfg, sprintf("max-filesize = %d", as.integer(max_bytes)))

  res <- run_curl(cfg)
  code <- suppressWarnings(as.integer(tail(res$output, 1)))
  if (!length(code)) code <- NA_integer_
  size <- if (file.exists(dest)) as.numeric(file.info(dest)$size) else 0
  ok <- identical(res$exit, 0L) && !is.na(code) && code %in% c(200L, 206L) && size > 0
  list(
    ok = ok,
    status = code,
    bytes = size,
    exit = res$exit,
    error = if (ok) NULL else {
      sprintf("curl exit %d, HTTP %s", res$exit,
              if (is.na(code)) "none" else as.character(code))
    }
  )
}

read_index <- function(path) {
  lines <- readLines(path, warn = FALSE, encoding = "UTF-8")
  lines <- trimws(lines)
  lines <- lines[nzchar(lines)]
  records <- lapply(lines, function(line) {
    tryCatch(fromJSON(line, simplifyVector = TRUE),
             error = function(e) NULL)
  })
  Filter(function(x) is.list(x) && !is.null(x$param), records)
}

summarise_index <- function(records) {
  field <- function(name) {
    vapply(records, function(r) as.character(r[[name]] %||% NA_character_),
           character(1))
  }
  levtype <- field("levtype")
  param <- field("param")
  levelist <- lapply(records, function(r) r[["levelist"]])
  levels_for <- function(lt) {
    values <- levelist[levtype == lt]
    values <- values[vapply(values, function(x) !is.null(x), logical(1))]
    out <- suppressWarnings(as.integer(unlist(values)))
    sort(unique(out[!is.na(out)]))
  }

  list(
    n_fields = length(records),
    params = sort(unique(param)),
    n_params = length(unique(param)),
    levtypes = sort(unique(levtype)),
    fields_by_levtype = as.list(table(levtype)),
    surface_params = sort(unique(param[levtype == "sfc"])),
    pressure_levels_hpa = levels_for("pl"),
    soil_levels = levels_for("sol")
  )
}

pick_probe_field <- function(records, prefer = PROBE_PARAMS) {
  for (p in prefer) {
    hits <- Filter(function(r) {
      identical(as.character(r$param), p) &&
        identical(as.character(r$levtype), "sfc")
    }, records)
    if (!length(hits)) next
    lens <- vapply(hits, function(r) as.numeric(r[["_length"]] %||% NA_real_), 0)
    ok <- which(!is.na(lens) & lens > 200 & lens < 5e6)
    idx <- if (length(ok)) ok[1] else 1L
    return(list(
      param = p,
      levtype = "sfc",
      offset = as.numeric(hits[[idx]][["_offset"]]),
      length = as.numeric(hits[[idx]][["_length"]])
    ))
  }
  NULL
}

grib_capability <- function() {
  out <- list(
    terra_available = requireNamespace("terra", quietly = TRUE),
    terra_version = NA_character_,
    gdal_version = NA_character_,
    grib_driver = FALSE,
    eccodes_cli = character(0),
    notes = character(0)
  )
  if (!out$terra_available) {
    out$notes <- c(out$notes, "R package terra is not installed")
    return(out)
  }
  out$terra_version <- tryCatch(
    as.character(utils::packageVersion("terra")),
    error = function(e) NA_character_
  )
  out$gdal_version <- tryCatch(
    as.character(terra::gdal()),
    error = function(e) NA_character_
  )
  drivers <- tryCatch(terra::gdal(drivers = TRUE), error = function(e) NULL)
  if (!is.null(drivers) && all(c("name", "raster") %in% names(drivers))) {
    row <- drivers[drivers$name == "GRIB", , drop = FALSE]
    out$grib_driver <- nrow(row) > 0 && isTRUE(row$raster[1])
  }
  which_eccodes <- Sys.which(c("grib_ls", "codes_info", "grib_dump"))
  out$eccodes_cli <- unname(which_eccodes[nzchar(which_eccodes)])
  if (!out$grib_driver) {
    out$notes <- c(out$notes,
      "GDAL GRIB raster driver not available in terra")
  }
  if (!length(out$eccodes_cli)) {
    out$notes <- c(out$notes,
      "ecCodes command-line tools (grib_ls/codes_info) not found")
  }
  out
}

# Decodes a single-field GRIB file and crops the Paraguay bbox. Returns a
# compact report; errors are returned, not thrown, so the probe never fails
# just because one field cannot be read.
decode_grib <- function(path, bbox) {
  tryCatch({
    r <- terra::rast(path)
    rotated <- FALSE
    e <- terra::ext(r)
    # Some AIFS/IFS grids arrive as 0..360. Rotate before cropping with the
    # negative longitudes used in config.yml.
    if (isTRUE(e$xmax > 180)) {
      r <- terra::rotate(r)
      rotated <- TRUE
    }
    target <- terra::ext(bbox[1], bbox[3], bbox[2], bbox[4])
    subset <- terra::crop(r, target)
    vals <- if (terra::ncell(subset) > 0) {
      as.numeric(terra::values(subset, mat = FALSE))
    } else numeric(0)
    vals <- vals[is.finite(vals)]
    stats <- if (length(vals)) {
      list(
        n_cells = length(vals),
        min = min(vals),
        mean = mean(vals),
        max = max(vals)
      )
    } else NULL
    list(
      ok = TRUE,
      bands = as.integer(terra::nlyr(r)),
      variables = as.character(names(r)),
      units = tryCatch(as.character(terra::units(r)), error = function(e) NA_character_),
      source_extent = unname(as.vector(e)),
      rotated_from_0_360 = rotated,
      subset = stats,
      error = NULL
    )
  }, error = function(e) {
    list(ok = FALSE, bands = NA_integer_, variables = character(0),
         units = character(0), subset = NULL, error = conditionMessage(e))
  })
}

write_report <- function(report, out) {
  dir.create(dirname(out), recursive = TRUE, showWarnings = FALSE)
  tmp <- paste0(out, ".tmp")
  writeLines(
    toJSON(report, auto_unbox = TRUE, pretty = TRUE, null = "null", na = "null"),
    tmp, useBytes = TRUE
  )
  if (!file.rename(tmp, out)) {
    file.copy(tmp, out, overwrite = TRUE)
    unlink(tmp)
  }
  invisible(out)
}

# --- Probe ----------------------------------------------------------------

probe_model <- function(root, key, spec, candidates, timeout = 20) {
  attempts <- list()
  chosen <- NULL
  for (cy in candidates) {
    url <- opendata_url(root, cy, spec$model, ext = "index")
    h <- http_head(url, timeout = timeout, retries = 1)
    attempts[[length(attempts) + 1]] <- list(
      cycle_utc = utc_stamp(cy),
      url = url,
      http_status = h$status,
      available = identical(h$status, 200L)
    )
    if (identical(h$status, 200L)) {
      chosen <- list(cycle = cy, index_url = url, index_head = h)
      break
    }
  }

  out <- list(
    model = spec$model,
    label = spec$label,
    available = !is.null(chosen),
    cycle_utc = if (is.null(chosen)) NA_character_ else utc_stamp(chosen$cycle),
    index_url = if (is.null(chosen)) NA_character_ else chosen$index_url,
    index_bytes = if (is.null(chosen)) NA_real_ else chosen$index_head$content_length,
    index_last_modified = if (is.null(chosen)) NA_character_ else chosen$index_head$last_modified,
    grib_url = NA_character_,
    grib_bytes = NA_real_,
    attempts = attempts,
    index = NULL,
    errors = character(0)
  )

  if (is.null(chosen)) return(out)

  grib_url <- opendata_url(root, chosen$cycle, spec$model, ext = "grib2")
  gh <- http_head(grib_url, timeout = timeout, retries = 1)
  out$grib_url <- grib_url
  out$grib_bytes <- gh$content_length
  if (!identical(gh$status, 200L)) {
    out$errors <- c(out$errors,
      sprintf("GRIB step-0 HEAD returned HTTP %s", gh$status))
  }

  index_file <- tempfile(pattern = paste0("ecmwf_", key, "_"), fileext = ".index")
  got <- http_get(chosen$index_url, index_file, timeout = 60, retries = 2,
                  max_bytes = 2e6)
  if (got$ok) {
    records <- read_index(index_file)
    if (length(records)) {
      out$index <- summarise_index(records)
      out$index$bytes <- got$bytes
      out$index$records <- records
    } else {
      out$errors <- c(out$errors, "index downloaded but contained no parseable records")
    }
  } else {
    out$errors <- c(out$errors,
      paste0("index download failed: ", got$error))
  }
  out
}

run_probe <- function(root, out, bbox) {
  started <- Sys.time()
  candidates <- cycle_candidates(started)
  errors <- character(0)
  limitations <- c(
    "probe scope: step 0 and at most one surface field; this is not an operational ingestion",
    "full step files were inventoried with HTTP HEAD but not downloaded (Phase 2)",
    "only the 0.25 degree tier was checked; the 0.1 degree tier was not",
    "no bias, skill or station comparison was performed"
  )

  models <- list()
  index_records <- list()
  for (key in names(MODELS)) {
    m <- probe_model(root, key, MODELS[[key]], candidates)
    index_records[[key]] <- m$index$records
    if (!is.null(m$index)) m$index$records <- NULL
    models[[key]] <- m
  }

  statuses <- unlist(lapply(models, function(m) {
    vapply(m$attempts, function(a) a$http_status %||% NA_integer_, integer(1))
  }), use.names = FALSE)
  network_reachable <- any(!is.na(statuses))

  # Keep only summaries; the raw index records are used for the decode probe but
  # are not serialised (they are large and redundant).
  available <- names(Filter(function(m) isTRUE(m$available), models))

  grib_cap <- grib_capability()
  if (!grib_cap$grib_driver) {
    limitations <- c(limitations,
      "terra/GDAL GRIB driver unavailable: GRIB decoding and the Paraguay subset were skipped")
  } else if (!length(grib_cap$eccodes_cli)) {
    limitations <- c(limitations,
      "ecCodes CLI (grib_ls/codes_info) not found; GDAL GRIB was used for the decode")
  }

  primary <- if ("ifs_0p25" %in% available) "ifs_0p25" else
    if (length(available)) available[[1]] else NA_character_

  grib_report <- list(
    attempted = FALSE,
    ok = FALSE,
    field = NA_character_,
    bytes = NA_real_,
    download_scope = NA_character_,
    full_step_downloaded = FALSE,
    full_step_bytes = NA_real_,
    error = NULL
  )

  if (!is.na(primary)) {
    m <- models[[primary]]
    records <- index_records[[primary]]

    field <- if (is.null(records)) NULL else pick_probe_field(records)
    grib_report$full_step_bytes <- m$grib_bytes

    if (!is.null(field) && grib_cap$grib_driver) {
      grib_report$attempted <- TRUE
      grib_report$field <- field$param
      grib_report$download_scope <- "single_field_http_byte_range"
      grib_report$bytes <- field$length

      dest <- tempfile(pattern = "ecmwf_probe_", fileext = ".grib2")
      range <- sprintf("%.0f-%.0f", field$offset, field$offset + field$length - 1)
      got <- http_get(m$grib_url, dest, timeout = 180, retries = 2,
                      range = range, max_bytes = field$length + 4096)
      if (got$ok) {
        decoded <- decode_grib(dest, bbox)
        grib_report$ok <- isTRUE(decoded$ok)
        grib_report$bands <- decoded$bands
        grib_report$variables <- decoded$variables
        grib_report$units <- decoded$units
        grib_report$source_extent <- decoded$source_extent
        grib_report$rotated_from_0_360 <- decoded$rotated_from_0_360
        grib_report$subset <- decoded$subset
        grib_report$error <- decoded$error
        if (!isTRUE(decoded$ok)) {
          limitations <- c(limitations,
            paste0("GRIB field downloaded but not decoded: ", decoded$error))
        } else if (is.null(decoded$subset)) {
          limitations <- c(limitations,
            "GRIB decoded but the Paraguay bbox produced no cells")
        }
      } else {
        grib_report$error <- got$error
        limitations <- c(limitations,
          paste0("byte-range field download failed: ", got$error))
      }
      unlink(dest)
    } else if (is.null(field)) {
      limitations <- c(limitations,
        "no preferred surface field (2t/10u/10v/msl/sp/tp) found in the index")
    } else {
      grib_report$field <- field$param
      grib_report$download_scope <- "skipped_no_grib_driver"
      grib_report$bytes <- field$length
    }

    if (is.null(m$index)) {
      limitations <- c(limitations,
        "index manifest unavailable; field inventory not reported")
    }
  } else if (!network_reachable) {
    limitations <- c(limitations,
      "network unreachable; no ECMWF cycle could be checked")
  } else {
    limitations <- c(limitations,
      "no ECMWF Open Data cycle found in the last 24 h (404 on every candidate)")
  }

  for (key in names(models)) {
    if (length(models[[key]]$errors)) {
      errors <- c(errors, paste0(key, ": ", models[[key]]$errors))
    }
  }

  status <- if (!network_reachable) {
    "network_unavailable"
  } else if (!length(available)) {
    "no_cycles_found"
  } else if (isTRUE(grib_report$ok)) {
    "probe_decoded"
  } else if (isTRUE(grib_report$attempted)) {
    "probe_decode_failed"
  } else {
    "probe_manifest_only"
  }

  report <- list(
    generated_utc = utc_stamp(started),
    elapsed_seconds = round(as.numeric(difftime(Sys.time(), started, units = "secs")), 2),
    script = "scripts/fetch_nwp_ecmwf_open.R",
    mode = "probe",
    status = status,
    root = root,
    lookback_hours = LOOKBACK_HOURS,
    cycle_hours = CYCLE_HOURS,
    bbox_wsen = bbox,
    network = list(
      reachable = network_reachable,
      head_attempts = length(statuses),
      head_failures = sum(is.na(statuses))
    ),
    terra = grib_cap[c("terra_available", "terra_version", "gdal_version",
                       "grib_driver", "eccodes_cli", "notes")],
    models = models,
    primary_model = primary,
    grib_decode = grib_report,
    limitations = limitations,
    errors = errors
  )
  report
}

# --- Selftest (no network) -------------------------------------------------

selftest <- function() {
  root <- "https://data.ecmwf.int/forecasts"
  cy <- as.POSIXct("2026-12-11 18:00:00", tz = "UTC")

  expect <- paste0(
    root, "/20261211/18z/ifs/0p25/oper/",
    "20261211180000-0h-oper-fc.index"
  )
  stopifnot(identical(opendata_url(root, cy, "ifs"), expect))
  stopifnot(identical(
    opendata_url(root, cy, "aifs-single", ext = "grib2"),
    paste0(root, "/20261211/18z/aifs-single/0p25/oper/",
           "20261211180000-0h-oper-fc.grib2")
  ))

  candidates <- cycle_candidates(as.POSIXct("2026-12-11 13:37:00", tz = "UTC"))
  stopifnot(length(candidates) == 5)
  stopifnot(identical(format(candidates[1], "%Y-%m-%dT%H:%MZ", tz = "UTC"),
                      "2026-12-11T12:00Z"))
  stopifnot(identical(format(candidates[5], "%Y-%m-%dT%H:%MZ", tz = "UTC"),
                      "2026-12-10T12:00Z"))
  stopifnot(all(diff(as.numeric(candidates)) == -6 * 3600))

  sample_lines <- c(
    '{"date":"20261211","time":"1800","stream":"oper","levtype":"sfc","step":"0","param":"2t","_offset":0,"_length":319270}',
    '{"date":"20261211","time":"1800","stream":"oper","levtype":"pl","step":"0","levelist":"850","param":"t","_offset":319270,"_length":1000}',
    '{"date":"20261211","time":"1800","stream":"oper","levtype":"sol","step":"0","levelist":"2","param":"st","_offset":320270,"_length":900}'
  )
  idx <- tempfile(fileext = ".index")
  writeLines(sample_lines, idx)
  records <- read_index(idx)
  stopifnot(length(records) == 3)
  summary <- summarise_index(records)
  stopifnot(identical(summary$params, c("2t", "st", "t")))
  stopifnot(identical(summary$pressure_levels_hpa, 850L))
  stopifnot(identical(summary$soil_levels, 2L))
  stopifnot(identical(summary$surface_params, "2t"))
  stopifnot(summary$n_fields == 3, summary$n_params == 3)

  field <- pick_probe_field(records)
  stopifnot(identical(field$param, "2t"))
  stopifnot(field$length == 319270)

  hdr <- c(
    "HTTP/1.1 302 Found",
    "Location: /x",
    "",
    "HTTP/1.1 200 OK",
    "Content-Type: application/json",
    "Content-Length: 41917",
    "Last-Modified: Sat, 12 Dec 2026 00:27:00 GMT",
    ""
  )
  parsed <- parse_headers(hdr)
  stopifnot(parsed$status == 200L, parsed$content_length == 41917)
  stopifnot(grepl("2026", parsed$last_modified))
  stopifnot(is.na(parse_headers(character(0))$status))

  report <- list(
    selftest = TRUE,
    generated_utc = utc_stamp(cy),
    bbox_wsen = DEFAULT_BBOX
  )
  out <- tempfile(fileext = ".json")
  write_report(report, out)
  stopifnot(file.exists(out))
  roundtrip <- fromJSON(out)
  stopifnot(isTRUE(roundtrip$selftest))

  cat("ecmwf open data selftest: OK\n")
  invisible(TRUE)
}

# --- CLI -------------------------------------------------------------------

args <- commandArgs(trailingOnly = TRUE)
has_flag <- function(flag) flag %in% args

usage <- function() {
  cat(
    "Usage: Rscript scripts/fetch_nwp_ecmwf_open.R [--probe | --selftest] [--out FILE]\n",
    "  --probe     check cycles/fields over the network (default output in datos/outputs)\n",
    "  --selftest  offline checks of URL building, index parsing and JSON writing\n",
    "  --out FILE  report path (default: ", DEFAULT_OUT, ")\n",
    sep = ""
  )
}

main <- function() {
  out <- DEFAULT_OUT
  out_idx <- match("--out", args)
  if (!is.na(out_idx)) {
    if (out_idx == length(args) || startsWith(args[[out_idx + 1]], "--")) {
      usage()
      quit(status = 2L)
    }
    out <- args[[out_idx + 1]]
  }
  unknown <- setdiff(args, c("--probe", "--selftest", "--out", out))
  if (length(unknown)) {
    usage()
    quit(status = 2L)
  }
  if (has_flag("--selftest")) {
    selftest()
    return(invisible(NULL))
  }
  if (!has_flag("--probe")) {
    usage()
    quit(status = 2L)
  }

  root <- Sys.getenv("ECMWF_OPEN_ROOT", unset = DEFAULT_ROOT)
  bbox <- DEFAULT_BBOX
  report <- run_probe(root, out, bbox)
  path <- write_report(report, out)

  cat("ECMWF Open Data probe:", report$generated_utc, "\n")
  cat("  status:", report$status, "| network:",
      if (isTRUE(report$network$reachable)) "reachable" else "unreachable", "\n")
  for (key in names(report$models)) {
    m <- report$models[[key]]
    if (isTRUE(m$available)) {
      cat(sprintf("  %s: cycle %s | index %.0f B | step-0 %.0f B\n",
                  m$label, m$cycle_utc,
                  m$index_bytes %||% NA_real_, m$grib_bytes %||% NA_real_))
      if (!is.null(m$index)) {
        cat(sprintf("    fields %d | params %d | levtypes %s\n",
                    m$index$n_fields, m$index$n_params,
                    paste(m$index$levtypes, collapse = ",")))
      }
    } else {
      cat(sprintf("  %s: no cycle in the last %d h\n", m$label, LOOKBACK_HOURS))
    }
  }
  g <- report$grib_decode
  if (isTRUE(g$ok)) {
    cells <- if (is.null(g$subset)) NA_integer_ else g$subset$n_cells
    cat(sprintf("  GRIB: %s decoded (%s bytes); subset %d cells",
                g$field, format(g$bytes, scientific = FALSE), cells))
    if (!is.null(g$subset)) {
      cat(sprintf(" | min %.2f mean %.2f max %.2f %s",
                  g$subset$min, g$subset$mean, g$subset$max,
                  g$units %||% ""))
    }
    cat("\n")
  } else if (isTRUE(g$attempted)) {
    cat("  GRIB: attempted but not decoded:", g$error %||% "unknown error", "\n")
  } else {
    cat("  GRIB: skipped (no GRIB driver or no field selected)\n")
  }
  if (length(report$limitations)) {
    cat("  limitations:\n")
    for (msg in report$limitations) cat("    -", msg, "\n")
  }
  if (length(report$errors)) {
    cat("  errors:\n")
    for (msg in report$errors) cat("    -", msg, "\n")
  }
  cat("  report:", path, "\n")
  invisible(NULL)
}

tryCatch(
  main(),
  error = function(e) {
    message("ERROR: ", conditionMessage(e))
    quit(status = 1L)
  }
)
