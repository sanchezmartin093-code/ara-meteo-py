#!/usr/bin/env Rscript
# Probe or minimally fetch ECMWF Open Data (IFS 0.25 deg and AIFS Single
# 0.25 deg) without pretending to run a full operational ingestion.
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
#   1. Picks the newest published IFS 0.25 deg cycle (step 0) in the last
#      24 h, as in `--probe`.
#   2. For a small fixed field set (`2t`, `10u`, `10v`, `msl`, `10fg`,
#      `mucape`, `tp`) downloads ONLY the GRIB message of that field with an
#      HTTP byte-range request driven by the index `_offset`/`_length`.
#   3. Decodes with terra/GDAL, crops `[-63.5, -28.5, -53.5, -19.0]`,
#      resamples bilinearly to the 165 x 165 national grid and writes the
#      arrays in row-major north-to-south order.
#   4. Converts units explicitly and records both `unit_reported` and
#      `unit_assumed`; it never silently invents a unit.
#   5. Writes `datos/archive/nwp/ecmwf_open_latest.json` and exits 0 even when
#      there is no GRIB decoder, no cycle or one field fails: the JSON becomes
#      a diagnostic artifact so `make audit` is never broken.
#
# What this script deliberately does not do:
#   * No multi-step, multi-level ingestion and no lead-time handling.
#   * Only step 0 of one cycle; no historical archive and no bias or skill
#     validation against stations.
#   * The fetched JSON is not consumed by `clima-server` or the alert engine.
#
# Usage:
#   Rscript scripts/fetch_nwp_ecmwf_open.R --selftest
#   Rscript scripts/fetch_nwp_ecmwf_open.R --probe
#   Rscript scripts/fetch_nwp_ecmwf_open.R --probe --out /tmp/ecmwf_probe.json
#   Rscript scripts/fetch_nwp_ecmwf_open.R --fetch
#   Rscript scripts/fetch_nwp_ecmwf_open.R --fetch --out /tmp/ecmwf_fetch_test
#
# Exit codes:
#   0  probe/fetch finished (including "no GRIB support" and "no cycle found")
#   2  bad command line
#   1  unexpected internal error

suppressPackageStartupMessages({
  library(jsonlite)
})

# --- Constants -------------------------------------------------------------

DEFAULT_ROOT <- "https://data.ecmwf.int/forecasts"
DEFAULT_OUT <- "datos/outputs/ecmwf_open/ecmwf_open_probe.json"

