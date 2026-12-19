#!/usr/bin/env Rscript
# Probe or minimally fetch ECMWF Open Data (IFS and AIFS Single, 0.25 deg;
# IFS 0.1 deg surface split) without pretending to run a full operational
# ingestion.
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
# What this script does with `--fetch` (minimal operational mode):
#   1. Picks the newest published cycle of the selected model in the last 24 h,
#      as in `--probe`. `--model` is `ifs` (default) or `aifs`; AIFS is read
#      from `aifs-single/0p25/oper`, IFS from `ifs/0p25/oper`.
#   2. For every requested lead (`--leads`, default 0,3,6; accepted range
#      0..48 h) and for a small fixed field set (`2t`, `10u`, `10v`, `msl`,
#      `10fg`, `mucape`, `tp`) downloads ONLY the GRIB message of that field
#      with an HTTP byte-range request driven by the per-step index
#      `_offset`/`_length`. Each lead uses the step of the same number; there
#      is no temporal interpolation, and a step without its own index is
#      recorded as `lead_missing`.
#   3. Decodes with terra/GDAL, crops `[-63.5, -28.5, -53.5, -19.0]`,
#      resamples bilinearly to the 165 x 165 national grid and writes the
#      arrays in row-major north-to-south order.
#   4. Converts units explicitly and records both `unit_reported` and
#      `unit_assumed`; it never silently invents a unit.
#   5. Writes an immutable per-model/resolution/cycle/lead snapshot under
#      `--archive-dir` (default `datos/archive/nwp/ecmwf_open/`), records its
#      SHA-256 in `ecmwf_open_manifest.jsonl` and never overwrites an existing
#      snapshot.
#   6. Writes the model-specific latest artifact (`.../ecmwf_open_latest.json`
#      for IFS 0.25, `.../ecmwf_open_<model>_<resolution>_latest.json`
#      otherwise) for the highest lead that produced at least one field, and
#      exits 0 even when there is no GRIB decoder, no cycle or one lead/field
#      fails: the JSON becomes a diagnostic artifact so `make audit` is never
#      broken.
#   7. Applies a deterministic retention rule (`--keep-runs`, default 8): the
#      `N` newest cycles are kept, older snapshots and manifest lines are
#      removed only after the current run has been appended, and the current
#      cycle is never pruned.
#
# AIFS does not publish `10fg`, `mucape` or `tprate`. The script never invents
# them: those fields are written with status `missing_in_index` and `null`
# values. AIFS 0.25 was verified to publish 6-hourly steps only, so a 3 h lead
# is honestly reported as `lead_missing` instead of being interpolated.
#
# `--resolution 0p1` uses the IFS 0.1 deg `-sfc` split file, which contains all
# seven surface fields. The `-pl` split is deliberately not read because this
# fetch mode has no pressure-level fields. AIFS has no 0.1 deg tier, so
# `--model aifs --resolution 0p1` is rejected. 0.25 deg remains the priority.
#
# What this script does with `--bias` (model-to-model only):
#   1. Reads the ECMWF latest artifact (plus the per-cycle snapshots when the
#      archive directory is present) and `datos/archive/nwp/gfs_live_latest.json`.
#   2. Compares common fields on the same 165 x 165 national grid per lead:
#      `msl`/`qnh_hpa`, `10fg`/`gust_kmh`, `mucape`/`cape_jkg` and, only when
#      the ECMWF unit is verified as mm, `tp`/`rain_mmh`.
#   3. Reports mean bias (ECMWF minus GFS), MAE, RMSE, correlation and the
#      number of valid cells per field and lead. This is a disagreement between
#      two models, NOT validation against observations or station truth.
#
# What this script deliberately does not do:
#   * No multi-level ingestion, no ensemble and no pressure-level fields.
#   * AIFS falls back to `missing_in_index`/`null` for gusts, CAPE and tprate:
#     nothing is derived or substituted from another model.
#   * The archive is only a local rolling snapshot cache, not a long-term
#     archive, and no bias or skill validation against stations is performed.
#   * `--bias` is model-to-model only; it is not a verification against truth.
#   * The fetched JSON is not consumed by `clima-server` or the alert engine.
#
# Usage:
#   Rscript scripts/fetch_nwp_ecmwf_open.R --selftest
#   Rscript scripts/fetch_nwp_ecmwf_open.R --probe
#   Rscript scripts/fetch_nwp_ecmwf_open.R --probe --out /tmp/ecmwf_probe.json
#   Rscript scripts/fetch_nwp_ecmwf_open.R --fetch
#   Rscript scripts/fetch_nwp_ecmwf_open.R --fetch --leads 0,3 --out /tmp/ecmwf_multi
#   Rscript scripts/fetch_nwp_ecmwf_open.R --fetch --model aifs --leads 0,6
#   Rscript scripts/fetch_nwp_ecmwf_open.R --fetch --leads 0,6,12,24,48
#   Rscript scripts/fetch_nwp_ecmwf_open.R --fetch --resolution 0p1 --leads 0,3
#   Rscript scripts/fetch_nwp_ecmwf_open.R --fetch --archive-dir /tmp/ecmwf_archive
#   Rscript scripts/fetch_nwp_ecmwf_open.R --fetch --keep-runs 8
#   Rscript scripts/fetch_nwp_ecmwf_open.R --bias --out /tmp/ecmwf_bias.json
#
# Exit codes:
#   0  probe/fetch/bias finished (including "no GRIB support", "no cycle found",
#      a missing artifact and "no comparable fields")
#   2  bad command line
#   1  unexpected internal error

suppressPackageStartupMessages({
  library(jsonlite)
})

# --- Constants -------------------------------------------------------------

DEFAULT_ROOT <- "https://data.ecmwf.int/forecasts"
DEFAULT_OUT <- "datos/outputs/ecmwf_open/ecmwf_open_probe.json"

# Minimal operational mode (`--fetch`): one cycle, multiple leads, fixed field set.
DEFAULT_FETCH_OUT <- "datos/archive/nwp/ecmwf_open_latest.json"
DEFAULT_FETCH_LEADS <- c(0L, 3L, 6L)
MAX_LEAD_HOURS <- 48L
DEFAULT_MODEL <- "ifs"
DEFAULT_RESOLUTION <- "0p25"
MODEL_KEYS <- c("ifs", "aifs")
RESOLUTIONS <- c("0p25", "0p1")
DEFAULT_ARCHIVE_DIR <- "datos/archive/nwp/ecmwf_open"
DEFAULT_ARCHIVE_MANIFEST <- "ecmwf_open_manifest.jsonl"
DEFAULT_KEEP_RUNS <- 8L
DEFAULT_FETCH_BBOX <- c(-63.5, -28.5, -53.5, -19.0)  # W, S, E, N (config.yml)
TARGET_NX <- 165L
TARGET_NY <- 165L
FETCH_FIELDS <- c("2t", "10u", "10v", "msl", "10fg", "mucape", "tp")
FETCH_LICENSE <- "CC BY 4.0"
FETCH_ATTRIBUTION <- "Contains modified ECMWF IFS/AIFS data (CC BY 4.0)."

# Model profiles. `path` is the model directory inside the ECMWF Open Data
# tree. `absent_fields` is authoritative: a parameter listed there is written
# as `missing_in_index`/`null` even if a future index were to advertise it by
# mistake. `aifs` has no 0.1 deg tier at the verified endpoint.
MODEL_SPECS <- list(
  ifs = list(
    key = "ifs",
    path = "ifs",
    label = "IFS",
    resolutions = c("0p25", "0p1"),
    absent_fields = character(0),
    absent_reasons = list()
  ),
  aifs = list(
    key = "aifs",
    path = "aifs-single",
    label = "AIFS Single",
    resolutions = c("0p25"),
    absent_fields = c("10fg", "mucape", "tprate"),
    absent_reasons = list(
      `10fg` = "AIFS does not publish 10 m wind gusts (10fg)",
      mucape = "AIFS does not publish CAPE (mucape)",
      tprate = "AIFS does not publish total precipitation rate (tprate)"
    )
  )
)

# Snapshot names always carry model and resolution so IFS/AIFS (and 0.25/0.1)
# never collide. Names written before this convention had no prefix; they are
# still recognised as IFS 0.25 by snapshot_parts().
SNAPSHOT_PATTERN <- "^ecmwf_open_([a-z0-9]+_0p[0-9]+_)?[0-9]{8}T[0-9]{4}Z_[0-9]{3}h\\.json$"
SNAPSHOT_REGEX <- "^ecmwf_open_([a-z0-9]+)_(0p[0-9]+)_([0-9]{8}T[0-9]{4}Z)_([0-9]{3})h\\.json$"
LEGACY_SNAPSHOT_REGEX <- "^ecmwf_open_([0-9]{8}T[0-9]{4}Z)_([0-9]{3})h\\.json$"

# Model-to-model bias (`--bias`): ECMWF vs NOAA GFS on the national grid.
DEFAULT_ECMWF_ARTIFACT <- DEFAULT_FETCH_OUT
DEFAULT_GFS_ARTIFACT <- "datos/archive/nwp/gfs_live_latest.json"
DEFAULT_BIAS_OUT <- "datos/outputs/ecmwf_bias_report.json"

# One entry per comparison. `ecmwf_unit` is the unit the ECMWF artifact must
# carry; when it is missing or different the field is `not_comparable` instead
# of being silently converted. `ec_to_target` converts ECMWF values into the
# GFS unit (bias is always reported in the GFS unit).
BIAS_FIELDS <- list(
  list(key = "msl", ecmwf = "msl", gfs = "qnh_hpa",
       ecmwf_unit = "hPa", gfs_unit = "hPa", ec_to_target = 1,
       conversion = "none",
       semantics = "instantaneous mean sea level pressure"),
  list(key = "10fg", ecmwf = "10fg", gfs = "gust_kmh",
       ecmwf_unit = "m/s", gfs_unit = "km/h", ec_to_target = 3.6,
       conversion = "m/s_to_km/h",
       semantics = "10 m wind gust (ECMWF instantaneous gust vs GFS surface GUST)"),
  list(key = "mucape", ecmwf = "mucape", gfs = "cape_jkg",
       ecmwf_unit = "J/kg", gfs_unit = "J/kg", ec_to_target = 1,
       conversion = "none",
       semantics = "most-unstable CAPE"),
  list(key = "tp", ecmwf = "tp", gfs = "rain_mmh",
       ecmwf_unit = "mm", gfs_unit = "mm/h", ec_to_target = 1,
       conversion = "none",
       semantics = "ECMWF accumulated total precipitation vs GFS hourly rain rate")
)

# Matches `scope.bbox` in config.yml: W, S, E, N.
DEFAULT_BBOX <- c(-63.5, -30.5, -52.5, -19.5)

LOOKBACK_HOURS <- 24
CYCLE_HOURS <- 6

# IFS and AIFS are published under different model directories but share the
# same file-naming convention for the 0.25 deg tier. `--probe` inventories
# both unless `--model` restricts it.
MODELS <- list(
  ifs_0p25 = list(key = "ifs", model = "ifs", resol = "0p25", label = "IFS 0.25"),
  aifs_0p25 = list(key = "aifs", model = "aifs-single", resol = "0p25",
                   label = "AIFS Single 0.25")
)

# Surface parameters that are cheap to fetch and meaningful for the product.
# Order matters: the first one present in the index is the decode probe.
PROBE_PARAMS <- c("2t", "10u", "10v", "msl", "sp", "tp")

# --- Small helpers ---------------------------------------------------------

`%||%` <- function(x, y) if (is.null(x) || length(x) == 0 || is.na(x[1])) y else x[1]

utc_stamp <- function(t = Sys.time()) {
  format(as.POSIXct(t, tz = "UTC"), "%Y-%m-%dT%H:%M:%SZ", tz = "UTC")
}

# Parse one canonical UTC stamp. `as.POSIXct()` can silently drop the time when
# it receives an ISO string with a trailing `Z`, so the format is explicit.
parse_utc_stamp <- function(x) {
  na <- as.POSIXct(NA_real_, origin = "1970-01-01", tz = "UTC")
  if (is.null(x) || !length(x) || is.na(x[1])) return(na)
  s <- trimws(as.character(x[1]))
  if (!nzchar(s)) return(na)
  suppressWarnings(as.POSIXct(strptime(s, format = "%Y-%m-%dT%H:%M:%SZ",
                                       tz = "UTC")))
}