# Minimal operational mode (`--fetch`): one step, one cycle, one fixed field set.
DEFAULT_FETCH_OUT <- "datos/archive/nwp/ecmwf_open_latest.json"
DEFAULT_FETCH_BBOX <- c(-63.5, -28.5, -53.5, -19.0)  # W, S, E, N (config.yml)
TARGET_NX <- 165L
TARGET_NY <- 165L
FETCH_MODEL <- "ifs_0p25"
FETCH_FIELDS <- c("2t", "10u", "10v", "msl", "10fg", "mucape", "tp")
FETCH_SOURCE <- "ECMWF IFS 0.25 deg Open Data (oper/fc, step 0)"
FETCH_LICENSE <- "CC BY 4.0"
FETCH_ATTRIBUTION <- "Contains modified ECMWF IFS data (CC BY 4.0)."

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
convert_units <- function(param, values, unit_reported) {
  u <- norm_unit(unit_reported)
  known <- !is.na(u)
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

# Picks the first usable index record for `param` at `levtype`. Returns NULL
# when the parameter is not advertised, so the caller records `null` and moves
# on instead of failing the whole run.
select_field_record <- function(records, param, levtype = "sfc") {
  hits <- Filter(function(r) {
    identical(as.character(r$param), param) &&
      identical(as.character(r$levtype), levtype)
  }, records)
  if (!length(hits)) return(NULL)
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
    rs <- terra::resample(subset, tmpl, method = "bilinear")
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

empty_field <- function(param, status, error = NA_character_) {
  list(
    field = param, status = status,
    unit = NA_character_, unit_reported = NA_character_,
    unit_assumed = NA_character_, conversion = "none",
    values = numeric(0), n = 0L,
    min = NA_real_, max = NA_real_, mean = NA_real_,
    bytes = NA_real_, offset = NA_real_, length = NA_real_,
    step = NA_character_, error = error
  )
}

# --- Fetch: main routine ---------------------------------------------------

run_fetch <- function(root, out, bbox = DEFAULT_FETCH_BBOX,
                      nx = TARGET_NX, ny = TARGET_NY, timeout = 30) {
  started <- Sys.time()
  errors <- character(0)
  digits_by_field <- c("2t" = 1, "10u" = 1, "10v" = 1, "msl" = 1,
                       "10fg" = 1, "mucape" = 0, "tp" = 2)
  limitations <- c(
    "minimal mode: step 0 of one cycle only; no lead time, no multi-step, no history",
    "only the 0.25 degree IFS deterministic tier is fetched; AIFS is not used",
    "each field is one GRIB message fetched with an HTTP byte-range request; full step files are never downloaded",
    "tp at step 0 is an accumulation over a zero-length window, so it carries no rainfall signal",
    "no bias, skill or station validation was performed; values are not approved for alerts",
    "the artifact is internal and is not connected to clima-server or the alert engine"
  )

  candidates <- cycle_candidates(started)
  attempts <- list()
  chosen <- NULL
  for (cy in candidates) {
    idx_url <- opendata_url(root, cy, MODELS[[FETCH_MODEL]]$model, ext = "index")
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
    source = FETCH_SOURCE,
    license = FETCH_LICENSE,
    attribution = FETCH_ATTRIBUTION,
    script = "scripts/fetch_nwp_ecmwf_open.R",
    mode = "fetch",
    model = MODELS[[FETCH_MODEL]]$label,
    step_hours = 0L,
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
    report
  }

  skip_all <- function(status, note) {
    stats::setNames(
      lapply(FETCH_FIELDS, function(p) empty_field(p, status, note)),
      FETCH_FIELDS
    )
  }

  if (!network_reachable) {
    report$status <- "network_unavailable"
    report$fields <- skip_all("not_attempted", "network unreachable")
    limitations <- c(limitations, "network unreachable; no ECMWF cycle could be checked")
    report$limitations <- limitations
    return(finish())
  }
  if (is.null(chosen)) {
    report$status <- "no_cycle_found"
    report$fields <- skip_all("not_attempted",
                               "no IFS 0.25 cycle found in the lookback window")
    limitations <- c(limitations,
      sprintf("no IFS 0.25 cycle found in the last %d h (404 on every candidate)",
              LOOKBACK_HOURS))
    report$limitations <- limitations
    return(finish())
  }

  report$cycle_utc <- utc_stamp(chosen$cycle)
  report$index_url <- chosen$index_url

  if (!grib_cap$grib_driver) {
    report$status <- "no_grib_decoder"
    limitations <- c(limitations,
      "terra/GDAL GRIB driver unavailable: byte-range download and decoding were skipped")
    report$limitations <- limitations
    report$fields <- stats::setNames(
      lapply(FETCH_FIELDS, function(p) empty_field(p, "no_grib_decoder",
                                                   "GDAL GRIB driver not available")),
      FETCH_FIELDS)
    return(finish())
  }

  index_file <- tempfile(pattern = "ecmwf_fetch_", fileext = ".index")
  got <- http_get(chosen$index_url, index_file, timeout = 60, retries = 2,
                  max_bytes = 2e6)
  if (!got$ok) {
    report$status <- "index_unavailable"
    report$fields <- skip_all("not_attempted",
                               "index manifest could not be downloaded")
    errors <- c(errors, paste0("index download failed: ", got$error))
    limitations <- c(limitations, "index manifest unavailable; no field was fetched")
    report$limitations <- limitations
    return(finish())
  }
  records <- read_index(index_file)
  unlink(index_file)
  if (!length(records)) {
    report$status <- "index_empty"
    report$fields <- skip_all("not_attempted",
                               "index contained no parseable records")
    errors <- c(errors, "index downloaded but contained no parseable records")
    report$limitations <- limitations
    return(finish())
  }
  report$index <- list(bytes = got$bytes, n_fields = length(records))

  grib_url <- opendata_url(root, chosen$cycle, MODELS[[FETCH_MODEL]]$model,
                           ext = "grib2")

  for (p in FETCH_FIELDS) {
    rec <- select_field_record(records, p)
    if (is.null(rec) || is.na(rec$offset) || is.na(rec$length)) {
      report$fields[[p]] <- empty_field(
        p, "missing_in_index",
        "parameter not advertised (or without offset/length) for levtype sfc in this cycle"
      )
      limitations <- c(limitations, sprintf("%s not advertised by this cycle; written as null", p))
      next
    }

    dest <- tempfile(pattern = paste0("ecmwf_", gsub("[^a-z0-9]", "", p), "_"),
                     fileext = ".grib2")
    range <- sprintf("%.0f-%.0f", rec$offset, rec$offset + rec$length - 1)
    downloaded <- http_get(grib_url, dest, timeout = 120, retries = 2,
                           range = range, max_bytes = rec$length + 65536)
    if (!downloaded$ok) {
      unlink(dest)
      report$fields[[p]] <- empty_field(
        p, "download_failed",
        paste0("byte-range download failed: ", downloaded$error)
      )
      errors <- c(errors, paste0(p, ": ", downloaded$error))
      next
    }

    decoded <- decode_field_grid(dest, bbox, nx, ny)
    unlink(dest)
    if (!isTRUE(decoded$ok)) {
      report$fields[[p]] <- empty_field(p, "decode_failed", decoded$error)
      errors <- c(errors, paste0(p, ": ", decoded$error))
      next
    }
    if (length(decoded$values) != (nx * ny)) {
      report$fields[[p]] <- empty_field(
        p, "decode_failed",
        sprintf("unexpected grid size: %d values, expected %d", length(decoded$values), nx * ny)
      )
      errors <- c(errors, paste0(p, ": unexpected grid size"))
      next
    }

    conv <- convert_units(p, decoded$values, decoded$unit_reported)
    vals <- round(conv$values, digits_by_field[[p]])
    finite <- vals[is.finite(vals)]
    report$fields[[p]] <- list(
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
      step = rec$step,
      error = NA_character_
    )
    report$available_fields <- c(report$available_fields, p)
  }

  report$status <- if (!length(report$available_fields)) {
    "fetch_failed"
  } else if (length(report$available_fields) < length(FETCH_FIELDS)) {
    "fetch_partial"
  } else {
    "fetch_ok"
  }
  report$limitations <- limitations
  finish()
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
  # Unknown tp unit is not multiplied by 1000 behind the user's back.
  tp_na <- convert_units("tp", c(0.5, 12), NA_character_)
  stopifnot(identical(tp_na$conversion, "none_unit_unverified"),
            identical(tp_na$values, c(0.5, 12)), is.na(tp_na$unit))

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
    " [--probe | --fetch | --selftest] [--out FILE|DIR]\n",
    "  --probe     check cycles/fields over the network (default output in datos/outputs)\n",
    "  --fetch     byte-range fetch of the minimal IFS 0.25 field set for Paraguay\n",
    "  --selftest  offline checks of URL building, index parsing, units and JSON writing\n",
    "  --out FILE  output path; for --fetch a directory (or a path without .json)\n",
    "              appends ", basename(DEFAULT_FETCH_OUT), "\n",
    "  defaults: --probe ", DEFAULT_OUT, "\n",
    "            --fetch ", DEFAULT_FETCH_OUT, "\n",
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
  cat("  status:", report$status, "| cycle:", report$cycle_utc %||% "none", "\n")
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
  cat("  output:", path, "\n")
}

main <- function() {
  out <- NULL
  out_idx <- match("--out", args)
  if (!is.na(out_idx)) {
    if (out_idx == length(args) || startsWith(args[[out_idx + 1]], "--")) {
      usage()
      quit(status = 2L)
    }
    out <- args[[out_idx + 1]]
  }
  modes <- intersect(c("--probe", "--fetch", "--selftest"), args)
  allowed <- c("--probe", "--fetch", "--selftest", "--out",
               if (!is.null(out)) out)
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
    target <- if (is.null(out)) DEFAULT_OUT else out
    report <- run_probe(root, target, DEFAULT_BBOX)
    path <- write_report(report, target)
    print_probe(report, path)
    return(invisible(NULL))
  }

  target <- resolve_fetch_out(out)
  report <- run_fetch(root, target, DEFAULT_FETCH_BBOX, TARGET_NX, TARGET_NY)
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