# Vectorised seconds for the same canonical format (used for deterministic
# ordering of cycles).
utc_seconds <- function(x) {
  as.numeric(as.POSIXct(strptime(x, format = "%Y-%m-%dT%H:%M:%SZ",
                                  tz = "UTC")))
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
# `variant` is the optional split suffix used by the 0.1 deg tier: the IFS
# files are `...-<step>h-oper-fc-sfc.<ext>` and `...-<step>h-oper-fc-pl.<ext>`.
# The 0.25 deg tier has no suffix.
opendata_url <- function(root, cycle, model, ext = "index", step = 0L,
                         resol = "0p25", stream = "oper", type = "fc",
                         variant = NULL) {
  p <- cycle_parts(cycle)
  base <- sprintf(
    "%s/%s/%02dz/%s/%s/%s/%s%02d0000-%dh-%s-%s",
    sub("/+$", "", root), p$ymd, p$hh, model, resol, stream,
    p$ymd, p$hh, as.integer(step), stream, type
  )
  if (!is.null(variant) && nzchar(variant)) base <- paste0(base, "-", variant)
  paste0(base, ".", ext)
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

write_report <- function(report, out, pretty = TRUE, digits = 4) {
  dir.create(dirname(out), recursive = TRUE, showWarnings = FALSE)
  tmp <- paste0(out, ".tmp")
  writeLines(
    toJSON(report, auto_unbox = TRUE, pretty = pretty, digits = digits,
           null = "null", na = "null"),
    tmp, useBytes = TRUE
  )
  if (!file.rename(tmp, out)) {
    file.copy(tmp, out, overwrite = TRUE)
    unlink(tmp)
  }
  invisible(out)
}

# --- Fetch: unit handling --------------------------------------------------

# Unit strings are compared after lower-casing, trimming and removing spaces so
# "m s**-1", "m/s" and "m s-1" collapse to the same token. Nothing is guessed
# from the parameter name alone: the reported unit is always preserved.
norm_unit <- function(u) {
  if (is.null(u) || length(u) == 0 || all(is.na(u))) return(NA_character_)
  s <- tolower(gsub("[[:space:]]+", "", trimws(as.character(u)[1])))
  if (!nzchar(s)) NA_character_ else s
}

KELVIN_UNITS <- c("k", "kelvin", "degk", "degreek")
CELSIUS_UNITS <- c("c", "degc", "degcelsius", "celsius", "°c")
PASCAL_UNITS <- c("pa", "pascal")
HECTOPASCAL_UNITS <- c("hpa", "mb", "mbar", "hectopascal")
METRE_UNITS <- c("m", "metre", "meter", "metres", "meters")
KG_M2_UNITS <- c("kgm**-2", "kgm-2", "kgm^-2", "kg/m2", "kgm**-2.")
MS_UNITS <- c("ms**-1", "ms-1", "ms^-1", "m/s", "m*s**-1")
KMH_UNITS <- c("kmh**-1", "kmh-1", "km/h", "kmh^-1")
JKG_UNITS <- c("jkg**-1", "jkg-1", "jkg^-1", "j/kg", "m**2s**-2", "m2s-2")

# Explicit unit conversion for one field. Returns the converted values plus the
# reported unit and the assumed unit. When the reported unit is missing or
# unrecognised the magnitude heuristic is documented in `conversion`; the
# request is never satisfied by silently labelling an unknown number.
convert_units <- function(param, values, unit_reported, model = NULL) {
  u <- norm_unit(unit_reported)
  known <- !is.na(u) && !(u %in% c("-", "?", "unknown", "n/a", "none"))
  model_id <- if (is.null(model) || !length(model)) NA_character_ else as.character(model)[1]
  med <- suppressWarnings(stats::median(values, na.rm = TRUE))
  out <- list(
    values = as.numeric(values),
    unit = NA_character_,
    unit_reported = if (known) as.character(unit_reported)[1] else NA_character_,
    unit_assumed = NA_character_,
    conversion = "none"
  )

  if (param == "2t") {
    out$unit_assumed <- "degC"
    out$unit <- "degC"
    if (known && u %in% KELVIN_UNITS) {
      out$values <- out$values - 273.15
      out$conversion <- "K_to_degC"
    } else if (known && u %in% CELSIUS_UNITS) {
      out$conversion <- "none_reported_degC"
    } else if (is.finite(med) && med > 150) {
      out$values <- out$values - 273.15
      out$conversion <- "K_to_degC_inferred_from_magnitude"
    } else {
      out$conversion <- "none_assumed_degC"
    }
  } else if (param == "msl") {
    out$unit_assumed <- "hPa"
    out$unit <- "hPa"
    if (known && u %in% PASCAL_UNITS) {
      out$values <- out$values / 100
      out$conversion <- "Pa_to_hPa"
    } else if (known && u %in% HECTOPASCAL_UNITS) {
      out$conversion <- "none_reported_hPa"
    } else if (is.finite(med) && med > 20000) {
      out$values <- out$values / 100
      out$conversion <- "Pa_to_hPa_inferred_from_magnitude"
    } else {
      out$conversion <- "none_assumed_hPa"
    }
  } else if (param == "tp") {
    if (known && u %in% METRE_UNITS) {
      out$values <- out$values * 1000
      out$unit <- "mm"
      out$unit_assumed <- "mm"
      out$conversion <- "m_to_mm"
    } else if (known && u %in% KG_M2_UNITS) {
      # 1 kg m-2 of water is numerically 1 mm; no scaling is applied.
      out$unit <- "mm"
      out$unit_assumed <- "mm"
      out$conversion <- "none_kg_m2_equivalent_to_mm"
    } else if (!known && identical(model_id, "ifs")) {
      # ECMWF Open Data IFS encodes tp with paramId 228 (metres of water
      # equivalent; the WMO 228228 kg m-2 encoding is the later MTG2 form).
      # The GRIB message does not carry a unit string, so record an explicit
      # documented assumption/conversion instead of guessing.
      out$values <- out$values * 1000
      out$unit <- "mm"
      out$unit_assumed <- "mm (ECMWF IFS Open Data tp param 228 documented metres)"
      out$conversion <- "ecmwf_ifs_tp_m_to_mm_documented"
    } else if (!known && identical(model_id, "aifs")) {
      # AIFS uses paramId 228228 in kg m-2, numerically identical to mm.
      out$unit <- "mm"
      out$unit_assumed <- "mm (AIFS tp param 228228 documented kg m-2)"
      out$conversion <- "ecmwf_aifs_tp_kg_m2_to_mm_documented"
    } else {
      out$unit <- NA_character_
      out$unit_assumed <- NA_character_
      out$conversion <- "none_unit_unverified"
    }
  } else if (param %in% c("10u", "10v", "10fg")) {
    out$unit_assumed <- "m/s"
    out$unit <- "m/s"
    if (known && u %in% KMH_UNITS) {
      out$values <- out$values / 3.6
      out$conversion <- "kmh_to_ms"
    } else if (known && u %in% MS_UNITS) {
      out$conversion <- "none_reported_ms"
    } else {
      out$conversion <- "none_assumed_ms"
    }
  } else if (param == "mucape") {
    out$unit_assumed <- "J/kg"
    out$unit <- "J/kg"
    if (known && u %in% JKG_UNITS) {
      out$conversion <- "none_reported_Jkg"
    } else {
      out$conversion <- "none_assumed_Jkg"
    }
  }

  # Resampling can overshoot slightly negative; precipitation is non-negative.
  if (param == "tp") out$values <- pmax(0, out$values)
  # Keep missing cells missing (never fill with zero).
  out$values[!is.finite(out$values)] <- NA_real_
  out
}

# Flattens a north-up matrix (rows = latitude north->south, columns = west->east)
# into a row-major vector: first row west->east, then the next row southward.
flatten_row_major <- function(m) {
  as.numeric(t(m))
}

# --- Fetch: grid and index helpers ----------------------------------------

# Picks the first usable index record for `param` at `levtype`. When `step` is
# given, records that declare a different step are dropped (a per-step index
# should only hold one step, but the filter keeps a combined index honest).
# Returns NULL when the parameter is not advertised, so the caller records
# `null` and moves on instead of failing the whole run.
select_field_record <- function(records, param, levtype = "sfc", step = NULL) {
  hits <- Filter(function(r) {
    identical(as.character(r$param), param) &&
      identical(as.character(r$levtype), levtype)
  }, records)
  if (!length(hits)) return(NULL)
  if (!is.null(step)) {
    steps <- vapply(hits, function(r) {
      s <- r[["step"]]
      if (is.null(s) || !length(s) || is.na(s[1])) NA_character_ else as.character(s[1])
    }, character(1))
    same <- !is.na(steps) & steps == as.character(step)
    if (any(same)) hits <- hits[same]
  }
  len <- vapply(hits, function(r) as.numeric(r[["_length"]] %||% NA_real_), 0)
  off <- vapply(hits, function(r) as.numeric(r[["_offset"]] %||% NA_real_), 0)
  usable <- which(!is.na(len) & len > 200 & len < 5e6 & !is.na(off))
  idx <- if (length(usable)) usable[1] else 1L
  list(
    param = param,
    levtype = levtype,
    offset = off[idx],
    length = len[idx],
    step = as.character(hits[[idx]][["step"]] %||% NA_character_)
  )
}

# Decodes one byte-range GRIB message, rotates a 0..360 grid when needed,
# crops the bbox and resamples to nx x ny. Values are returned north-up and
# row-major ready (see flatten_row_major).
decode_field_grid <- function(path, bbox, nx, ny) {
  tryCatch({
    r <- terra::rast(path)
    if (terra::nlyr(r) > 1) r <- r[[1]]
    rotated <- FALSE
    e <- terra::ext(r)
    if (isTRUE(e$xmax > 180)) {
      r <- terra::rotate(r)
      rotated <- TRUE
      e <- terra::ext(r)
    }
    target <- terra::ext(bbox[1], bbox[3], bbox[2], bbox[4])
    # Crop a padded window (1 deg) before the bilinear resample so the target
    # grid edges have real neighbours on both sides. Without the margin the
    # outermost target cells fall outside the source cell centres and come back
    # as NA. Nothing is extrapolated: interior data are still interpolated.
    pad <- 1
    crop_ext <- terra::ext(
      max(-180, bbox[1] - pad), min(180, bbox[3] + pad),
      max(-90, bbox[2] - pad), min(90, bbox[4] + pad)
    )
    subset <- terra::crop(r, crop_ext)
    if (terra::ncell(subset) == 0) {
      return(list(ok = FALSE, values = numeric(0), unit_reported = NA_character_,
                  source_extent = unname(as.vector(e)), rotated_from_0_360 = rotated,
                  error = "bbox crop produced no cells"))
    }
    tmpl <- terra::rast(nrows = ny, ncols = nx, ext = target, crs = "EPSG:4326")
    rs_method <- if (nx * ny > 20000L) "cubic" else "bilinear"
    rs <- terra::resample(subset, tmpl, method = rs_method)
    m <- terra::values(rs, mat = TRUE)
    # terra stores north-up rows; guard against a south-up grid anyway.
    y_top <- terra::yFromRow(rs, 1)
    y_bottom <- terra::yFromRow(rs, nrow(rs))
    if (isTRUE(y_top < y_bottom)) m <- m[nrow(m):1, , drop = FALSE]
    list(
      ok = TRUE,
      values = flatten_row_major(m),
      unit_reported = tryCatch(as.character(terra::units(r))[1], error = function(e) NA_character_),
      variable = tryCatch(as.character(names(r))[1], error = function(e) NA_character_),
      source_extent = unname(as.vector(e)),
      rotated_from_0_360 = rotated,
      error = NULL
    )
  }, error = function(e) {
    list(ok = FALSE, values = numeric(0), unit_reported = NA_character_,
         source_extent = NULL, rotated_from_0_360 = FALSE,
         error = conditionMessage(e))
  })
}

# `--out` may be a file (anything ending in .json) or a directory
# (`/tmp/ecmwf_fetch_test`), in which case the default file name is appended.
resolve_fetch_out <- function(path, default_file = DEFAULT_FETCH_OUT) {
  if (is.null(path) || !nzchar(path)) path <- default_file
  if (dir.exists(path) || !grepl("\\.json$", path, ignore.case = TRUE)) {
    return(file.path(path, basename(default_file)))
  }
  path
}

# A field that was not decoded carries `values: null`, not an empty array:
# zero values and "no vector" are different statements. The unit fields stay
# null as well; nothing is inferred for a missing parameter.
empty_field <- function(param, status, error = NA_character_) {
  list(
    field = param, status = status,
    unit = NA_character_, unit_reported = NA_character_,
    unit_assumed = NA_character_, conversion = "none",
    values = NULL, n = 0L,
    min = NA_real_, max = NA_real_, mean = NA_real_,
    bytes = NA_real_, offset = NA_real_, length = NA_real_,
    step = NA_character_, error = error
  )
}

# --- Fetch: model, resolution and leads -----------------------------------

# Display form of the directory token: "0p25" -> "0.25", "0p1" -> "0.1".
resolution_label <- function(resolution) sub("^0p", "0.", as.character(resolution)[1])

# `--model` accepts `ifs` (default) or `aifs`. `aifs-single` is accepted as an
# alias because that is the upstream directory name, but it is normalised.
parse_model <- function(x) {
  if (is.null(x) || !length(x)) return(DEFAULT_MODEL)
  s <- tolower(trimws(as.character(x[1])))
  if (identical(s, "aifs-single")) s <- "aifs"
  if (!nzchar(s) || !s %in% MODEL_KEYS) {
    stop("--model expects one of ", paste(MODEL_KEYS, collapse = ", "),
         "; got '", as.character(x[1]), "'")
  }
  s
}

# `--resolution` accepts the directory token (`0p25`, `0p1`) and the decimal
# spelling (`0.25`, `0.1`). Support per model is checked by assert_supported().
parse_resolution <- function(x) {
  if (is.null(x) || !length(x)) return(DEFAULT_RESOLUTION)
  s <- tolower(trimws(as.character(x[1])))
  s <- switch(s,
    "0.25" = "0p25", "0p25" = "0p25",
    "0.1" = "0p1", "0p1" = "0p1",
    s
  )
  if (!s %in% RESOLUTIONS) {
    stop("--resolution expects one of ", paste(RESOLUTIONS, collapse = ", "),
         " (or 0.25/0.1); got '", as.character(x[1]), "'")
  }
  s
}

# Rejects model/resolution combinations that the endpoint does not publish.
# AIFS has no 0.1 deg tier; the 0.1 deg IFS tier is split into -sfc/-pl and
# only the surface split is used by this fetch mode.
assert_supported <- function(model, resolution) {
  supported <- MODEL_SPECS[[model]]$resolutions
  if (is.null(supported) || !resolution %in% supported) {
    stop(sprintf(
      "--resolution %s is not available for --model %s; supported: %s",
      resolution, model, paste(supported %||% character(0), collapse = ", ")
    ))
  }
  invisible(TRUE)
}

# One profile is passed through the fetch so the URL, the JSON metadata and
# the snapshot name always agree. `variant` is the split suffix (`-sfc`).
model_profile <- function(model = DEFAULT_MODEL, resolution = DEFAULT_RESOLUTION) {
  spec <- MODEL_SPECS[[model]]
  if (is.null(spec)) stop("unknown model: ", model)
  variant <- if (identical(resolution, "0p1")) "sfc" else NULL
  detail <- if (is.null(variant)) "oper/fc" else "oper/fc, sfc split"
  list(
    key = model,
    path = spec$path,
    label = paste0(spec$label, " ", resolution_label(resolution)),
    model_label = spec$label,
    resolution = resolution,
    resolution_deg = resolution_label(resolution),
    variant = variant,
    absent_fields = spec$absent_fields,
    absent_reasons = spec$absent_reasons,
    source = sprintf("ECMWF %s %s deg Open Data (%s)",
                     spec$label, resolution_label(resolution), detail)
  )
}

# Reason string when the model is known not to publish `param`, else NULL.
field_absent_in_model <- function(model, param) {
  spec <- MODEL_SPECS[[model]]
  if (is.null(spec) || !param %in% spec$absent_fields) return(NULL)
  spec$absent_reasons[[param]] %||%
    sprintf("%s is not published by %s", param, spec$label)
}

# The step of a lead is the lead itself (no interpolation). Keeping it in one
# helper makes the 0..48 h contract explicit and testable offline.
step_for_lead <- function(lead) {
  h <- suppressWarnings(as.integer(lead))
  if (length(h) != 1L || is.na(h) || h < 0L || h > MAX_LEAD_HOURS) {
    stop(sprintf("lead must be an integer between 0 and %d hours",
                 MAX_LEAD_HOURS))
  }
  h
}

# IFS 0.25 keeps the historical latest path so existing --bias runs and
# readers do not break; every other combination gets its own latest file.
default_fetch_out <- function(model = DEFAULT_MODEL,
                              resolution = DEFAULT_RESOLUTION) {
  if (identical(model, "ifs") && identical(resolution, "0p25")) {
    return(DEFAULT_FETCH_OUT)
  }
  file.path(dirname(DEFAULT_FETCH_OUT),
            sprintf("ecmwf_open_%s_%s_latest.json", model, resolution))
}

# `--leads` accepts "0,3,6" (comma separated). Values must be unique
# non-negative integers in hours; the result is sorted so the highest lead is
# deterministic.
parse_leads <- function(x) {
  if (is.null(x) || !length(x)) return(DEFAULT_FETCH_LEADS)
  if (is.numeric(x)) {
    vals <- as.integer(x)
  } else {
    parts <- trimws(unlist(strsplit(paste(x, collapse = ","), ",", fixed = TRUE)))
    parts <- parts[nzchar(parts)]
    if (!length(parts)) stop("--leads must list at least one lead in hours")
    bad <- parts[!grepl("^[0-9]+$", parts)]
    if (length(bad)) {
      stop("--leads expects comma-separated integers; invalid: ",
           paste(bad, collapse = ","))
    }
    vals <- as.integer(parts)
  }
  vals <- sort(unique(vals))
  if (!length(vals) || anyNA(vals) || any(vals < 0) ||
      any(vals > MAX_LEAD_HOURS)) {
    stop(sprintf("--leads must be unique integers between 0 and %d hours",
                 MAX_LEAD_HOURS))
  }
  vals
}

lead_label <- function(lead) sprintf("%dh", as.integer(lead))

# `--keep-runs` accepts a positive integer. The default is used when the flag
# is absent; anything else is a command-line error.
parse_keep_runs <- function(x) {
  if (is.null(x) || !length(x)) return(as.integer(DEFAULT_KEEP_RUNS))
  s <- trimws(as.character(x[1]))
  if (!nzchar(s) || !grepl("^[0-9]+$", s)) {
    stop("--keep-runs expects a positive integer")
  }
  v <- suppressWarnings(as.integer(s))
  if (is.na(v) || v < 1L) stop("--keep-runs expects a positive integer")
  v
}

# Deterministic, immutable file name: one snapshot per model, resolution,
# cycle and lead. The model/resolution prefix is what keeps IFS and AIFS (or
# 0.25 and 0.1) from overwriting each other in one archive directory.
snapshot_name <- function(cycle, lead, model = DEFAULT_MODEL,
                          resolution = DEFAULT_RESOLUTION) {
  sprintf(
    "ecmwf_open_%s_%s_%s_%03dh.json",
    as.character(model)[1], as.character(resolution)[1],
    format(as.POSIXct(cycle, tz = "UTC"), "%Y%m%dT%H%MZ", tz = "UTC"),
    as.integer(lead)
  )
}

# SHA-256 of a file. `digest` is preferred; the command-line tools are a
# fallback. Returns NA (never a fake hash) when no hasher is available.
sha256_file <- function(path) {
  if (requireNamespace("digest", quietly = TRUE)) {
    h <- tryCatch(
      digest::digest(file = path, algo = "sha256", serialize = FALSE),
      error = function(e) NA_character_
    )
    if (!is.na(h) && nzchar(h)) return(h)
  }
  tool <- Sys.which("sha256sum")
  tool_args <- shQuote(path)
  if (!nzchar(tool)) {
    tool <- Sys.which("shasum")
    tool_args <- c("-a", "256", shQuote(path))
  }
  if (!nzchar(tool)) return(NA_character_)
  out <- suppressWarnings(system2(tool, tool_args, stdout = TRUE, stderr = FALSE))
  if (!length(out) || is.na(out[1])) return(NA_character_)
  h <- strsplit(trimws(out[1]), "[[:space:]]+")[[1]][1]
  if (grepl("^[0-9a-f]{64}$", h)) h else NA_character_
}

read_manifest <- function(path) {
  if (!file.exists(path)) return(list())
  lines <- readLines(path, warn = FALSE, encoding = "UTF-8")
  lines <- trimws(lines)
  lines <- lines[nzchar(lines)]
  records <- lapply(lines, function(line) {
    tryCatch(fromJSON(line, simplifyVector = TRUE), error = function(e) NULL)
  })
  Filter(function(x) is.list(x) && !is.null(x$rel_path), records)
}

append_manifest <- function(path, entry) {
  dir.create(dirname(path), recursive = TRUE, showWarnings = FALSE)
  line <- toJSON(entry, auto_unbox = TRUE, null = "null", na = "null")
  write(line, file = path, append = TRUE, sep = "\n")
}

# --- Fetch: deterministic retention ---------------------------------------

# Canonical ISO stamp for a cycle string, or NA when it cannot be parsed.
canon_cycle <- function(x) {
  if (is.null(x) || !length(x) || is.na(x[1])) return(NA_character_)
  t <- parse_utc_stamp(x)
  if (is.na(t)) return(NA_character_)
  utc_stamp(t)
}

# Parses a snapshot name in either convention:
#   new:    ecmwf_open_<model>_<res>_<yyyymmddTHHMMZ>_<NNNh>.json
#   legacy: ecmwf_open_<yyyymmddTHHMMZ>_<NNNh>.json  (treated as IFS 0.25)
# Returns NULL when the name does not match.
snapshot_parts <- function(name) {
  name <- basename(name)
  m <- regmatches(name, regexec(SNAPSHOT_REGEX, name))[[1]]
  if (length(m) >= 5L) {
    t <- suppressWarnings(strptime(m[4], format = "%Y%m%dT%H%MZ", tz = "UTC"))
    if (is.na(t)) return(NULL)
    return(list(
      model = m[2],
      resolution = m[3],
      cycle = utc_stamp(as.POSIXct(t, tz = "UTC")),
      lead = as.integer(m[5])
    ))
  }
  m <- regmatches(name, regexec(LEGACY_SNAPSHOT_REGEX, name))[[1]]
  if (length(m) < 3L) return(NULL)
  t <- suppressWarnings(strptime(m[2], format = "%Y%m%dT%H%MZ", tz = "UTC"))
  if (is.na(t)) return(NULL)
  list(
    model = DEFAULT_MODEL,
    resolution = DEFAULT_RESOLUTION,
    cycle = utc_stamp(as.POSIXct(t, tz = "UTC")),
    lead = as.integer(m[3])
  )
}

# Canonical cycle stamp from a snapshot name, or NA.
snapshot_cycle <- function(name) {
  p <- snapshot_parts(name)
  if (is.null(p)) NA_character_ else p$cycle
}

# Raw manifest lines plus parsed records, in file order. Unlike read_manifest()
# this keeps unparseable lines so a prune never drops evidence by accident.
read_manifest_raw <- function(path) {
  if (!file.exists(path)) return(list(lines = character(0), records = list()))
  lines <- readLines(path, warn = FALSE, encoding = "UTF-8")
  lines <- trimws(lines)
  lines <- lines[nzchar(lines)]
  records <- lapply(lines, function(line) {
    tryCatch(fromJSON(line, simplifyVector = TRUE), error = function(e) NULL)
  })
  list(lines = lines, records = records)
}

# Deterministic retention. A "run" is one forecast cycle; the `keep_runs`
# newest cycles are kept and the current cycle is always kept even if its
# timestamp is older than the newest N (clock skew / replayed archives).
# Snapshots are deleted only when their file name matches the archive pattern,
# and manifest lines are rewritten in their original order. Unparseable
# manifest lines are preserved (they cannot be proven old).
prune_archive <- function(archive_dir, keep_runs,
                          current_cycle = NULL,
                          manifest_path = file.path(archive_dir,
                                                     DEFAULT_ARCHIVE_MANIFEST)) {
  keep_runs <- as.integer(keep_runs)
  if (is.na(keep_runs) || keep_runs < 1L) {
    stop("keep_runs must be a positive integer")
  }
  current_cycle <- canon_cycle(current_cycle)

  summary <- list(
    keep_runs = keep_runs,
    current_cycle = current_cycle,
    kept_cycles = character(0),
    snapshots_before = 0L,
    snapshots_deleted = 0L,
    snapshots_after = 0L,
    deleted_snapshots = character(0),
    manifest_lines_before = 0L,
    manifest_lines_deleted = 0L,
    manifest_lines_after = 0L,
    changed = FALSE
  )
  if (!dir.exists(archive_dir)) return(summary)

  snapshots <- list.files(
    archive_dir,
    pattern = SNAPSHOT_PATTERN,
    full.names = TRUE
  )
  snap_cycles <- vapply(basename(snapshots), snapshot_cycle, character(1))
  man <- read_manifest_raw(manifest_path)
  man_cycles <- vapply(man$records, function(r) {
    if (is.null(r) || is.null(r$cycle_utc)) NA_character_ else canon_cycle(r$cycle_utc)
  }, character(1))

  all_cycles <- unique(c(
    snap_cycles[!is.na(snap_cycles)],
    man_cycles[!is.na(man_cycles)]
  ))
  all_cycles <- all_cycles[nzchar(all_cycles)]
  # Newest first; the ISO stamp sorts lexicographically and is used as a
  # deterministic tie-breaker for equal timestamps.
  t <- utc_seconds(all_cycles)
  ord <- order(-t, all_cycles)
  all_cycles <- all_cycles[ord]

  if (!is.na(current_cycle) && current_cycle %in% all_cycles) {
    others <- setdiff(all_cycles, current_cycle)
    kept <- c(current_cycle, head(others, max(0L, keep_runs - 1L)))
  } else {
    kept <- head(all_cycles, keep_runs)
  }
  summary$kept_cycles <- kept

  keep_snap <- !is.na(snap_cycles) & snap_cycles %in% kept
  to_delete <- snapshots[!keep_snap]
  if (length(to_delete)) {
    unlink(to_delete)
    summary$deleted_snapshots <- basename(to_delete[!file.exists(to_delete)])
  }

  keep_line <- vapply(seq_along(man$lines), function(i) {
    r <- man$records[[i]]
    cy <- if (is.null(r) || is.null(r$cycle_utc)) NA_character_ else canon_cycle(r$cycle_utc)
    if (is.na(cy)) TRUE else cy %in% kept
  }, logical(1))
  if (length(keep_line) && any(!keep_line)) {
    tmp <- paste0(manifest_path, ".prune.tmp")
    writeLines(man$lines[keep_line], tmp, useBytes = TRUE)
    if (!file.rename(tmp, manifest_path)) {
      file.copy(tmp, manifest_path, overwrite = TRUE)
      unlink(tmp)
    }
    summary$changed <- TRUE
  }

  summary$snapshots_before <- length(snapshots)
  summary$snapshots_deleted <- length(summary$deleted_snapshots)
  summary$snapshots_after <- length(list.files(
    archive_dir,
    pattern = SNAPSHOT_PATTERN
  ))
  summary$manifest_lines_before <- length(man$lines)
  summary$manifest_lines_deleted <- sum(!keep_line)
  summary$manifest_lines_after <- sum(keep_line)
  summary
}

# Writes one immutable snapshot. An existing file is never overwritten; its
# hash is recomputed and the manifest entry is appended only once per
# (rel_path, sha256) pair.
archive_lead_snapshot <- function(archive_dir, cycle, lead, payload, manifest_path,
                                  model = DEFAULT_MODEL,
                                  resolution = DEFAULT_RESOLUTION) {
  dir.create(archive_dir, recursive = TRUE, showWarnings = FALSE)
  name <- snapshot_name(cycle, lead, model = model, resolution = resolution)
  path <- file.path(archive_dir, name)
  existed <- file.exists(path)
  if (!existed) write_report(payload, path, pretty = FALSE, digits = 6)
  if (!file.exists(path)) {
    return(list(file = path, rel_path = name, bytes = NA_real_,
                sha256 = NA_character_, status = "write_failed",
                manifest = manifest_path))
  }
  hash <- sha256_file(path)
  bytes <- as.numeric(file.info(path)$size)
  entries <- read_manifest(manifest_path)
  already <- any(vapply(entries, function(e) {
    identical(as.character(e$rel_path), name) &&
      identical(as.character(e$sha256), hash)
  }, logical(1)))
  status <- if (existed) "exists_unchanged" else "created"
  if (!already && !is.na(hash)) {
    append_manifest(manifest_path, list(
      timestamp_utc = utc_stamp(),
      source = "ecmwf_open",
      model = as.character(model)[1],
      resolution = as.character(resolution)[1],
      cycle_utc = utc_stamp(cycle),
      lead_hours = as.integer(lead),
      rel_path = name,
      bytes = bytes,
      sha256 = hash,
      status = status,
      available_fields = I(as.character(payload$available_fields)),
      missing_fields = I(as.character(payload$missing_fields))
    ))
  }
  list(file = path, rel_path = name, bytes = bytes, sha256 = hash,
       status = if (already && existed) "unchanged" else status,
       manifest = manifest_path,
       model = as.character(model)[1],
       resolution = as.character(resolution)[1])
}

# --- Fetch: main routine ---------------------------------------------------

run_fetch <- function(root, out, bbox = DEFAULT_FETCH_BBOX,
                      nx = TARGET_NX, ny = TARGET_NY, timeout = 30,
                      leads = DEFAULT_FETCH_LEADS,
                      archive_dir = DEFAULT_ARCHIVE_DIR,
                      keep_runs = DEFAULT_KEEP_RUNS,
                      model = DEFAULT_MODEL,
                      resolution = DEFAULT_RESOLUTION) {
  started <- Sys.time()
  model <- parse_model(model)
  resolution <- parse_resolution(resolution)
  assert_supported(model, resolution)
  profile <- model_profile(model, resolution)
  leads <- sort(unique(vapply(leads, step_for_lead, integer(1))))
  keep_runs <- as.integer(keep_runs)
  manifest_path <- file.path(archive_dir, DEFAULT_ARCHIVE_MANIFEST)
  errors <- character(0)
  digits_by_field <- c("2t" = 1, "10u" = 1, "10v" = 1, "msl" = 1,
                       "10fg" = 1, "mucape" = 0, "tp" = 2)
  limitations <- c(
    sprintf("model %s (path %s), resolution %s deg, leads %s h; each lead uses the step of the same number and its own per-step index",
            profile$label, profile$path, profile$resolution_deg,
            paste(leads, collapse = ",")),
    "leads are not interpolated; steps beyond 6 h are fetched only when that exact step index exists, otherwise the lead is recorded as lead_missing",
    if (is.null(profile$variant)) {
      "the 0.25 degree tier is a single combined file per step"
    } else {
      "the 0.1 degree tier is split into -sfc and -pl; only the -sfc split is read because the fixed field set is surface-only (no pressure-level ingestion)"
    },
    "each field is one GRIB message fetched with an HTTP byte-range request; full step files are never downloaded",
    "tp and 10fg can be zero at step 0 (zero-length accumulation window / no gust signal) and only become meaningful at later leads",
    "tp is accumulated from forecast start; the GRIB message carries no unit string, so IFS param 228 metres -> mm and AIFS param 228228 kg m-2 -> mm are explicit documented unit_assumed conversions",
    "no station or observational validation was performed; values are not approved for alerts",
    "the artifact is internal and is not connected to clima-server or the alert engine",
    "ECMWF Open Data is a rolling archive (~4 days); the local snapshots are immutable per model/resolution/cycle/lead but are not a long-term archive",
    sprintf("retention keeps the %d newest cycles (--keep-runs) in the archive directory; because IFS and AIFS can share the directory, the rule counts shared cycles, not per-model copies",
            keep_runs)
  )
  if (identical(model, "aifs")) {
    limitations <- c(limitations,
      "AIFS does not publish 10fg, mucape or tprate; those fields are written as missing_in_index with null values and are never derived from IFS or any other model",
      "AIFS 0.25 was verified to publish 6-hourly steps; leads such as 3 h are lead_missing, not interpolated"
    )
  }
  for (p in FETCH_FIELDS) {
    reason <- field_absent_in_model(model, p)
    if (!is.null(reason)) limitations <- c(limitations, paste0(reason, "; written as null"))
  }

  candidates <- cycle_candidates(started)
  attempts <- list()
  chosen <- NULL
  for (cy in candidates) {
    idx_url <- opendata_url(root, cy, profile$path, ext = "index",
                            resol = profile$resolution,
                            variant = profile$variant)
    h <- http_head(idx_url, timeout = timeout, retries = 1)
    attempts[[length(attempts) + 1]] <- list(
      cycle_utc = utc_stamp(cy), url = idx_url,
      http_status = h$status, available = identical(h$status, 200L)
    )
    if (identical(h$status, 200L)) {
      chosen <- list(cycle = cy, index_url = idx_url, head = h)
      break
    }
  }
  statuses <- vapply(attempts, function(a) as.integer(a$http_status %||% NA_integer_),
                     integer(1))
  network_reachable <- any(!is.na(statuses))

  grib_cap <- grib_capability()

  report <- list(
    source = profile$source,
    license = FETCH_LICENSE,
    attribution = FETCH_ATTRIBUTION,
    script = "scripts/fetch_nwp_ecmwf_open.R",
    mode = "fetch",
    model = profile$label,
    model_key = profile$key,
    model_path = profile$path,
    resolution = profile$resolution,
    resolution_deg = profile$resolution_deg,
    step_hours = as.integer(tail(leads, 1)),
    leads_requested = as.integer(leads),
    leads_available = integer(0),
    generated_utc = utc_stamp(started),
    fetched_utc = utc_stamp(Sys.time()),
    cycle_utc = NA_character_,
    bbox = unname(bbox),
    bbox_order = "W,S,E,N",
    nx = as.integer(nx),
    ny = as.integer(ny),
    n_cells = as.integer(nx) * as.integer(ny),
    row_order = "north_to_south_row_major",
    fields = stats::setNames(lapply(FETCH_FIELDS, function(p) empty_field(p, "pending")),
                             FETCH_FIELDS),
    available_fields = character(0),
    missing_fields = FETCH_FIELDS,
    lead_results = list(),
    archive = list(
      dir = archive_dir,
      manifest = manifest_path,
      keep_runs = keep_runs,
      snapshots_written = 0L,
      snapshots_reused = 0L,
      retention = NULL
    ),
    network = list(
      reachable = network_reachable,
      head_attempts = length(statuses),
      candidates = attempts
    ),
    terra = grib_cap[c("terra_available", "terra_version", "gdal_version",
                       "grib_driver", "eccodes_cli", "notes")],
    limitations = limitations,
    errors = character(0),
    status = "pending"
  )

  finish <- function() {
    report$errors <- errors
    report$missing_fields <- setdiff(FETCH_FIELDS, report$available_fields)
    # Keep these as JSON arrays even when they hold a single value.
    report$leads_requested <- I(as.integer(report$leads_requested))
    report$leads_available <- I(as.integer(report$leads_available))
    report$available_fields <- I(as.character(report$available_fields))
    report$missing_fields <- I(as.character(report$missing_fields))
    # Retention runs only after this run has written or reused a snapshot and
    # its manifest lines. It is best-effort: a prune failure is reported,
    # never fatal.
    touched <- (report$archive$snapshots_written +
                report$archive$snapshots_reused) > 0L
    if (dir.exists(archive_dir) && touched) {
      current_cycle <- if (is.null(chosen)) NA_character_ else utc_stamp(chosen$cycle)
      report$archive$retention <- tryCatch(
        prune_archive(archive_dir, keep_runs, current_cycle = current_cycle,
                      manifest_path = manifest_path),
        error = function(e) list(error = conditionMessage(e))
      )
    }
    report$limitations <- limitations
    report
  }

  empty_fields <- function(status, note, step = NA_character_) {
    out <- stats::setNames(
      lapply(FETCH_FIELDS, function(p) empty_field(p, status, note)),
      FETCH_FIELDS
    )
    if (!is.na(step)) {
      for (p in FETCH_FIELDS) out[[p]]$step <- as.character(step)
    }
    out
  }

  if (!network_reachable) {
    report$status <- "network_unavailable"
    report$fields <- empty_fields("not_attempted", "network unreachable",
                                  tail(leads, 1))
    limitations <- c(limitations,
                     "network unreachable; no ECMWF cycle could be checked")
    return(finish())
  }
  if (is.null(chosen)) {
    report$status <- "no_cycle_found"
    note <- sprintf("no %s cycle found in the lookback window", profile$label)
    report$fields <- empty_fields("not_attempted", note, tail(leads, 1))
    limitations <- c(limitations, sprintf(
      "no %s cycle found in the last %d h (404 on every candidate)",
      profile$label, LOOKBACK_HOURS))
    return(finish())
  }

  report$cycle_utc <- utc_stamp(chosen$cycle)
  report$index_url <- chosen$index_url

  if (!grib_cap$grib_driver) {
    report$status <- "no_grib_decoder"
    limitations <- c(limitations,
      "terra/GDAL GRIB driver unavailable: byte-range download and decoding were skipped")
    report$fields <- empty_fields("no_grib_decoder",
                                  "GDAL GRIB driver not available",
                                  tail(leads, 1))
    return(finish())
  }

  lead_runs <- list()

  for (lead in leads) {
    label <- lead_label(lead)
    idx_url <- opendata_url(root, chosen$cycle, profile$path,
                            ext = "index", step = step_for_lead(lead),
                            resol = profile$resolution,
                            variant = profile$variant)
    run <- list(
      lead_hours = as.integer(lead),
      step_hours = step_for_lead(lead),
      cycle_utc = report$cycle_utc,
      index_url = idx_url,
      index = NULL,
      fields = stats::setNames(
        lapply(FETCH_FIELDS, function(p) empty_field(p, "pending")),
        FETCH_FIELDS
      ),
      available_fields = character(0),
      missing_fields = FETCH_FIELDS,
      snapshot = NULL,
      errors = character(0),
      status = "pending"
    )

    index_file <- tempfile(pattern = paste0("ecmwf_", label, "_"),
                           fileext = ".index")
    got <- http_get(idx_url, index_file, timeout = 60, retries = 2,
                    max_bytes = 2e6)
    if (!got$ok) {
      unlink(index_file)
      note <- sprintf("step %dh index unavailable (HTTP %s)",
                      lead, if (is.na(got$status)) "none" else as.character(got$status))
      run$fields <- empty_fields("lead_missing", note, lead)
      run$status <- "lead_missing"
      run$errors <- note
      errors <- c(errors, paste0("lead ", label, ": ", got$error))
      lead_runs[[label]] <- run
      next
    }
    records <- read_index(index_file)
    unlink(index_file)
    if (!length(records)) {
      run$fields <- empty_fields("lead_missing",
                                 "index contained no parseable records", lead)
      run$status <- "index_empty"
      run$errors <- "index downloaded but contained no parseable records"
      errors <- c(errors, paste0("lead ", label, ": index contained no parseable records"))
      lead_runs[[label]] <- run
      next
    }
    run$index <- list(bytes = got$bytes, n_fields = length(records))
    grib_url <- opendata_url(root, chosen$cycle, profile$path,
                             ext = "grib2", step = step_for_lead(lead),
                             resol = profile$resolution,
                             variant = profile$variant)

    for (p in FETCH_FIELDS) {
      absent_reason <- field_absent_in_model(model, p)
      if (!is.null(absent_reason)) {
        f <- empty_field(p, "missing_in_index", absent_reason)
        f$step <- as.character(step_for_lead(lead))
        run$fields[[p]] <- f
        next
      }
      rec <- select_field_record(records, p, step = step_for_lead(lead))
      if (is.null(rec) || is.na(rec$offset) || is.na(rec$length)) {
        f <- empty_field(
          p, "missing_in_index",
          "parameter not advertised (or without offset/length) for levtype sfc at this lead"
        )
        f$step <- as.character(lead)
        run$fields[[p]] <- f
        limitations <- c(limitations, sprintf(
          "%s not advertised at lead %s; written as null", p, label))
        next
      }

      dest <- tempfile(pattern = paste0("ecmwf_", gsub("[^a-z0-9]", "", p), "_"),
                       fileext = ".grib2")
      range <- sprintf("%.0f-%.0f", rec$offset, rec$offset + rec$length - 1)
      downloaded <- http_get(grib_url, dest, timeout = 120, retries = 2,
                             range = range, max_bytes = rec$length + 65536)
      if (!downloaded$ok) {
        unlink(dest)
        f <- empty_field(p, "download_failed",
                         paste0("byte-range download failed: ", downloaded$error))
        f$step <- as.character(lead)
        run$fields[[p]] <- f
        run$errors <- c(run$errors, paste0(p, ": ", downloaded$error))
        errors <- c(errors, paste0(label, " ", p, ": ", downloaded$error))
        next
      }

      decoded <- decode_field_grid(dest, bbox, nx, ny)
      unlink(dest)
      if (!isTRUE(decoded$ok)) {
        f <- empty_field(p, "decode_failed", decoded$error)
        f$step <- as.character(lead)
        run$fields[[p]] <- f
        run$errors <- c(run$errors, paste0(p, ": ", decoded$error))
        errors <- c(errors, paste0(label, " ", p, ": ", decoded$error))
        next
      }
      if (length(decoded$values) != (nx * ny)) {
        msg <- sprintf("unexpected grid size: %d values, expected %d",
                       length(decoded$values), nx * ny)
        f <- empty_field(p, "decode_failed", msg)
        f$step <- as.character(lead)
        run$fields[[p]] <- f
        run$errors <- c(run$errors, paste0(p, ": ", msg))
        errors <- c(errors, paste0(label, " ", p, ": ", msg))
        next
      }

      conv <- convert_units(p, decoded$values, decoded$unit_reported, model = model)
      vals <- round(conv$values, digits_by_field[[p]])
      finite <- vals[is.finite(vals)]
      run$fields[[p]] <- list(
        field = p,
        status = "ok",
        unit = conv$unit,
        unit_reported = conv$unit_reported,
        unit_assumed = conv$unit_assumed,
        conversion = conv$conversion,
        values = vals,
        n = length(vals),
        min = if (length(finite)) min(finite) else NA_real_,
        max = if (length(finite)) max(finite) else NA_real_,
        mean = if (length(finite)) round(mean(finite), 3) else NA_real_,
        bytes = downloaded$bytes,
        offset = rec$offset,
        length = rec$length,
        step = as.character(lead),
        error = NA_character_
      )
      run$available_fields <- c(run$available_fields, p)
    }

    run$missing_fields <- setdiff(FETCH_FIELDS, run$available_fields)
    run$status <- if (!length(run$available_fields)) {
      "fetch_failed"
    } else if (length(run$available_fields) < length(FETCH_FIELDS)) {
      "fetch_partial"
    } else {
      "fetch_ok"
    }

    if (length(run$available_fields)) {
      snapshot_payload <- list(
        source = profile$source,
        license = FETCH_LICENSE,
        attribution = FETCH_ATTRIBUTION,
        script = "scripts/fetch_nwp_ecmwf_open.R",
        mode = "fetch_snapshot",
        model = profile$label,
        model_key = profile$key,
        model_path = profile$path,
        resolution = profile$resolution,
        resolution_deg = profile$resolution_deg,
        cycle_utc = run$cycle_utc,
        step_hours = step_for_lead(lead),
        generated_utc = utc_stamp(started),
        fetched_utc = utc_stamp(Sys.time()),
        bbox = unname(bbox),
        bbox_order = "W,S,E,N",
        nx = as.integer(nx),
        ny = as.integer(ny),
        n_cells = as.integer(nx) * as.integer(ny),
        row_order = "north_to_south_row_major",
        fields = run$fields,
        available_fields = I(as.character(run$available_fields)),
        missing_fields = I(as.character(run$missing_fields)),
        index_url = run$index_url,
        index = run$index,
        leads_requested = I(as.integer(leads)),
        terra = report$terra,
        limitations = limitations,
        errors = run$errors,
        status = run$status
      )
      run$snapshot <- archive_lead_snapshot(
        archive_dir, chosen$cycle, lead, snapshot_payload, manifest_path,
        model = profile$key, resolution = profile$resolution
      )
      if (identical(run$snapshot$status, "created")) {
        report$archive$snapshots_written <- report$archive$snapshots_written + 1L
      } else {
        report$archive$snapshots_reused <- report$archive$snapshots_reused + 1L
      }
    }

    lead_runs[[label]] <- run
  }

  available_leads <- leads[vapply(leads, function(l) {
    length(lead_runs[[lead_label(l)]]$available_fields) > 0
  }, logical(1))]
  report$leads_available <- as.integer(available_leads)

  # The "latest" artifact carries the highest lead that produced at least one
  # field; if nothing was decoded it carries the highest requested lead so the
  # diagnostic still explains what was attempted.
  latest_lead <- if (length(available_leads)) max(available_leads) else max(leads)
  latest <- lead_runs[[lead_label(latest_lead)]]
  report$step_hours <- as.integer(latest_lead)
  report$fields <- latest$fields
  report$available_fields <- latest$available_fields
  report$missing_fields <- latest$missing_fields
  report$index_url <- latest$index_url
  report$index <- latest$index
  report$status <- if (!length(available_leads)) "fetch_failed" else latest$status

  report$lead_results <- lapply(lead_runs, function(r) {
    list(
      lead_hours = r$lead_hours,
      step_hours = r$step_hours,
      status = r$status,
      index_url = r$index_url,
      index = r$index,
      available_fields = I(as.character(r$available_fields)),
      missing_fields = I(as.character(r$missing_fields)),
      field_status = stats::setNames(
        lapply(FETCH_FIELDS, function(p) r$fields[[p]]$status), FETCH_FIELDS
      ),
      errors = r$errors,
      snapshot = if (is.null(r$snapshot)) NULL else
        r$snapshot[c("rel_path", "bytes", "sha256", "status")]
    )
  })

  finish()
}


# --- Bias: model-to-model comparison (ECMWF vs GFS) -----------------------

# Basic paired statistics. Bias is defined as mean(ECMWF - GFS) in the GFS
# unit after the explicit conversion; positive means ECMWF is higher. Only
# cells where both arrays are finite are used, so missing cells never become
# zeros.
bias_stats <- function(ecmwf, gfs) {
  out <- list(
    n_total = length(ecmwf),
    n_valid = 0L,
    bias = NA_real_,
    mae = NA_real_,
    rmse = NA_real_,
    correlation = NA_real_
  )
  ok <- is.finite(ecmwf) & is.finite(gfs)
  n <- sum(ok)
  out$n_valid <- as.integer(n)
  if (n < 1L) return(out)
  d <- ecmwf[ok] - gfs[ok]
  out$bias <- mean(d)
  out$mae <- mean(abs(d))
  out$rmse <- sqrt(mean(d^2))
  if (n >= 2L) {
    sx <- stats::sd(ecmwf[ok])
    sy <- stats::sd(gfs[ok])
    if (is.finite(sx) && sx > 0 && is.finite(sy) && sy > 0) {
      out$correlation <- stats::cor(ecmwf[ok], gfs[ok])
    }
  }
  out
}

bias_round <- function(x, digits = 4) {
  if (length(x) != 1L || !is.finite(x)) return(NA_real_)
  round(x, digits)
}

# Compares one ECMWF field object against one GFS vector. A missing field, a
# grid-size mismatch or an unverified unit is `not_comparable` with an explicit
# reason; the comparison is never forced by guessing a unit or padding cells.
compare_bias_field <- function(spec, ec_field, gfs_values, expected_cells = NULL) {
  out <- list(
    field = spec$key,
    ecmwf_param = spec$ecmwf,
    gfs_field = spec$gfs,
    gfs_unit = spec$gfs_unit,
    ecmwf_unit = NA_character_,
    conversion = spec$conversion,
    semantics = spec$semantics,
    status = "not_comparable",
    reason = NA_character_,
    n_total = 0L,
    n_valid = 0L,
    bias = NA_real_,
    mae = NA_real_,
    rmse = NA_real_,
    correlation = NA_real_
  )

  if (is.null(ec_field) || is.null(ec_field$status) ||
      !identical(as.character(ec_field$status)[1], "ok")) {
    out$reason <- "ecmwf_field_not_ok"
    return(out)
  }
  vals <- ec_field$values
  if (is.null(vals) || !length(vals)) {
    out$reason <- "ecmwf_values_empty"
    return(out)
  }
  u <- ec_field$unit
  out$ecmwf_unit <- if (is.null(u) || !length(u) || is.na(u[1])) {
    NA_character_
  } else {
    as.character(u[1])
  }
  if (is.na(out$ecmwf_unit) || !identical(out$ecmwf_unit, spec$ecmwf_unit)) {
    out$reason <- sprintf("ecmwf_unit_not_%s", spec$ecmwf_unit)
    return(out)
  }
  if (is.null(gfs_values) || !length(gfs_values)) {
    out$reason <- "gfs_values_missing"
    return(out)
  }
  gfs <- suppressWarnings(as.numeric(gfs_values))
  ecmwf <- suppressWarnings(as.numeric(vals)) * spec$ec_to_target
  out$n_total <- as.integer(length(ecmwf))
  if (length(ecmwf) != length(gfs)) {
    out$reason <- "grid_size_mismatch"
    return(out)
  }
  if (!is.null(expected_cells) &&
      length(ecmwf) != as.integer(expected_cells)) {
    out$reason <- "unexpected_grid_size"
    return(out)
  }

  st <- bias_stats(ecmwf, gfs)
  out$status <- "ok"
  out$reason <- NA_character_
  out$n_total <- as.integer(st$n_total)
  out$n_valid <- as.integer(st$n_valid)
  out$bias <- bias_round(st$bias)
  out$mae <- bias_round(st$mae)
  out$rmse <- bias_round(st$rmse)
  out$correlation <- bias_round(st$correlation)
  out
}

# Collects per-lead ECMWF field blocks. The latest artifact carries only the
# highest available lead, so the same-cycle snapshots in `archive_dir` are
# read when present to cover the other leads. Snapshots from a different cycle
# are ignored (the comparison is always within one ECMWF cycle). The first
# source wins, so the top-level artifact takes precedence.
collect_ecmwf_leads <- function(ecmwf, archive_dir = NULL) {
  leads <- list()
  add_lead <- function(lead, cycle, fields, source) {
    n <- suppressWarnings(as.integer(lead))
    if (length(n) != 1L || is.na(n) || n < 0L) return(invisible(NULL))
    if (is.null(fields) || !is.list(fields) || !length(fields)) return(invisible(NULL))
    key <- as.character(n)
    if (!is.null(leads[[key]])) return(invisible(NULL))
    leads[[key]] <<- list(
      lead_hours = n,
      cycle_utc = canon_cycle(cycle),
      fields = fields,
      source = source
    )
    invisible(NULL)
  }

  add_lead(ecmwf$step_hours, ecmwf$cycle_utc, ecmwf$fields, "latest_artifact")
  ref_cycle <- canon_cycle(ecmwf$cycle_utc)
  # Only snapshots of the same model and resolution may extend the artifact;
  # IFS and AIFS or 0.25 and 0.1 must never be mixed in one comparison. An
  # artifact without the new metadata is treated as IFS 0.25 (legacy names).
  want_model <- trimws(as.character(ecmwf$model_key %||% DEFAULT_MODEL))[1]
  want_res <- trimws(as.character(ecmwf$resolution %||% DEFAULT_RESOLUTION))[1]
  if (is.na(want_model) || !nzchar(want_model)) want_model <- DEFAULT_MODEL
  if (is.na(want_res) || !nzchar(want_res)) want_res <- DEFAULT_RESOLUTION

  if (!is.null(archive_dir) && dir.exists(archive_dir)) {
    files <- sort(list.files(
      archive_dir,
      pattern = SNAPSHOT_PATTERN,
      full.names = TRUE
    ))
    for (f in files) {
      parts <- snapshot_parts(basename(f))
      if (is.null(parts)) next
      if (!identical(parts$model, want_model) ||
          !identical(parts$resolution, want_res)) next
      snap <- tryCatch(fromJSON(f, simplifyVector = TRUE),
                       error = function(e) NULL)
      if (is.null(snap)) next
      if (!is.na(ref_cycle) && !identical(canon_cycle(snap$cycle_utc), ref_cycle)) next
      add_lead(snap$step_hours, snap$cycle_utc, snap$fields, basename(f))
    }
  }

  if (!length(leads)) return(list())
  leads[order(as.integer(names(leads)))]
}

# Reads both artifacts and writes a model-to-model bias report. Failures are
# reported in the JSON (status is set, exit stays 0) so `make audit` is never
# broken by a missing artifact.
run_bias <- function(ecmwf_path = DEFAULT_ECMWF_ARTIFACT,
                     gfs_path = DEFAULT_GFS_ARTIFACT,
                     archive_dir = DEFAULT_ARCHIVE_DIR) {
  started <- Sys.time()
  field_keys <- vapply(BIAS_FIELDS, function(s) s$key, character(1))
  limitations <- c(
    "model-to-model only: ECMWF IFS is compared against NOAA GFS, not against observations, DMH stations, METAR, radar or satellite truth",
    "a difference between two models is a disagreement, not evidence that either model is wrong, and it is not a forecast error",
    "GFS is read from the existing py_frames written by scripts/fetch_nwp_gfs.R; no independent regridding or lead interpolation is applied",
    "both models are bilinearly resampled to 165 x 165, so grid cells are spatially correlated and are not independent samples",
    "no significance test, effective sample size or multiple-comparison correction is applied",
    "tp is an accumulation over the lead window while GFS rain_mmh is an instantaneous hourly rate; they are compared numerically only when the ECMWF unit is verified as mm and the result is not a like-for-like accumulation comparison",
    "10fg and GFS GUST are both near-surface gust diagnostics but their definitions and physical parameterisations differ",
    "this report does not change any alert threshold and is not connected to clima-server"
  )

  report <- list(
    script = "scripts/fetch_nwp_ecmwf_open.R",
    mode = "bias",
    status = "pending",
    model = NA_character_,
    model_key = NA_character_,
    resolution = NA_character_,
    generated_utc = utc_stamp(started),
    disclaimer = paste(
      "Model-to-model only: this compares ECMWF IFS against NOAA GFS on the",
      "same 165 x 165 national grid. It is not validation against observations",
      "or station truth and must not be read as an ECMWF skill score."
    ),
    inputs = list(
      ecmwf = list(path = ecmwf_path, exists = file.exists(ecmwf_path)),
      gfs = list(path = gfs_path, exists = file.exists(gfs_path)),
      ecmwf_archive_dir = archive_dir
    ),
    grid = list(
      nx = as.integer(TARGET_NX),
      ny = as.integer(TARGET_NY),
      n_cells = as.integer(TARGET_NX) * as.integer(TARGET_NY),
      bbox = unname(DEFAULT_FETCH_BBOX),
      bbox_order = "W,S,E,N",
      row_order = "north_to_south_row_major"
    ),
    leads_common = integer(0),
    leads = list(),
    fields = stats::setNames(lapply(BIAS_FIELDS, function(spec) list(
      ecmwf_param = spec$ecmwf,
      gfs_field = spec$gfs,
      gfs_unit = spec$gfs_unit,
      conversion = spec$conversion,
      semantics = spec$semantics,
      by_lead = list()
    )), field_keys),
    limitations = limitations,
    errors = character(0)
  )

  if (!file.exists(ecmwf_path)) {
    report$status <- "ecmwf_missing"
    report$errors <- c(report$errors,
                       paste0("ECMWF artifact not found: ", ecmwf_path))
    return(report)
  }
  if (!file.exists(gfs_path)) {
    report$status <- "gfs_missing"
    report$errors <- c(report$errors,
                       paste0("GFS artifact not found: ", gfs_path))
    return(report)
  }

  ecmwf <- tryCatch(fromJSON(ecmwf_path, simplifyVector = TRUE),
                    error = function(e) e)
  if (inherits(ecmwf, "error") || !is.list(ecmwf)) {
    report$status <- "ecmwf_invalid"
    report$errors <- c(report$errors,
                       paste0("ECMWF artifact is not valid JSON: ",
                              if (inherits(ecmwf, "error")) conditionMessage(ecmwf) else "not an object"))
    return(report)
  }
  gfs <- tryCatch(fromJSON(gfs_path, simplifyVector = TRUE),
                  error = function(e) e)
  if (inherits(gfs, "error") || !is.list(gfs)) {
    report$status <- "gfs_invalid"
    report$errors <- c(report$errors,
                       paste0("GFS artifact is not valid JSON: ",
                              if (inherits(gfs, "error")) conditionMessage(gfs) else "not an object"))
    return(report)
  }

  ec_cycle <- canon_cycle(ecmwf$cycle_utc)
  gfs_cycle <- canon_cycle(gfs$cycle_utc)
  ec_model_key <- trimws(as.character(ecmwf$model_key %||% DEFAULT_MODEL))[1]
  ec_resolution <- trimws(as.character(ecmwf$resolution %||% DEFAULT_RESOLUTION))[1]
  if (is.na(ec_model_key) || !nzchar(ec_model_key)) ec_model_key <- DEFAULT_MODEL
  if (is.na(ec_resolution) || !nzchar(ec_resolution)) ec_resolution <- DEFAULT_RESOLUTION
  report$model_key <- ec_model_key
  report$resolution <- ec_resolution
  report$model <- as.character(ecmwf$model %||%
    model_profile(ec_model_key, ec_resolution)$label)[1]
  report$inputs$ecmwf$model_key <- ec_model_key
  report$inputs$ecmwf$resolution <- ec_resolution
  report$inputs$ecmwf$model <- report$model
  if (identical(ec_model_key, "aifs")) {
    report$limitations <- c(report$limitations,
      "the ECMWF artifact is AIFS, which publishes no 10fg or mucape; those fields stay not_comparable and are not substituted with IFS values")
  }
  report$inputs$ecmwf$cycle_utc <- ec_cycle
  report$inputs$ecmwf$step_hours <- suppressWarnings(as.integer(ecmwf$step_hours))
  report$inputs$ecmwf$available_fields <- I(as.character(ecmwf$available_fields))
  report$inputs$gfs$cycle_utc <- gfs_cycle
  if (!is.null(ecmwf$bbox)) {
    report$grid$bbox <- unname(as.numeric(ecmwf$bbox))
  }
  if (!is.na(ec_cycle) && !is.na(gfs_cycle) && !identical(ec_cycle, gfs_cycle)) {
    report$limitations <- c(report$limitations, sprintf(
      "ECMWF cycle %s and GFS cycle %s differ; the comparison is not time-aligned at the boundary",
      ec_cycle, gfs_cycle))
  }

  leads <- collect_ecmwf_leads(ecmwf, archive_dir)
  gfs_frames <- gfs$py_frames
  if (is.null(gfs_frames)) gfs_frames <- gfs$frames
  if (is.null(gfs_frames) || !is.list(gfs_frames)) {
    report$status <- "gfs_frames_missing"
    report$errors <- c(report$errors,
                       "GFS artifact has neither py_frames nor frames")
    return(report)
  }

  gfs_leads <- suppressWarnings(as.integer(names(gfs_frames)))
  gfs_leads <- gfs_leads[!is.na(gfs_leads)]
  ec_leads <- suppressWarnings(as.integer(names(leads)))
  common <- sort(intersect(ec_leads[!is.na(ec_leads)], gfs_leads))
  report$leads_common <- I(as.integer(common))

  if (!length(leads)) {
    report$status <- "no_ecmwf_leads"
    report$errors <- c(report$errors,
                       "No ECMWF per-lead field block could be read")
    return(report)
  }
  if (!length(common)) {
    report$status <- "no_common_leads"
    report$errors <- c(report$errors, sprintf(
      "No common leads between ECMWF (%s) and GFS (%s)",
      paste(ec_leads, collapse = ","), paste(gfs_leads, collapse = ",")))
    return(report)
  }

  for (lead in common) {
    key <- as.character(lead)
    ec_frame <- leads[[key]]
    gf_frame <- gfs_frames[[key]]
    report$leads[[lead_label(lead)]] <- list(
      lead_hours = as.integer(lead),
      ecmwf_source = ec_frame$source,
      ecmwf_cycle_utc = ec_frame$cycle_utc,
      gfs_cycle_utc = gfs_cycle
    )
    for (spec in BIAS_FIELDS) {
      comp <- compare_bias_field(
        spec,
        if (is.list(ec_frame$fields)) ec_frame$fields[[spec$ecmwf]] else NULL,
        if (is.list(gf_frame)) gf_frame[[spec$gfs]] else NULL,
        expected_cells = TARGET_NX * TARGET_NY
      )
      comp$lead_hours <- as.integer(lead)
      report$fields[[spec$key]]$by_lead[[lead_label(lead)]] <- comp
    }
  }

  ok_any <- any(vapply(field_keys, function(k) {
    any(vapply(report$fields[[k]]$by_lead, function(c) {
      identical(as.character(c$status)[1], "ok")
    }, logical(1)))
  }, logical(1)))
  report$status <- if (ok_any) "ok" else "no_comparable_fields"
  report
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

run_probe <- function(root, out, bbox, model = NULL) {
  started <- Sys.time()
  candidates <- cycle_candidates(started)
  errors <- character(0)
  limitations <- c(
    "probe scope: step 0 and at most one surface field; this is not an operational ingestion",
    "full step files were inventoried with HTTP HEAD but not downloaded (Phase 2)",
    "only the 0.25 degree tier was probed; --fetch --resolution 0p1 is the only 0.1 degree path",
    "no bias, skill or station comparison was performed"
  )

  keys <- names(MODELS)
  if (!is.null(model)) {
    keys <- keys[vapply(keys, function(k) identical(MODELS[[k]]$key, model),
                        logical(1))]
    limitations <- c(limitations,
      sprintf("probe restricted by --model %s to %s", model,
              paste(vapply(keys, function(k) MODELS[[k]]$label, character(1)),
                    collapse = ", ")))
  }

  models <- list()
  index_records <- list()
  for (key in keys) {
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
    model_filter = if (is.null(model)) "all" else model,
    resolution = DEFAULT_RESOLUTION,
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
  # Long leads use the step of the same number, not interpolation.
  stopifnot(identical(
    opendata_url(root, cy, "aifs-single", ext = "index", step = 48L),
    paste0(root, "/20261211/18z/aifs-single/0p25/oper/",
           "20261211180000-48h-oper-fc.index")
  ))
  # The 0.1 degree tier adds the -sfc split suffix before the extension.
  stopifnot(identical(
    opendata_url(root, cy, "ifs", ext = "index", step = 3L,
                 resol = "0p1", variant = "sfc"),
    paste0(root, "/20261211/18z/ifs/0p1/oper/",
           "20261211180000-3h-oper-fc-sfc.index")
  ))

  # --model / --resolution parsing and model profiles (pure).
  stopifnot(identical(parse_model(NULL), "ifs"),
            identical(parse_model("ifs"), "ifs"),
            identical(parse_model("AIFS"), "aifs"),
            identical(parse_model("aifs-single"), "aifs"))
  stopifnot(inherits(try(parse_model("gfs"), silent = TRUE), "try-error"))
  stopifnot(identical(parse_resolution(NULL), "0p25"),
            identical(parse_resolution("0p25"), "0p25"),
            identical(parse_resolution("0.25"), "0p25"),
            identical(parse_resolution("0p1"), "0p1"),
            identical(parse_resolution("0.1"), "0p1"))
  stopifnot(inherits(try(parse_resolution("0p5"), silent = TRUE), "try-error"))
  stopifnot(isTRUE(assert_supported("ifs", "0p25")),
            isTRUE(assert_supported("ifs", "0p1")),
            isTRUE(assert_supported("aifs", "0p25")))
  stopifnot(inherits(try(assert_supported("aifs", "0p1"), silent = TRUE),
                     "try-error"))
  ifs_prof <- model_profile("ifs", "0p25")
  aifs_prof <- model_profile("aifs", "0p25")
  p01_prof <- model_profile("ifs", "0p1")
  stopifnot(identical(ifs_prof$path, "ifs"),
            identical(aifs_prof$path, "aifs-single"),
            identical(aifs_prof$label, "AIFS Single 0.25"),
            is.null(ifs_prof$variant), identical(p01_prof$variant, "sfc"),
            identical(p01_prof$resolution_deg, "0.1"))
  # Model gaps are authoritative and never invented.
  stopifnot(!is.null(field_absent_in_model("aifs", "10fg")),
            !is.null(field_absent_in_model("aifs", "mucape")),
            !is.null(field_absent_in_model("aifs", "tprate")),
            is.null(field_absent_in_model("ifs", "10fg")),
            is.null(field_absent_in_model("aifs", "2t")))
  stopifnot(is.null(empty_field("10fg", "missing_in_index")$values))

  # Lead-to-step mapping is the identity and is bounded by 0..48 h.
  stopifnot(identical(step_for_lead(0L), 0L),
            identical(step_for_lead(48L), 48L),
            identical(step_for_lead(3), 3L))
  stopifnot(inherits(try(step_for_lead(49), silent = TRUE), "try-error"))
  stopifnot(inherits(try(step_for_lead(-1), silent = TRUE), "try-error"))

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

  # --- Fetch-mode unit tests (pure; no network, no terra) ------------------

  # 2t: Kelvin is converted, Celsius and unknown-but-physical values are not.
  k <- convert_units("2t", c(273.15, 300), "K")
  stopifnot(identical(k$conversion, "K_to_degC"),
            all(abs(k$values - c(0, 26.85)) < 1e-9),
            identical(k$unit, "degC"),
            identical(k$unit_reported, "K"))
  cels <- convert_units("2t", c(20, 30), "C")
  stopifnot(identical(cels$conversion, "none_reported_degC"),
            identical(cels$values, c(20, 30)))
  # An unrecognised unit near 100 C is still left in Celsius, not shifted.
  miss <- convert_units("2t", c(20, 30), NA_character_)
  stopifnot(identical(miss$conversion, "none_assumed_degC"),
            identical(miss$values, c(20, 30)),
            is.na(miss$unit_reported), identical(miss$unit_assumed, "degC"))

  # msl: Pa -> hPa, hPa untouched, unknown magnitude drives the inference.
  pa <- convert_units("msl", c(101300, 100000), "Pa")
  stopifnot(identical(pa$conversion, "Pa_to_hPa"),
            all(abs(pa$values - c(1013, 1000)) < 1e-9),
            identical(pa$unit, "hPa"))
  hpa <- convert_units("msl", c(1013, 1000), "hPa")
  stopifnot(identical(hpa$conversion, "none_reported_hPa"),
            identical(hpa$values, c(1013, 1000)))

  # tp: metres -> millimetres; kg m-2 is already numerically mm.
  tp_m <- convert_units("tp", c(0.001, 0.01), "m")
  stopifnot(identical(tp_m$conversion, "m_to_mm"),
            all(abs(tp_m$values - c(1, 10)) < 1e-9),
            identical(tp_m$unit, "mm"))
  tp_kg <- convert_units("tp", c(0.5, 12), "kg m**-2")
  stopifnot(identical(tp_kg$conversion, "none_kg_m2_equivalent_to_mm"),
            identical(tp_kg$values, c(0.5, 12)))
  # Unknown tp unit with no model context is not multiplied by 1000.
  tp_na <- convert_units("tp", c(0.5, 12), NA_character_)
  stopifnot(identical(tp_na$conversion, "none_unit_unverified"),
            identical(tp_na$values, c(0.5, 12)), is.na(tp_na$unit))
  # Open Data GRIB lacks unit strings; documented parameter encoding applies.
  tp_ifs <- convert_units("tp", c(0.01, 0.05), "-", model = "ifs")
  stopifnot(identical(tp_ifs$unit, "mm"),
            identical(tp_ifs$conversion, "ecmwf_ifs_tp_m_to_mm_documented"),
            all(abs(tp_ifs$values - c(10, 50)) < 1e-9))
  tp_aifs <- convert_units("tp", c(0.5, 12), "-", model = "aifs")
  stopifnot(identical(tp_aifs$unit, "mm"),
            identical(tp_aifs$conversion, "ecmwf_aifs_tp_kg_m2_to_mm_documented"),
            identical(tp_aifs$values, c(0.5, 12)))

  # Wind stays in m/s unless the reported unit is km/h.
  w <- convert_units("10u", c(5, 10), "m s**-1")
  stopifnot(identical(w$conversion, "none_reported_ms"),
            identical(w$values, c(5, 10)), identical(w$unit, "m/s"))
  w_kmh <- convert_units("10fg", c(36, 72), "km h**-1")
  stopifnot(identical(w_kmh$conversion, "kmh_to_ms"),
            all(abs(w_kmh$values - c(10, 20)) < 1e-9))
  cape <- convert_units("mucape", c(1500, 3000), "J kg**-1")
  stopifnot(identical(cape$conversion, "none_reported_Jkg"),
            identical(cape$values, c(1500, 3000)),
            identical(cape$unit, "J/kg"))

  # Missing cells stay NA, never zero-filled.
  na_conv <- convert_units("10v", c(1, NA_real_, 3), "m s**-1")
  stopifnot(is.na(na_conv$values[2]))

  # Row-major flattening: row 1 west->east, then row 2 southward.
  m <- matrix(c(11, 12, 13,
                21, 22, 23), nrow = 2, byrow = TRUE)
  stopifnot(identical(flatten_row_major(m), c(11, 12, 13, 21, 22, 23)))

  # Field selection from a parsed index, including an absent parameter.
  fetch_lines <- c(
    '{"date":"20261211","time":"1800","stream":"oper","levtype":"sfc","step":"0","param":"2t","_offset":0,"_length":319270}',
    '{"date":"20261211","time":"1800","stream":"oper","levtype":"sfc","step":"0","param":"msl","_offset":319270,"_length":300000}',
    '{"date":"20261211","time":"1800","stream":"oper","levtype":"sfc","step":"0","param":"tp","_offset":619270,"_length":300000}'
  )
  fidx <- tempfile(fileext = ".index")
  writeLines(fetch_lines, fidx)
  frecs <- read_index(fidx)
  r_2t <- select_field_record(frecs, "2t")
  stopifnot(identical(r_2t$param, "2t"), r_2t$offset == 0, r_2t$length == 319270)
  stopifnot(is.null(select_field_record(frecs, "mucape")))
  # A pressure-level record must not be picked as a surface field.
  stopifnot(is.null(select_field_record(frecs, "t")))

  # --out directory handling: no extension or existing dir -> append name.
  stopifnot(identical(resolve_fetch_out("/tmp/ecmwf_fetch_test"),
                      file.path("/tmp/ecmwf_fetch_test", basename(DEFAULT_FETCH_OUT))))
  stopifnot(identical(resolve_fetch_out("/tmp/x.json"), "/tmp/x.json"))
  stopifnot(identical(resolve_fetch_out(DEFAULT_FETCH_OUT), DEFAULT_FETCH_OUT))

  # bbox constants match config.yml (W, S, E, N) and the product grid.
  stopifnot(identical(DEFAULT_FETCH_BBOX, c(-63.5, -28.5, -53.5, -19.0)))
  stopifnot(TARGET_NX * TARGET_NY == 27225)
  stopifnot(identical(FETCH_FIELDS,
                      c("2t", "10u", "10v", "msl", "10fg", "mucape", "tp")))

  # --- Multi-lead and archive tests (pure; no network) ---------------------

  # --leads parsing: sorted, de-duplicated, validated.
  stopifnot(identical(parse_leads("0,3,6"), c(0L, 3L, 6L)))
  stopifnot(identical(parse_leads("6,0,3,3"), c(0L, 3L, 6L)))
  stopifnot(identical(parse_leads(NULL), DEFAULT_FETCH_LEADS))
  stopifnot(identical(parse_leads(c(12, 0)), c(0L, 12L)))
  stopifnot(identical(parse_leads("0,6,12,24,48"),
                      c(0L, 6L, 12L, 24L, 48L)))
  stopifnot(identical(parse_leads("48"), 48L))
  stopifnot(inherits(try(parse_leads("0,x"), silent = TRUE), "try-error"))
  stopifnot(inherits(try(parse_leads("-1"), silent = TRUE), "try-error"))
  stopifnot(inherits(try(parse_leads(""), silent = TRUE), "try-error"))
  stopifnot(inherits(try(parse_leads("49"), silent = TRUE), "try-error"))
  stopifnot(inherits(try(parse_leads("400"), silent = TRUE), "try-error"))

  # Snapshot names are deterministic per model/resolution/cycle/lead, never
  # contain colons and cannot collide between IFS and AIFS.
  stopifnot(identical(snapshot_name(cy, 3L),
                      "ecmwf_open_ifs_0p25_20261211T1800Z_003h.json"))
  stopifnot(identical(snapshot_name(cy, 0L),
                      "ecmwf_open_ifs_0p25_20261211T1800Z_000h.json"))
  stopifnot(identical(snapshot_name(cy, 3L, "aifs", "0p25"),
                      "ecmwf_open_aifs_0p25_20261211T1800Z_003h.json"))
  stopifnot(!identical(snapshot_name(cy, 3L, "ifs", "0p25"),
                       snapshot_name(cy, 3L, "aifs", "0p25")))
  stopifnot(!identical(snapshot_name(cy, 3L, "ifs", "0p25"),
                       snapshot_name(cy, 3L, "ifs", "0p1")))
  sp <- snapshot_parts("ecmwf_open_aifs_0p25_20261211T1800Z_048h.json")
  stopifnot(identical(sp$model, "aifs"),
            identical(sp$resolution, "0p25"),
            identical(sp$cycle, "2026-12-11T18:00:00Z"),
            identical(sp$lead, 48L))

  # Step-aware field selection: the same parameter at two steps must resolve
  # to the record that belongs to the requested lead.
  multi_lines <- c(
    '{"date":"20261211","time":"1800","stream":"oper","levtype":"sfc","step":"0","param":"tp","_offset":100,"_length":300000}',
    '{"date":"20261211","time":"1800","stream":"oper","levtype":"sfc","step":"3","param":"tp","_offset":900,"_length":300000}'
  )
  mfidx <- tempfile(fileext = ".index")
  writeLines(multi_lines, mfidx)
  mrecs <- read_index(mfidx)
  stopifnot(identical(select_field_record(mrecs, "tp", step = 0)$offset, 100))
  stopifnot(identical(select_field_record(mrecs, "tp", step = 3)$offset, 900))
  unlink(mfidx)

  # SHA-256 of a known payload.
  hash_file <- tempfile()
  writeBin(charToRaw("abc"), hash_file)
  h_abc <- sha256_file(hash_file)
  unlink(hash_file)
  if (!is.na(h_abc)) {
    stopifnot(identical(
      h_abc,
      "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    ))
  }

  # Archive snapshots are immutable and the manifest is appended only once.
  adir <- tempfile("ecmwf_archive_")
  aman <- file.path(adir, DEFAULT_ARCHIVE_MANIFEST)
  apayload <- list(
    available_fields = c("2t"), missing_fields = character(0),
    fields = list(), cycle_utc = utc_stamp(cy), step_hours = 3L
  )
  s1 <- archive_lead_snapshot(adir, cy, 3L, apayload, aman,
                               model = "aifs", resolution = "0p25")
  s2 <- archive_lead_snapshot(adir, cy, 3L, apayload, aman,
                               model = "aifs", resolution = "0p25")
  stopifnot(file.exists(s1$file), identical(s1$file, s2$file))
  stopifnot(!is.na(s1$sha256), identical(s1$sha256, s2$sha256))
  stopifnot(identical(s1$status, "created"), identical(s2$status, "unchanged"))
  stopifnot(grepl("ecmwf_open_aifs_0p25_", basename(s1$file)))
  aman_lines <- readLines(aman, warn = FALSE)
  stopifnot(length(aman_lines) == 1L)
  aentry <- fromJSON(aman_lines[1])
  stopifnot(identical(aentry$rel_path, s1$rel_path),
            identical(aentry$model, "aifs"),
            identical(aentry$resolution, "0p25"),
            identical(as.integer(aentry$lead_hours), 3L),
            nchar(aentry$sha256) == 64L)
  # IFS and AIFS snapshots of the same cycle/lead are different files.
  s3 <- archive_lead_snapshot(adir, cy, 3L, apayload, aman,
                               model = "ifs", resolution = "0p25")
  stopifnot(!identical(s3$file, s1$file), file.exists(s3$file))
  unlink(adir, recursive = TRUE)

  # --- Retention tests (pure; temporary directory, no network) ------------

  stopifnot(identical(parse_keep_runs(NULL), as.integer(DEFAULT_KEEP_RUNS)))
  stopifnot(identical(parse_keep_runs("3"), 3L))
  stopifnot(inherits(try(parse_keep_runs("0"), silent = TRUE), "try-error"))
  stopifnot(inherits(try(parse_keep_runs("-2"), silent = TRUE), "try-error"))
  stopifnot(inherits(try(parse_keep_runs("x"), silent = TRUE), "try-error"))

  # Canonical cycle parsing must preserve the hour (as.POSIXct alone can drop
  # the time from an ISO string with a trailing Z).
  stopifnot(identical(canon_cycle("2026-12-10T06:00:00Z"), "2026-12-10T06:00:00Z"),
            identical(canon_cycle("2026-12-10T18:00:00Z"), "2026-12-10T18:00:00Z"),
            canon_cycle("2026-12-10T06:00:00Z") !=
              canon_cycle("2026-12-10T18:00:00Z"))

  # Snapshot names map back to their cycle in both conventions; malformed
  # names are ignored. Legacy names are interpreted as IFS 0.25.
  stopifnot(identical(snapshot_cycle("ecmwf_open_20261211T1800Z_003h.json"),
                      "2026-12-11T18:00:00Z"))
  stopifnot(identical(
    snapshot_cycle("ecmwf_open_aifs_0p25_20261211T1800Z_003h.json"),
    "2026-12-11T18:00:00Z"))
  legacy_parts <- snapshot_parts("ecmwf_open_20261211T1800Z_003h.json")
  stopifnot(identical(legacy_parts$model, "ifs"),
            identical(legacy_parts$resolution, "0p25"))
  stopifnot(is.na(snapshot_cycle("ecmwf_open_20261211T1800Z_3h.json")))
  stopifnot(is.na(snapshot_cycle("manifest.jsonl")))

  rdir <- tempfile("ecmwf_prune_")
  dir.create(rdir, recursive = TRUE, showWarnings = FALSE)
  rman <- file.path(rdir, DEFAULT_ARCHIVE_MANIFEST)
  rcycles <- as.POSIXct(
    c("2026-12-10 00:00:00", "2026-12-10 06:00:00",
      "2026-12-10 12:00:00", "2026-12-10 18:00:00"),
    tz = "UTC"
  )
  for (i in seq_along(rcycles)) {
    rname <- snapshot_name(rcycles[i], i - 1L)
    writeLines("{}", file.path(rdir, rname))
    append_manifest(rman, list(
      timestamp_utc = utc_stamp(rcycles[i]), source = "ecmwf_open",
      cycle_utc = utc_stamp(rcycles[i]), lead_hours = as.integer(i - 1L),
      rel_path = rname, bytes = 2, sha256 = strrep("a", 64),
      status = "created"
    ))
  }
  writeLines("keep", file.path(rdir, "README.txt"))

  r1 <- prune_archive(rdir, 2L, current_cycle = utc_stamp(rcycles[4]))
  stopifnot(
    identical(r1$kept_cycles, c(utc_stamp(rcycles[4]), utc_stamp(rcycles[3]))),
    identical(sort(r1$deleted_snapshots),
              sort(c(snapshot_name(rcycles[1], 0L), snapshot_name(rcycles[2], 1L)))),
    r1$snapshots_before == 4L, r1$snapshots_deleted == 2L,
    r1$snapshots_after == 2L,
    r1$manifest_lines_before == 4L, r1$manifest_lines_deleted == 2L,
    r1$manifest_lines_after == 2L, isTRUE(r1$changed)
  )
  stopifnot(file.exists(file.path(rdir, "README.txt")))
  kept_lines <- readLines(rman, warn = FALSE)
  stopifnot(length(kept_lines) == 2L)
  kept_records <- read_manifest(rman)
  stopifnot(all(vapply(kept_records, function(e) {
    e$cycle_utc %in% c(utc_stamp(rcycles[3]), utc_stamp(rcycles[4]))
  }, logical(1))))

  # Deterministic and idempotent: a second prune changes nothing.
  r2 <- prune_archive(rdir, 2L, current_cycle = utc_stamp(rcycles[4]))
  stopifnot(r2$snapshots_deleted == 0L, r2$manifest_lines_deleted == 0L,
            identical(r2$kept_cycles, r1$kept_cycles), !isTRUE(r2$changed))
  # The current cycle is never pruned, even with keep_runs = 1.
  r3 <- prune_archive(rdir, 1L, current_cycle = utc_stamp(rcycles[4]))
  stopifnot(identical(r3$kept_cycles, utc_stamp(rcycles[4])),
            r3$snapshots_after == 1L)
  unlink(rdir, recursive = TRUE)

  # --- Bias tests (pure; synthetic arrays, no network) ---------------------

  # diffs = 1, 0, -2 -> bias -1/3, MAE 1, RMSE sqrt(5/3), n = 3.
  bs <- bias_stats(c(1, 2, 3, NA), c(0, 2, 5, 4))
  stopifnot(
    bs$n_valid == 3L, bs$n_total == 4L,
    abs(bs$bias - (-1 / 3)) < 1e-12,
    abs(bs$mae - 1) < 1e-12,
    abs(bs$rmse - sqrt(5 / 3)) < 1e-12,
    abs(bs$correlation - stats::cor(c(1, 2, 3), c(0, 2, 5))) < 1e-12
  )
  # Identical constant arrays: zero bias/MAE/RMSE; correlation is undefined
  # (zero variance) and must stay NA, not be fabricated as 1.
  same <- bias_stats(rep(5, 4), rep(5, 4))
  stopifnot(same$bias == 0, same$mae == 0, same$rmse == 0,
            is.na(same$correlation))
  none <- bias_stats(c(NA, NA), c(1, 2))
  stopifnot(none$n_valid == 0L, is.na(none$bias), is.na(none$mae),
            is.na(none$rmse), is.na(none$correlation))

  spec_for <- function(key) {
    BIAS_FIELDS[[which(vapply(BIAS_FIELDS, function(s) s$key == key, logical(1)))]]
  }

  # Direct hPa comparison, valid pairs only.
  msl_cmp <- compare_bias_field(
    spec_for("msl"),
    list(status = "ok", unit = "hPa", values = c(1013, 1000, NA)),
    c(1012, 1004, 900)
  )
  stopifnot(msl_cmp$status == "ok", msl_cmp$n_valid == 2L,
            abs(msl_cmp$bias - (-1.5)) < 1e-4,
            abs(msl_cmp$mae - 2.5) < 1e-4,
            abs(msl_cmp$rmse - sqrt((1^2 + 4^2) / 2)) < 1e-4)

  # Gust conversion: 10 and 20 m/s equal 36 and 72 km/h, so the bias is zero.
  gust_cmp <- compare_bias_field(
    spec_for("10fg"),
    list(status = "ok", unit = "m/s", values = c(10, 20)),
    c(36, 72)
  )
  stopifnot(gust_cmp$status == "ok", gust_cmp$n_valid == 2L,
            abs(gust_cmp$bias) < 1e-12, abs(gust_cmp$mae) < 1e-12,
            abs(gust_cmp$rmse) < 1e-12)

  # Unit gates: an unverified tp stays not_comparable, a verified mm is used.
  bad_unit <- compare_bias_field(
    spec_for("10fg"),
    list(status = "ok", unit = "km/h", values = c(10, 20)), c(36, 72)
  )
  stopifnot(bad_unit$status == "not_comparable",
            grepl("unit", bad_unit$reason))
  tp_unverified <- compare_bias_field(
    spec_for("tp"),
    list(status = "ok", unit = NA_character_, values = c(1, 2)), c(1, 2)
  )
  stopifnot(tp_unverified$status == "not_comparable",
            identical(tp_unverified$reason, "ecmwf_unit_not_mm"))
  tp_mm <- compare_bias_field(
    spec_for("tp"),
    list(status = "ok", unit = "mm", values = c(1, 2)), c(1, 2)
  )
  stopifnot(tp_mm$status == "ok", tp_mm$bias == 0)

  # Structural failures are explicit, never forced.
  size_cmp <- compare_bias_field(
    spec_for("msl"),
    list(status = "ok", unit = "hPa", values = c(1, 2, 3)), c(1, 2)
  )
  stopifnot(size_cmp$status == "not_comparable",
            identical(size_cmp$reason, "grid_size_mismatch"))
  wrong_grid <- compare_bias_field(
    spec_for("msl"),
    list(status = "ok", unit = "hPa", values = c(1, 2)), c(1, 2),
    expected_cells = TARGET_NX * TARGET_NY
  )
  stopifnot(wrong_grid$status == "not_comparable",
            identical(wrong_grid$reason, "unexpected_grid_size"))
  miss_cmp <- compare_bias_field(spec_for("msl"), NULL, c(1, 2))
  stopifnot(miss_cmp$status == "not_comparable",
            identical(miss_cmp$reason, "ecmwf_field_not_ok"))

  # Same-cycle snapshots add leads; a different cycle is ignored.
  fake_ec <- list(
    step_hours = 3L, cycle_utc = utc_stamp(cy),
    fields = list(msl = list(status = "ok", unit = "hPa", values = c(1012)))
  )
  fake_dir <- tempfile("ecmwf_bias_archive_")
  dir.create(fake_dir, recursive = TRUE, showWarnings = FALSE)
  write_report(
    list(step_hours = 0L, cycle_utc = utc_stamp(cy), fields = fake_ec$fields),
    file.path(fake_dir, snapshot_name(cy, 0L))
  )
  write_report(
    list(step_hours = 6L, cycle_utc = utc_stamp(cy - 6 * 3600),
         fields = fake_ec$fields),
    file.path(fake_dir, snapshot_name(cy - 6 * 3600, 6L))
  )
  # An AIFS snapshot of the same cycle must not extend the IFS artifact.
  write_report(
    list(step_hours = 12L, cycle_utc = utc_stamp(cy),
         fields = fake_ec$fields),
    file.path(fake_dir, snapshot_name(cy, 12L, "aifs", "0p25"))
  )
  got <- collect_ecmwf_leads(fake_ec, fake_dir)
  stopifnot(identical(sort(as.integer(names(got))), c(0L, 3L)))
  stopifnot(identical(got[["3"]]$source, "latest_artifact"))
  stopifnot(identical(got[["0"]]$source, snapshot_name(cy, 0L)))
  unlink(fake_dir, recursive = TRUE)

  # End-to-end bias wiring on a full 165 x 165 synthetic grid.
  n_cells <- TARGET_NX * TARGET_NY
  tmp_e <- tempfile(fileext = ".json")
  tmp_g <- tempfile(fileext = ".json")
  write_report(list(
    step_hours = 0L, cycle_utc = utc_stamp(cy), bbox = DEFAULT_FETCH_BBOX,
    available_fields = FETCH_FIELDS,
    fields = list(
      msl = list(status = "ok", unit = "hPa", values = rep(1012, n_cells)),
      `10fg` = list(status = "ok", unit = "m/s", values = rep(10, n_cells)),
      mucape = list(status = "ok", unit = "J/kg", values = rep(1000, n_cells)),
      tp = list(status = "ok", unit = "mm", values = rep(2, n_cells))
    )
  ), tmp_e, pretty = FALSE)
  write_report(list(
    cycle_utc = utc_stamp(cy),
    py_frames = list(`0` = list(
      qnh_hpa = rep(1013, n_cells), gust_kmh = rep(36, n_cells),
      cape_jkg = rep(1000, n_cells), rain_mmh = rep(2, n_cells)
    ))
  ), tmp_g, pretty = FALSE)
  br <- run_bias(tmp_e, tmp_g, archive_dir = tempfile("no_archive_"))
  stopifnot(
    identical(br$status, "ok"),
    identical(as.integer(br$leads_common), 0L),
    br$fields$msl$by_lead[["0h"]]$n_valid == n_cells,
    abs(br$fields$msl$by_lead[["0h"]]$bias - (-1)) < 1e-9,
    abs(br$fields[["10fg"]]$by_lead[["0h"]]$bias) < 1e-9,
    abs(br$fields$mucape$by_lead[["0h"]]$bias) < 1e-9,
    identical(br$fields$tp$by_lead[["0h"]]$status, "ok")
  )
  unlink(c(tmp_e, tmp_g))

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

usage <- function() {
  cat(
    "Usage: Rscript scripts/fetch_nwp_ecmwf_open.R",
    " [--probe | --fetch | --bias | --selftest] [--out FILE|DIR]",
    " [--model ifs|aifs] [--resolution 0p25|0p1]",
    " [--leads HOURS] [--archive-dir DIR] [--keep-runs N]",
    " [--ecmwf FILE] [--gfs FILE]\n",
    "  --probe        check cycles/fields over the network (default output in datos/outputs)\n",
    "  --fetch        byte-range fetch of the minimal field set for Paraguay\n",
    "  --bias         model-to-model ECMWF vs GFS comparison (no observations)\n",
    "  --selftest     offline checks of URLs, models, resolutions, leads, units, retention and bias\n",
    "  --out FILE     output path; for --fetch a directory (or a path without .json)\n",
    "                 appends the model-specific latest file name, e.g. ",
    basename(DEFAULT_FETCH_OUT), "\n",
    "  --model NAME   ifs (default) or aifs (aifs-single is an alias); --probe with\n",
    "                 --model inventories only that model\n",
    "  --resolution R 0p25 (default) or 0p1; 0p1 is IFS-only and reads the -sfc split.\n",
    "                 AIFS has no 0.1 degree tier\n",
    "  --leads LIST   comma-separated lead hours for --fetch, 0..", MAX_LEAD_HOURS,
    " h (default ",
    paste(DEFAULT_FETCH_LEADS, collapse = ","), "); each lead uses the step of the same\n",
    "                 number and is lead_missing when that step index is absent\n",
    "  --archive-dir  immutable per-model/resolution/cycle/lead snapshot directory (default ",
    DEFAULT_ARCHIVE_DIR, ")\n",
    "  --keep-runs N  newest cycles kept by --fetch retention (default ",
    DEFAULT_KEEP_RUNS, ")\n",
    "  --ecmwf FILE   ECMWF artifact for --bias (default ", DEFAULT_ECMWF_ARTIFACT, "); the\n",
    "                 artifact's own model/resolution metadata drives the comparison\n",
    "  --gfs FILE     GFS artifact for --bias (default ", DEFAULT_GFS_ARTIFACT, ")\n",
    "  defaults: --probe ", DEFAULT_OUT, "\n",
    "            --fetch ", DEFAULT_FETCH_OUT, " (IFS 0.25)\n",
    "            --bias  ", DEFAULT_BIAS_OUT, "\n",
    sep = ""
  )
}

print_probe <- function(report, path) {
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
}

print_fetch <- function(report, path) {
  cat("ECMWF Open Data fetch:", report$generated_utc, "\n")
  cat("  model:", report$model %||% "unknown",
      "| resolution:", report$resolution %||% "unknown", "deg\n")
  cat("  status:", report$status, "| cycle:", report$cycle_utc %||% "none",
      "| latest lead:", sprintf("%dh", report$step_hours), "\n")
  cat(sprintf("  leads requested: %s | available: %s\n",
              paste(report$leads_requested, collapse = ","),
              if (length(report$leads_available)) {
                paste(report$leads_available, collapse = ",")
              } else "none"))
  if (length(report$lead_results)) {
    for (label in names(report$lead_results)) {
      r <- report$lead_results[[label]]
      snap <- if (is.null(r$snapshot)) "not_written" else r$snapshot$status
      cat(sprintf("  lead %-4s %-13s | %d/%d fields | snapshot %s\n",
                  label, r$status,
                  length(r$available_fields), length(FETCH_FIELDS), snap))
    }
  }
  cat(sprintf("  grid: %d x %d = %d cells | %s\n",
              report$nx, report$ny, report$n_cells, report$row_order))
  for (p in names(report$fields)) {
    f <- report$fields[[p]]
    if (identical(f$status, "ok")) {
      cat(sprintf("  %-6s ok | %s (%s) | min %.2f mean %.2f max %.2f | %s B\n",
                  p, f$unit %||% "?", f$conversion,
                  f$min, f$mean, f$max,
                  format(f$bytes, scientific = FALSE)))
    } else {
      cat(sprintf("  %-6s %s | %s\n", p, f$status, f$error %||% ""))
    }
  }
  if (length(report$errors)) {
    cat("  errors:\n")
    for (msg in report$errors) cat("    -", msg, "\n")
  }
  if (length(report$limitations)) {
    cat("  limitations:\n")
    for (msg in report$limitations) cat("    -", msg, "\n")
  }
  arch <- report$archive
  if (!is.null(arch)) {
    cat(sprintf("  archive: %s | snapshots created %d, reused %d\n",
                arch$dir %||% "none",
                as.integer(arch$snapshots_written %||% 0L),
                as.integer(arch$snapshots_reused %||% 0L)))
    cat("           manifest:", arch$manifest %||% "none", "\n")
    ret <- arch$retention
    if (!is.null(ret)) {
      if (!is.null(ret$error)) {
        cat("           retention: error:", ret$error, "\n")
      } else {
        cat(sprintf("           retention: keep %d runs | %d/%d snapshots kept | %d/%d manifest lines kept\n",
                    as.integer(ret$keep_runs %||% 0L),
                    as.integer(ret$snapshots_after %||% 0L),
                    as.integer(ret$snapshots_before %||% 0L),
                    as.integer(ret$manifest_lines_after %||% 0L),
                    as.integer(ret$manifest_lines_before %||% 0L)))
      }
    }
  }
  cat("  output:", path, "\n")
}

print_bias <- function(report, path) {
  cat("ECMWF vs GFS model-to-model bias:", report$generated_utc, "\n")
  cat("  ECMWF model:", report$model %||% "unknown",
      "| resolution:", report$resolution %||% "unknown", "\n")
  cat("  status:", report$status, "| common leads:",
      if (length(report$leads_common)) paste(report$leads_common, collapse = ",") else "none",
      "\n")
  cat("  disclaimer:", report$disclaimer, "\n")
  cat(sprintf("  grid: %d x %d = %d cells | %s\n",
              report$grid$nx, report$grid$ny, report$grid$n_cells,
              report$grid$row_order %||% "unknown"))
  for (p in names(report$fields)) {
    f <- report$fields[[p]]
    for (label in names(f$by_lead)) {
      cmp <- f$by_lead[[label]]
      if (identical(cmp$status, "ok")) {
        cat(sprintf(
          "  %-6s lead %-4s | n %5d | bias %+9.4f %-5s | MAE %8.4f | RMSE %8.4f | r %6.3f\n",
          p, label, as.integer(cmp$n_valid), cmp$bias, f$gfs_unit,
          cmp$mae, cmp$rmse, cmp$correlation))
      } else {
        cat(sprintf("  %-6s lead %-4s | not_comparable: %s\n",
                    p, label, cmp$reason %||% "unknown"))
      }
    }
  }
  if (length(report$errors)) {
    cat("  errors:\n")
    for (msg in report$errors) cat("    -", msg, "\n")
  }
  if (length(report$limitations)) {
    cat("  limitations:\n")
    for (msg in report$limitations) cat("    -", msg, "\n")
  }
  cat("  output:", path, "\n")
}

main <- function() {
  get_opt <- function(flag) {
    i <- match(flag, args)
    if (is.na(i)) return(NULL)
    if (i == length(args) || startsWith(args[[i + 1]], "--")) {
      usage()
      quit(status = 2L)
    }
    args[[i + 1]]
  }

  out <- get_opt("--out")
  leads_raw <- get_opt("--leads")
  archive_dir <- get_opt("--archive-dir")
  keep_raw <- get_opt("--keep-runs")
  ecmwf_opt <- get_opt("--ecmwf")
  gfs_opt <- get_opt("--gfs")
  model_raw <- get_opt("--model")
  resolution_raw <- get_opt("--resolution")

  model <- tryCatch(parse_model(model_raw), error = function(e) {
    message("ERROR: ", conditionMessage(e))
    usage()
    quit(status = 2L)
  })
  resolution <- tryCatch(parse_resolution(resolution_raw), error = function(e) {
    message("ERROR: ", conditionMessage(e))
    usage()
    quit(status = 2L)
  })
  leads <- DEFAULT_FETCH_LEADS
  if (!is.null(leads_raw)) {
    leads <- tryCatch(parse_leads(leads_raw), error = function(e) {
      message("ERROR: ", conditionMessage(e))
      usage()
      quit(status = 2L)
    })
  }
  keep_runs <- tryCatch(parse_keep_runs(keep_raw), error = function(e) {
    message("ERROR: ", conditionMessage(e))
    usage()
    quit(status = 2L)
  })
  if (is.null(archive_dir)) archive_dir <- DEFAULT_ARCHIVE_DIR

  modes <- intersect(c("--probe", "--fetch", "--bias", "--selftest"), args)
  allowed <- c("--probe", "--fetch", "--bias", "--selftest",
               "--out", "--leads", "--archive-dir", "--keep-runs",
               "--ecmwf", "--gfs", "--model", "--resolution",
               if (!is.null(out)) out,
               if (!is.null(leads_raw)) leads_raw,
               if (!is.null(keep_raw)) keep_raw,
               if (!is.null(archive_dir)) archive_dir,
               if (!is.null(ecmwf_opt)) ecmwf_opt,
               if (!is.null(gfs_opt)) gfs_opt,
               if (!is.null(model_raw)) model_raw,
               if (!is.null(resolution_raw)) resolution_raw)
  unknown <- setdiff(args, allowed)
  if (length(unknown) || length(modes) != 1L) {
    usage()
    quit(status = 2L)
  }
  mode <- modes[[1]]
  if (mode == "--selftest") {
    selftest()
    return(invisible(NULL))
  }

  root <- Sys.getenv("ECMWF_OPEN_ROOT", unset = DEFAULT_ROOT)

  if (mode == "--probe") {
    if (!identical(resolution, DEFAULT_RESOLUTION)) {
      message("ERROR: --probe only inventories the 0.25 degree tier; use --fetch --resolution 0p1")
      usage()
      quit(status = 2L)
    }
    target <- if (is.null(out)) DEFAULT_OUT else out
    report <- run_probe(root, target, DEFAULT_BBOX,
                        model = if (is.null(model_raw)) NULL else model)
    path <- write_report(report, target)
    print_probe(report, path)
    return(invisible(NULL))
  }

  if (mode == "--bias") {
    if (!is.null(model_raw) || !is.null(resolution_raw)) {
      message("ERROR: --bias reads the model/resolution from the ECMWF artifact; it does not accept --model or --resolution")
      usage()
      quit(status = 2L)
    }
    target <- if (is.null(out)) DEFAULT_BIAS_OUT else out
    if (dir.exists(target) || !grepl("\\.json$", target, ignore.case = TRUE)) {
      target <- file.path(target, basename(DEFAULT_BIAS_OUT))
    }
    ecmwf_path <- if (is.null(ecmwf_opt)) DEFAULT_ECMWF_ARTIFACT else ecmwf_opt
    gfs_path <- if (is.null(gfs_opt)) DEFAULT_GFS_ARTIFACT else gfs_opt
    report <- run_bias(ecmwf_path, gfs_path, archive_dir = archive_dir)
    path <- write_report(report, target, pretty = FALSE)
    print_bias(report, path)
    return(invisible(NULL))
  }

  tryCatch(assert_supported(model, resolution), error = function(e) {
    message("ERROR: ", conditionMessage(e))
    usage()
    quit(status = 2L)
  })
  target <- resolve_fetch_out(out, default_fetch_out(model, resolution))
  report <- run_fetch(root, target, DEFAULT_FETCH_BBOX, TARGET_NX, TARGET_NY,
                      leads = leads, archive_dir = archive_dir,
                      keep_runs = keep_runs, model = model,
                      resolution = resolution)
  path <- write_report(report, target, pretty = FALSE)
  print_fetch(report, path)
  invisible(NULL)
}

tryCatch(
  main(),
  error = function(e) {
    message("ERROR: ", conditionMessage(e))
    quit(status = 1L)
  }
)
