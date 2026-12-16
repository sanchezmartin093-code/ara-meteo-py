#!/usr/bin/env Rscript
# Validate the ECMWF Open Data artifact against point observations (METAR).
#
# This is the station-observation counterpart of the model-to-model `--bias`
# mode in `scripts/fetch_nwp_ecmwf_open.R`. It answers a narrow question:
# when an ECMWF field is sampled at the nearest grid cell of a METAR station
# at the forecast valid time, how far is it from what the station reported?
#
# What it does:
#   1. Reads the ECMWF latest artifact (`--ecmwf`) and, to recover the leads
#      that the latest artifact does not carry, the same-cycle per-lead
#      snapshots in `--archive-dir`.
#   2. Reads a tidy METAR table (`--metar`, the contract written by
#      `scripts/parse_metar.R`) and keeps rows inside the artifact bbox.
#   3. For each requested lead (default 0/3/6 h) it computes the forecast
#      valid time `cycle_utc + lead`, pairs it with the nearest station report
#      within +/- 30 min, and samples the nearest 165 x 165 cell with no
#      interpolation.
#   4. Compares `2t` vs temperature (only when the table carries a temperature
#      column), `msl` vs `qnh_hpa`, `10fg` vs `gust_kmh` and `10u`/`10v` vs
#      the reported wind speed and direction. `tp` is deliberately NOT
#      compared because it is an accumulation and its ECMWF unit is still
#      unverified.
#   5. Writes a JSON report with `status`, `n_matches`, per-field/per-lead
#      statistics (n, bias, MAE, RMSE, correlation, per-station bias) and
#      notes. With no matched pair the status is `insufficient_data`; rows are
#      never fabricated and missing cells are never zero-filled.
#
# What it deliberately does not do:
#   * No interpolation, no neighbourhood/FSS score, no bootstrap CI and no
#     significance test. Grid cells and station points are not independent
#     samples and five stations in one 48 h case cannot establish skill.
#   * No precipitation comparison, no radar, no satellite and no DMH EMA data.
#   * It does not change any alert threshold and is not connected to
#     `clima-server` or the alert engine.
#
# Usage:
#   Rscript scripts/validate_ecmwf_stations.R
#   Rscript scripts/validate_ecmwf_stations.R --selftest
#   Rscript scripts/validate_ecmwf_stations.R \
#     --ecmwf datos/archive/nwp/ecmwf_open_latest.json \
#     --archive-dir datos/archive/nwp/ecmwf_open \
#     --metar auditoria/fase0_linea_base/2026-12-08/derivados/metar_tidy.csv \
#     --out /tmp/ecmwf_station_validation.json
#
# Exit codes:
#   0  validation finished (including `insufficient_data` and missing inputs,
#      so `make audit` is never broken by an absent artifact)
#   2  bad command line
#   1  unexpected internal error

suppressPackageStartupMessages({
  library(jsonlite)
})

# --- Constants -------------------------------------------------------------

DEFAULT_ECMWF <- "datos/archive/nwp/ecmwf_open_latest.json"
DEFAULT_ARCHIVE_DIR <- "datos/archive/nwp/ecmwf_open"
DEFAULT_METAR <- "auditoria/fase0_linea_base/2026-12-08/derivados/metar_tidy.csv"
DEFAULT_OUT <- "datos/outputs/ecmwf_station_validation.json"
DEFAULT_LEADS <- c(0L, 3L, 6L)
DEFAULT_TOL_MIN <- 30
DEFAULT_BBOX <- c(-63.5, -28.5, -53.5, -19.0)  # W, S, E, N (config.yml)
TARGET_NX <- 165L
TARGET_NY <- 165L
SNAPSHOT_RE <- "^ecmwf_open(_.*)?_[0-9]{8}T[0-9]{4}Z_[0-9]{3}h\\.json$"

# Built-in station catalog for the ICAOs present in the frozen 2026-12-08 METAR
# case. Coordinates are airport reference points in decimal degrees (about
# 0.01 deg, ~1 km, which is below the 0.25 deg model resolution). ICAOs absent
# from this catalog are reported and skipped, never silently geolocated.
STATIONS <- list(
  SGAS = list(name = "Silvio Pettirossi, Luque, Paraguay", lat = -25.2398, lon = -57.5192),
  SGES = list(name = "Guarani, Ciudad del Este, Paraguay", lat = -25.4546, lon = -54.8436),
  SGCO = list(name = "Concepcion, Paraguay", lat = -23.4418, lon = -57.4271),
  SGEN = list(name = "Encarnacion, Paraguay", lat = -27.3000, lon = -55.9000),
  SGGR = list(name = "Saltos del Guaira, Paraguay", lat = -24.0333, lon = -54.3500),
  SGLV = list(name = "Puerto Casado, Paraguay", lat = -22.2833, lon = -57.9333),
  SGME = list(name = "Mariscal Estigarribia, Paraguay", lat = -22.0167, lon = -60.6000),
  SGPC = list(name = "Pozo Colorado, Paraguay", lat = -23.5000, lon = -58.7833),
  SGPI = list(name = "Pilar, Paraguay", lat = -26.8815, lon = -58.3180),
  SGPJ = list(name = "Pedro Juan Caballero, Paraguay", lat = -22.6414, lon = -55.8300),
  SGSJ = list(name = "San Juan Bautista, Paraguay", lat = -26.6667, lon = -57.1333),
  SGSP = list(name = "San Pedro, Paraguay", lat = -24.0833, lon = -57.0833),
  SARC = list(name = "Corrientes, Argentina", lat = -27.4455, lon = -58.7619),
  SARE = list(name = "Resistencia, Argentina", lat = -27.4499, lon = -59.0561),
  SARP = list(name = "Posadas, Argentina", lat = -27.3858, lon = -55.9707),
  SARF = list(name = "Formosa, Argentina", lat = -26.2127, lon = -58.2281),
  SARI = list(name = "Puerto Iguazu, Argentina", lat = -25.7373, lon = -54.4734),
  SBPP = list(name = "Ponta Pora, Brazil", lat = -22.5500, lon = -55.7000),
  SBFI = list(name = "Foz do Iguacu, Brazil", lat = -25.5167, lon = -54.5833),
  SBCA = list(name = "Cascavel, Brazil", lat = -25.0000, lon = -53.5000)
)

# --- Small helpers ---------------------------------------------------------

`%||%` <- function(a, b) if (is.null(a)) b else a

utc_stamp <- function(t = Sys.time()) {
  format(t, "%Y-%m-%dT%H:%M:%SZ", tz = "UTC")
}

# Accepts the ISO-8601 stamps used by both inputs, with or without seconds
# and with or without the trailing `Z`. Anything unparseable becomes NA.
parse_utc <- function(x) {
  x <- trimws(as.character(x))
  y <- sub("Z$", "", x)
  out <- suppressWarnings(as.POSIXct(y, format = "%Y-%m-%dT%H:%M:%S", tz = "UTC"))
  bad <- is.na(out) & !is.na(y)
  if (any(bad)) {
    out[bad] <- suppressWarnings(as.POSIXct(y[bad], format = "%Y-%m-%dT%H:%M", tz = "UTC"))
  }
  out
}

round_or_na <- function(x, digits = 4) {
  if (length(x) != 1L || !is.finite(x)) return(NA_real_)
  round(x, digits)
}

wrap180 <- function(x) {
  (x + 180) %% 360 - 180
}

num <- function(x) suppressWarnings(as.numeric(x))

# A CSV logical can arrive as TRUE/FALSE, "TRUE"/"FALSE", 1/0 or blank.
as_flag <- function(x) {
  if (is.logical(x)) {
    x[is.na(x)] <- FALSE
    return(x)
  }
  toupper(trimws(as.character(x))) %in% c("TRUE", "T", "1", "YES")
}

# Drops values outside a plausible physical range. The count is kept so the
# report can say how many observations were discarded instead of hiding it.
sanitize_num <- function(x, lo, hi) {
  x <- num(x)
  bad <- is.finite(x) & (x < lo | x > hi)
  x[bad] <- NA_real_
  list(values = x, invalid = as.integer(sum(bad)))
}

pick_col <- function(df, candidates) {
  hit <- candidates[candidates %in% names(df)]
  if (length(hit)) hit[[1]] else NA_character_
}

# --- Paired statistics -----------------------------------------------------

# Bias is mean(forecast - observed) in the observation unit; positive means
# the model is higher. Only finite pairs are used.
scalar_stats <- function(fc, ob) {
  ok <- is.finite(fc) & is.finite(ob)
  n <- as.integer(sum(ok))
  out <- list(
    status = "insufficient_data",
    reason = "no_finite_pairs",
    n = n,
    bias = NA_real_,
    mae = NA_real_,
    rmse = NA_real_,
    correlation = NA_real_
  )
  if (n < 1L) return(out)
  d <- fc[ok] - ob[ok]
  out$status <- "ok"
  out$reason <- NA_character_
  out$bias <- round_or_na(mean(d))
  out$mae <- round_or_na(mean(abs(d)))
  out$rmse <- round_or_na(sqrt(mean(d^2)))
  if (n >= 2L) {
    sx <- stats::sd(fc[ok])
    sy <- stats::sd(ob[ok])
    if (is.finite(sx) && sx > 0 && is.finite(sy) && sy > 0) {
      out$correlation <- round_or_na(stats::cor(fc[ok], ob[ok]), 3)
    }
  }
  out
}

station_scalar_stats <- function(icao, fc, ob) {
  out <- list()
  for (ic in sort(unique(icao))) {
    sel <- icao == ic
    s <- scalar_stats(fc[sel], ob[sel])
    out[[length(out) + 1L]] <- list(
      icao = ic, n = s$n, bias = s$bias, mae = s$mae,
      rmse = s$rmse, correlation = s$correlation
    )
  }
  out
}

# Circular statistics: the signed bias is the mean of (forecast - observed)
# wrapped to [-180, 180]; the absolute error is the mean of |difference|.
direction_stats <- function(fc_dir, ob_dir, mask) {
  ok <- is.finite(fc_dir) & is.finite(ob_dir) & isTRUE(length(mask) > 0) & mask
  ok[is.na(ok)] <- FALSE
  n <- as.integer(sum(ok))
  out <- list(
    status = "insufficient_data",
    reason = "no_finite_pairs",
    n = n,
    mean_abs_error_deg = NA_real_,
    circular_bias_deg = NA_real_
  )
  if (n < 1L) return(out)
  d <- wrap180(fc_dir[ok] - ob_dir[ok])
  rad <- d * pi / 180
  out$status <- "ok"
  out$reason <- NA_character_
  out$mean_abs_error_deg <- round_or_na(mean(abs(d)), 2)
  out$circular_bias_deg <- round_or_na(atan2(mean(sin(rad)), mean(cos(rad))) * 180 / pi, 2)
  out
}

station_direction_stats <- function(icao, fc_dir, ob_dir, mask) {
  out <- list()
  for (ic in sort(unique(icao))) {
    sel <- icao == ic
    s <- direction_stats(fc_dir[sel], ob_dir[sel], mask[sel])
    out[[length(out) + 1L]] <- list(
      icao = ic, n = s$n,
      mean_abs_error_deg = s$mean_abs_error_deg,
      circular_bias_deg = s$circular_bias_deg
    )
  }
  out
}

# --- Grid and nearest-cell sampling ---------------------------------------

grid_from_artifact <- function(artifact) {
  bbox <- artifact$bbox
  if (is.null(bbox) || length(bbox) != 4 || any(!is.finite(num(bbox)))) {
    bbox <- DEFAULT_BBOX
  } else {
    bbox <- num(bbox)
  }
  nx <- suppressWarnings(as.integer(artifact$nx %||% TARGET_NX))
  ny <- suppressWarnings(as.integer(artifact$ny %||% TARGET_NY))
  if (is.na(nx) || nx < 1L) nx <- TARGET_NX
  if (is.na(ny) || ny < 1L) ny <- TARGET_NY
  list(
    W = bbox[1], S = bbox[2], E = bbox[3], N = bbox[4],
    nx = nx, ny = ny,
    dlon = (bbox[3] - bbox[1]) / nx,
    dlat = (bbox[4] - bbox[2]) / ny
  )
}

# Nearest cell, no interpolation. The artifact is row-major north-to-south,
# so the first row is the northern one; `grid_iy` is 0-based.
sample_cell <- function(values, geom, lat, lon) {
  if (!is.finite(lat) || !is.finite(lon)) {
    return(list(ok = FALSE, reason = "invalid_coordinates"))
  }
  if (lat < -90 || lat > 90 || lon < -180 || lon > 180) {
    return(list(ok = FALSE, reason = "invalid_coordinates"))
  }
  ix_raw <- (lon - geom$W) / geom$dlon - 0.5
  iy_raw <- (geom$N - lat) / geom$dlat - 0.5
  if (!is.finite(ix_raw) || !is.finite(iy_raw)) {
    return(list(ok = FALSE, reason = "invalid_coordinates"))
  }
  # Half-cell tolerance at the edges, matching the 165 x 165 cell centres.
  if (ix_raw < -0.5 || ix_raw > geom$nx - 0.5 ||
      iy_raw < -0.5 || iy_raw > geom$ny - 0.5) {
    return(list(ok = FALSE, reason = "station_outside_grid"))
  }
  ix <- max(0L, min(geom$nx - 1L, as.integer(floor(ix_raw + 0.5))))
  iy <- max(0L, min(geom$ny - 1L, as.integer(floor(iy_raw + 0.5))))
  idx <- iy * geom$nx + ix + 1L
  if (idx < 1L || idx > length(values)) {
    return(list(ok = FALSE, reason = "grid_length_mismatch"))
  }
  val <- values[idx]
  if (length(val) != 1L || !is.finite(val)) {
    return(list(ok = FALSE, reason = "cell_missing"))
  }
  list(ok = TRUE, reason = NA_character_, value = val, grid_ix = ix, grid_iy = iy)
}

# --- ECMWF artifact and lead collection -----------------------------------

read_artifact <- function(path) {
  if (is.null(path) || !nzchar(path) || !file.exists(path)) return(NULL)
  tryCatch(
    jsonlite::fromJSON(path, simplifyVector = TRUE),
    error = function(e) NULL
  )
}

canon_cycle <- function(x) {
  t <- parse_utc(x %||% NA_character_)
  if (length(t) != 1L || is.na(t)) return(NA_character_)
  utc_stamp(t)
}

# The latest artifact only carries the highest available lead, so the
# same-cycle snapshots are read to recover the other leads. The first source
# wins, keeping the artifact authoritative.
collect_ecmwf_leads <- function(artifact, archive_dir) {
  leads <- list()
  ref_cycle <- canon_cycle(artifact$cycle_utc)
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

  add_lead(artifact$step_hours, artifact$cycle_utc, artifact$fields, "latest_artifact")

  if (!is.null(archive_dir) && dir.exists(archive_dir)) {
    files <- sort(list.files(archive_dir, pattern = SNAPSHOT_RE, full.names = TRUE))
    for (f in files) {
      snap <- tryCatch(jsonlite::fromJSON(f, simplifyVector = TRUE),
                       error = function(e) NULL)
      if (is.null(snap)) next
      if (!is.na(ref_cycle) && !identical(canon_cycle(snap$cycle_utc), ref_cycle)) next
      add_lead(snap$step_hours, snap$cycle_utc, snap$fields, basename(f))
    }
  }

  if (!length(leads)) return(list())
  leads[order(as.integer(names(leads)))]
}

# Returns the numeric vector of one ECMWF field only when its status is `ok`
# and its unit is the expected one. A missing field or a different unit is
# reported, never converted by guesswork.
field_vector <- function(fields, param, expected_units, n_cells) {
  f <- fields[[param]]
  if (is.null(f)) {
    return(list(ok = FALSE, reason = "ecmwf_field_missing", unit = NA_character_))
  }
  st <- as.character(f$status %||% NA_character_)[1]
  if (is.na(st) || !identical(st, "ok")) {
    return(list(ok = FALSE, reason = sprintf("ecmwf_field_%s", st %||% "not_ok"),
                unit = NA_character_))
  }
  u <- f$unit
  u <- if (is.null(u) || !length(u) || is.na(u[1])) NA_character_ else as.character(u[1])
  if (is.na(u) || !(u %in% expected_units)) {
    return(list(ok = FALSE, reason = "ecmwf_unit_not_verified", unit = u))
  }
  v <- suppressWarnings(as.numeric(unlist(f$values, use.names = FALSE)))
  if (length(v) != n_cells) {
    return(list(ok = FALSE, reason = "ecmwf_grid_size_mismatch", unit = u))
  }
  list(ok = TRUE, reason = NA_character_, values = v, unit = u)
}

# --- METAR input -----------------------------------------------------------

read_metar <- function(path) {
  df <- utils::read.csv(path, stringsAsFactors = FALSE, na.strings = c("", "NA"))
  required <- c("icao", "time_utc")
  missing <- setdiff(required, names(df))
  if (length(missing)) {
    stop("METAR table is missing required column(s): ",
         paste(missing, collapse = ", "), call. = FALSE)
  }
  df$icao <- toupper(trimws(as.character(df$icao)))
  df$time_utc <- parse_utc(df$time_utc)
  df$nil <- if ("nil" %in% names(df)) as_flag(df$nil) else rep(FALSE, nrow(df))
  df
}

# Resolves observation columns and converts them to the comparison unit. The
# preference order is explicit so the reported `observed_column` always says
# which column was really used.
resolve_observations <- function(df) {
  temp_col <- pick_col(df, c("temp_c", "temperature_c", "t2m_c", "air_temp_c"))
  qnh_col <- pick_col(df, c("qnh_hpa"))
  gust_kmh_col <- pick_col(df, c("gust_kmh"))
  gust_kt_col <- pick_col(df, c("gust_kt"))
  wind_kmh_col <- pick_col(df, c("wind_kmh"))
  wind_kt_col <- pick_col(df, c("wind_kt"))
  dir_col <- pick_col(df, c("wind_dir_deg"))

  list(
    temp_col = temp_col,
    qnh_col = qnh_col,
    gust_col = if (!is.na(gust_kmh_col)) gust_kmh_col else gust_kt_col,
    gust_scale = if (!is.na(gust_kmh_col)) 1 else 1.852,
    gust_unit = if (!is.na(gust_kmh_col)) "km/h" else "km/h (converted from kt)",
    wind_col = if (!is.na(wind_kmh_col)) wind_kmh_col else wind_kt_col,
    wind_scale = if (!is.na(wind_kmh_col)) 1 else 1.852,
    wind_unit = if (!is.na(wind_kmh_col)) "km/h" else "km/h (converted from kt)",
    dir_col = dir_col
  )
}

sanitize_metar_values <- function(df, obs) {
  invalid <- list()
  apply_num <- function(name, x, lo, hi) {
    s <- sanitize_num(x, lo, hi)
    invalid[[name]] <<- s$invalid
    s$values
  }
  if (!is.na(obs$temp_col)) df$temp_value <- apply_num("temp_c", df[[obs$temp_col]], -60, 60)
  if (!is.na(obs$qnh_col)) df$qnh_value <- apply_num("qnh_hpa", df[[obs$qnh_col]], 800, 1100)
  if (!is.na(obs$gust_col)) df$gust_value <- apply_num("gust_kmh", df[[obs$gust_col]], 0, 350)
  if (!is.na(obs$wind_col)) df$wind_value <- apply_num("wind_kmh", df[[obs$wind_col]], 0, 350)
  if (!is.na(obs$dir_col)) df$dir_value <- apply_num("wind_dir_deg", df[[obs$dir_col]], 0, 360)
  list(df = df, invalid = invalid)
}

# --- Matching --------------------------------------------------------------

# One report per station and lead: the report nearest to the forecast valid
# time inside +/- `tol_min`, ties broken by the earlier timestamp. NIL rows
# and rows without a usable time are never matched.
match_report <- function(df, icao, valid_time, tol_min) {
  sub <- df[df$icao == icao & !df$nil & !is.na(df$time_utc), , drop = FALSE]
  if (!nrow(sub)) return(NULL)
  delta <- as.numeric(difftime(sub$time_utc, valid_time, units = "mins"))
  ok <- abs(delta) <= tol_min
  if (!any(ok)) return(NULL)
  cand <- which(ok)
  ord <- order(abs(delta[cand]), sub$time_utc[cand])
  i <- cand[ord[[1]]]
  list(row = sub[i, , drop = FALSE], delta_minutes = delta[[i]])
}

# --- Field blocks ----------------------------------------------------------

empty_lead_block <- function(status, reason) {
  list(
    status = status, reason = reason, n = 0L,
    bias = NA_real_, mae = NA_real_, rmse = NA_real_,
    correlation = NA_real_, by_station = list()
  )
}

empty_direction_lead_block <- function(status, reason) {
  list(
    status = status, reason = reason, n = 0L,
    mean_abs_error_deg = NA_real_, circular_bias_deg = NA_real_,
    by_station = list()
  )
}

# Scalar field with a per-lead and per-station breakdown. `unavailable` short
# circuits the whole field when the observation column does not exist.
build_scalar_field <- function(matches, lead_labels, fc_col, obs_col,
                               fc_scale = 1, obs_scale = 1,
                               ecmwf_param, observed_column, ecmwf_unit,
                               observed_unit, conversion,
                               unavailable_reason = NULL) {
  by_lead <- list()
  if (!is.null(unavailable_reason)) {
    for (lb in lead_labels) {
      by_lead[[lb]] <- empty_lead_block("not_available_in_observations", unavailable_reason)
    }
    return(list(
      ecmwf_param = ecmwf_param,
      observed_column = if (is.na(observed_column)) NA_character_ else observed_column,
      ecmwf_unit = ecmwf_unit,
      observed_unit = observed_unit,
      conversion = conversion,
      status = "not_available_in_observations",
      reason = unavailable_reason,
      n_total = 0L,
      by_lead = by_lead
    ))
  }

  for (lb in lead_labels) {
    sub <- matches[matches$lead_label == lb, , drop = FALSE]
    if (!nrow(sub)) {
      by_lead[[lb]] <- empty_lead_block("insufficient_data",
                                        "no_matched_station_lead_pairs")
      next
    }
    fc <- num(sub[[fc_col]]) * fc_scale
    ob <- num(sub[[obs_col]]) * obs_scale
    s <- scalar_stats(fc, ob)
    s$by_station <- station_scalar_stats(sub$icao, fc, ob)
    by_lead[[lb]] <- s
  }

  any_ok <- any(vapply(by_lead, function(x) identical(x$status, "ok"), logical(1)))
  list(
    ecmwf_param = ecmwf_param,
    observed_column = observed_column,
    ecmwf_unit = ecmwf_unit,
    observed_unit = observed_unit,
    conversion = conversion,
    status = if (any_ok) "ok" else "insufficient_data",
    reason = if (any_ok) NA_character_ else "no_finite_pairs",
    n_total = as.integer(sum(vapply(by_lead, function(x) x$n, integer(1)))),
    by_lead = by_lead
  )
}

build_direction_field <- function(matches, lead_labels, fc_col, obs_col,
                                  observed_column, unavailable_reason = NULL) {
  by_lead <- list()
  if (!is.null(unavailable_reason)) {
    for (lb in lead_labels) {
      by_lead[[lb]] <- empty_direction_lead_block("not_available_in_observations",
                                                  unavailable_reason)
    }
    return(list(
      ecmwf_param = "10u/10v",
      observed_column = if (is.na(observed_column)) NA_character_ else observed_column,
      ecmwf_unit = "deg",
      observed_unit = "deg",
      conversion = "m/s_components_to_meteorological_direction",
      status = "not_available_in_observations",
      reason = unavailable_reason,
      n_total = 0L,
      by_lead = by_lead
    ))
  }

  for (lb in lead_labels) {
    sub <- matches[matches$lead_label == lb, , drop = FALSE]
    if (!nrow(sub)) {
      by_lead[[lb]] <- empty_direction_lead_block("insufficient_data",
                                                  "no_matched_station_lead_pairs")
      next
    }
    # Calm observations and near-calm model cells have no meaningful
    # direction; they are excluded from the angular statistics.
    mask <- is.finite(num(sub$obs_wind_speed_kmh)) & num(sub$obs_wind_speed_kmh) > 0 &
      is.finite(num(sub$fc_wind_speed_kmh)) & num(sub$fc_wind_speed_kmh) > 0.5
    s <- direction_stats(num(sub[[fc_col]]), num(sub[[obs_col]]), mask)
    s$by_station <- station_direction_stats(sub$icao, num(sub[[fc_col]]),
                                            num(sub[[obs_col]]), mask)
    by_lead[[lb]] <- s
  }

  any_ok <- any(vapply(by_lead, function(x) identical(x$status, "ok"), logical(1)))
  list(
    ecmwf_param = "10u/10v",
    observed_column = observed_column,
    ecmwf_unit = "deg",
    observed_unit = "deg",
    conversion = "m/s_components_to_meteorological_direction",
    status = if (any_ok) "ok" else "insufficient_data",
    reason = if (any_ok) NA_character_ else "no_finite_pairs",
    n_total = as.integer(sum(vapply(by_lead, function(x) x$n, integer(1)))),
    by_lead = by_lead
  )
}

# --- Report assembly -------------------------------------------------------

# Converts the internal data.frame to the JSON array of matched rows.
matches_to_list <- function(matches) {
  if (is.null(matches) || !nrow(matches)) return(list())
  lapply(seq_len(nrow(matches)), function(i) {
    as.list(matches[i, , drop = FALSE])
  })
}

empty_fields <- function(lead_labels, reason) {
  mk <- function(param, obs, extra = list()) {
    by_lead <- list()
    for (lb in lead_labels) by_lead[[lb]] <- empty_lead_block(reason, reason)
    c(list(ecmwf_param = param, observed_column = obs, status = reason,
           reason = reason, n_total = 0L, by_lead = by_lead), extra)
  }
  list(
    `2t` = mk("2t", NA_character_),
    msl = mk("msl", "qnh_hpa"),
    `10fg` = mk("10fg", NA_character_),
    wind_speed = mk("10u/10v", NA_character_),
    wind_direction = mk("10u/10v", NA_character_)
  )
}

run_validation <- function(ecmwf_path = DEFAULT_ECMWF,
                           archive_dir = DEFAULT_ARCHIVE_DIR,
                           metar_path = DEFAULT_METAR,
                           leads = DEFAULT_LEADS,
                           tol_min = DEFAULT_TOL_MIN) {
  started <- Sys.time()
  leads <- sort(unique(as.integer(leads)))
  lead_labels <- sprintf("%dh", leads)

  limitations <- c(
    "METAR is a point observation of a 10-minute mean (and a 10-minute maximum gust); an ECMWF 0.25 deg cell is an area mean, and the nearest cell is sampled without interpolation, so representativeness error is part of every difference",
    "the built-in station catalog has 20 regional airports (12 Paraguay, 5 Argentina, 3 Brazil); border airports lie outside Paraguay and this is not a dense national spatial sample",
    "one archived cycle covers only 0-6 h over a single day; this is not a multi-season sample and cannot establish climatological skill or support the 30-events-per-stratum minimum of SAP section 9",
    "QNH is station pressure reduced to sea level with the standard atmosphere, while the ECMWF msl field is a model mean sea level pressure; a small systematic difference is expected",
    "ECMWF 10fg is a model gust diagnostic and the METAR gust is a 10-minute maximum; ECMWF 10u/10v are instantaneous 10 m components while the METAR wind is a 10-minute mean",
    "only leads 0/3/6 h from one cycle are used; there is no lead interpolation, no diurnal/seasonal stratification, no neighbourhood/FSS score, no bootstrap confidence interval and no significance test",
    "tp is deliberately not compared: ECMWF tp is an accumulation over the lead window, its unit is still unverified, and the METAR table carries no like-for-like rain accumulation or rain rate",
    "there is no radar, satellite, DMH EMA or dense pressure-network truth in this comparison, and grid cells/stations are not independent samples",
    "this report does not change any alert threshold, is not a skill score and is not connected to clima-server or the alert engine"
  )

  report <- list(
    script = "scripts/validate_ecmwf_stations.R",
    mode = "station_validation",
    status = "pending",
    generated_utc = utc_stamp(started),
    disclaimer = paste(
      "Point comparison only: ECMWF IFS fields are sampled at the nearest grid",
      "cell of a few METAR stations. This is not a verification score, does not",
      "change any threshold and must not be read as evidence of forecast skill."
    ),
    inputs = list(
      ecmwf = list(path = ecmwf_path, exists = file.exists(ecmwf_path)),
      archive_dir = list(path = archive_dir, exists = dir.exists(archive_dir)),
      metar = list(path = metar_path, exists = file.exists(metar_path))
    ),
    configuration = list(
      leads_requested = leads,
      time_tolerance_minutes = as.integer(tol_min),
      sampling = "nearest_cell_no_interpolation",
      grid_source = "ecmwf_artifact",
      station_catalog = "built_in"
    ),
    cycle_utc = NA_character_,
    leads_used = integer(0),
    grid = NULL,
    n_matches = 0L,
    n_comparisons = 0L,
    n_matches_by_lead = list(),
    fields = empty_fields(lead_labels, "not_evaluated"),
    matches = list(),
    stations = list(),
    notes = character(0),
    limitations = limitations,
    errors = character(0)
  )

  metar <- NULL
  if (isTRUE(report$inputs$metar$exists)) {
    metar <- tryCatch(read_metar(metar_path), error = function(e) {
      report$errors <<- c(report$errors, paste("METAR read failed:", conditionMessage(e)))
      NULL
    })
  } else {
    report$errors <- c(report$errors, "METAR table not found")
  }

  artifact <- read_artifact(ecmwf_path)
  if (is.null(artifact)) {
    report$status <- if (!isTRUE(report$inputs$ecmwf$exists)) "missing_input" else "invalid_input"
    report$fields <- empty_fields(lead_labels, report$status)
    report$errors <- c(report$errors, "ECMWF artifact missing or not valid JSON")
    if (!is.null(metar)) {
      report$inputs$metar$rows <- nrow(metar)
    }
    return(report)
  }

  report$cycle_utc <- canon_cycle(artifact$cycle_utc)
  lead_list <- collect_ecmwf_leads(artifact, archive_dir)
  report$leads_used <- sort(as.integer(names(lead_list)))
  report$grid <- grid_from_artifact(artifact)
  geom <- report$grid
  n_cells <- as.integer(geom$nx) * as.integer(geom$ny)

  # Nothing to compare if there is no METAR table at all.
  if (is.null(metar)) {
    report$status <- "missing_input"
    report$fields <- empty_fields(lead_labels, "missing_input")
    return(report)
  }

  obs <- resolve_observations(metar)
  sanitized <- sanitize_metar_values(metar, obs)
  metar <- sanitized$df

  report$inputs$metar$rows <- nrow(metar)
  report$inputs$metar$nil_rows <- as.integer(sum(metar$nil, na.rm = TRUE))
  report$inputs$metar$invalid_values <- sanitized$invalid
  report$inputs$metar$stations_in_file <- sort(unique(metar$icao))
  if (any(!is.na(metar$time_utc))) {
    report$inputs$metar$time_min_utc <- utc_stamp(min(metar$time_utc, na.rm = TRUE))
    report$inputs$metar$time_max_utc <- utc_stamp(max(metar$time_utc, na.rm = TRUE))
  }

  # Station summary: catalog membership, bbox membership and report count.
  station_rows <- list()
  for (icao in sort(unique(metar$icao))) {
    st <- STATIONS[[icao]]
    in_file <- sum(metar$icao == icao, na.rm = TRUE)
    nil_n <- sum(metar$icao == icao & metar$nil, na.rm = TRUE)
    if (is.null(st)) {
      station_rows[[length(station_rows) + 1L]] <- list(
        icao = icao, name = NA_character_, lat = NA_real_, lon = NA_real_,
        in_catalog = FALSE, in_bbox = FALSE, reports = as.integer(in_file),
        nil_reports = as.integer(nil_n), matched_pairs = 0L
      )
      next
    }
    in_bbox <- st$lat >= geom$S && st$lat <= geom$N &&
      st$lon >= geom$W && st$lon <= geom$E
    station_rows[[length(station_rows) + 1L]] <- list(
      icao = icao, name = st$name, lat = st$lat, lon = st$lon,
      in_catalog = TRUE, in_bbox = in_bbox, reports = as.integer(in_file),
      nil_reports = as.integer(nil_n), matched_pairs = 0L
    )
  }
  report$stations <- station_rows

  unknown <- setdiff(unique(metar$icao), names(STATIONS))
  if (length(unknown)) {
    report$notes <- c(report$notes, sprintf(
      "ICAO(s) without coordinates in the built-in catalog were skipped: %s",
      paste(sort(unknown), collapse = ", ")
    ))
  }

  cycle_time <- parse_utc(report$cycle_utc)
  if (is.na(cycle_time)) {
    report$status <- "invalid_input"
    report$errors <- c(report$errors, "artifact cycle_utc is missing or unparseable")
    return(report)
  }

  # Field availability gates are decided once per lead, using the lead's own
  # field set (the latest artifact only carries its highest lead).
  field_ok_by_lead <- list()
  for (lb in lead_labels) {
    lh <- as.integer(sub("h$", "", lb))
    lead <- lead_list[[as.character(lh)]]
    if (is.null(lead)) {
      field_ok_by_lead[[lb]] <- list(
        temp = list(ok = FALSE, reason = "lead_unavailable"),
        msl = list(ok = FALSE, reason = "lead_unavailable"),
        gust = list(ok = FALSE, reason = "lead_unavailable"),
        u = list(ok = FALSE, reason = "lead_unavailable"),
        v = list(ok = FALSE, reason = "lead_unavailable")
      )
      next
    }
    f <- lead$fields
    field_ok_by_lead[[lb]] <- list(
      temp = field_vector(f, "2t", c("degC", "C", "°C", "celsius"), n_cells),
      msl = field_vector(f, "msl", c("hPa"), n_cells),
      gust = field_vector(f, "10fg", c("m/s"), n_cells),
      u = field_vector(f, "10u", c("m/s"), n_cells),
      v = field_vector(f, "10v", c("m/s"), n_cells)
    )
  }

  # Forecast valid times exist for every requested lead that has fields.
  valid_times <- list()
  for (lb in lead_labels) {
    lh <- as.integer(sub("h$", "", lb))
    if (is.null(lead_list[[as.character(lh)]])) next
    valid_times[[lb]] <- cycle_time + lh * 3600
  }

  if (length(valid_times)) {
    report$notes <- c(report$notes, sprintf(
      "forecast cycle %s; valid times %s to %s; matching window +/- %d min",
      report$cycle_utc,
      utc_stamp(min(do.call(c, valid_times))),
      utc_stamp(max(do.call(c, valid_times))),
      as.integer(tol_min)
    ))
  }

  # --- Build matched station/lead rows ------------------------------------
  rows <- list()
  for (lb in lead_labels) {
    lh <- as.integer(sub("h$", "", lb))
    lead <- lead_list[[as.character(lh)]]
    if (is.null(lead)) next
    vt <- cycle_time + lh * 3600
    fok <- field_ok_by_lead[[lb]]
    for (icao in names(STATIONS)) {
      st <- STATIONS[[icao]]
      if (!(st$lat >= geom$S && st$lat <= geom$N &&
            st$lon >= geom$W && st$lon <= geom$E)) next
      m <- match_report(metar, icao, vt, tol_min)
      if (is.null(m)) next
      r <- m$row

      sample_field <- function(f) {
        if (!isTRUE(f$ok)) return(list(ok = FALSE, value = NA_real_, grid_ix = NA_integer_,
                                       grid_iy = NA_integer_, reason = f$reason))
        sample_cell(f$values, geom, st$lat, st$lon)
      }
      s_temp <- sample_field(fok$temp)
      s_msl <- sample_field(fok$msl)
      s_gust <- sample_field(fok$gust)
      s_u <- sample_field(fok$u)
      s_v <- sample_field(fok$v)

      fc_u <- if (isTRUE(s_u$ok)) s_u$value else NA_real_
      fc_v <- if (isTRUE(s_v$ok)) s_v$value else NA_real_
      fc_speed_kmh <- if (is.finite(fc_u) && is.finite(fc_v)) {
        sqrt(fc_u^2 + fc_v^2) * 3.6
      } else NA_real_
      fc_dir <- if (is.finite(fc_u) && is.finite(fc_v) && fc_speed_kmh > 0) {
        (atan2(-fc_u, -fc_v) * 180 / pi) %% 360
      } else NA_real_

      obs_temp <- if (!is.na(obs$temp_col)) num(r$temp_value) else NA_real_
      obs_qnh <- if (!is.na(obs$qnh_col)) num(r$qnh_value) else NA_real_
      obs_gust <- if (!is.na(obs$gust_col)) num(r$gust_value) * obs$gust_scale else NA_real_
      obs_wind <- if (!is.na(obs$wind_col)) num(r$wind_value) * obs$wind_scale else NA_real_
      obs_dir <- if (!is.na(obs$dir_col)) num(r$dir_value) else NA_real_

      first_cell <- function(...) {
        for (s in list(...)) {
          if (isTRUE(s$ok) && !is.na(s$grid_ix)) return(s)
        }
        list(grid_ix = NA_integer_, grid_iy = NA_integer_)
      }
      cell <- first_cell(s_temp, s_msl, s_gust, s_u, s_v)

      rows[[length(rows) + 1L]] <- data.frame(
        lead_label = lb,
        lead_hours = as.integer(lh),
        icao = icao,
        obs_time_utc = utc_stamp(r$time_utc),
        valid_time_utc = utc_stamp(vt),
        delta_minutes = round(m$delta_minutes, 2),
        grid_ix = as.integer(cell$grid_ix),
        grid_iy = as.integer(cell$grid_iy),
        obs_temp_c = obs_temp,
        fc_temp_c = if (isTRUE(s_temp$ok)) s_temp$value else NA_real_,
        obs_qnh_hpa = obs_qnh,
        fc_msl_hpa = if (isTRUE(s_msl$ok)) s_msl$value else NA_real_,
        obs_gust_kmh = obs_gust,
        fc_gust_kmh = if (isTRUE(s_gust$ok)) s_gust$value * 3.6 else NA_real_,
        obs_wind_speed_kmh = obs_wind,
        fc_wind_speed_kmh = fc_speed_kmh,
        obs_wind_dir_deg = obs_dir,
        fc_wind_dir_deg = fc_dir,
        stringsAsFactors = FALSE
      )
    }
  }

  matches <- if (length(rows)) do.call(rbind, rows) else NULL
  report$n_matches <- if (is.null(matches)) 0L else as.integer(nrow(matches))
  report$matches <- matches_to_list(matches)
  for (lb in lead_labels) {
    report$n_matches_by_lead[[lb]] <- if (is.null(matches)) 0L else
      as.integer(sum(matches$lead_label == lb))
  }

  # Fill `matched_pairs` in the station summary.
  for (i in seq_along(report$stations)) {
    icao <- report$stations[[i]]$icao
    report$stations[[i]]$matched_pairs <- if (is.null(matches)) 0L else
      as.integer(sum(matches$icao == icao))
  }

  # --- Field comparisons ---------------------------------------------------
  temp_reason <- if (is.na(obs$temp_col)) {
    "the METAR table has no temperature column (temp_c/temperature_c/t2m_c)"
  } else NULL
  gust_reason <- if (is.na(obs$gust_col)) {
    "the METAR table has no gust column (gust_kmh/gust_kt)"
  } else NULL
  wind_reason <- if (is.na(obs$wind_col)) {
    "the METAR table has no wind speed column (wind_kmh/wind_kt)"
  } else NULL
  dir_reason <- if (is.na(obs$dir_col)) {
    "the METAR table has no wind_dir_deg column"
  } else NULL

  if (is.null(matches)) {
    # No station/lead pair at all: every field is insufficient_data, with the
    # per-lead reason preserved.
    fields <- empty_fields(lead_labels, "insufficient_data")
    for (p in names(fields)) {
      for (lb in lead_labels) {
        fields[[p]]$by_lead[[lb]]$reason <- "no_matched_station_lead_pairs"
      }
    }
  } else {
    fields <- list(
      `2t` = build_scalar_field(
        matches, lead_labels, "fc_temp_c", "obs_temp_c",
        ecmwf_param = "2t", observed_column = obs$temp_col,
        ecmwf_unit = "degC", observed_unit = "degC",
        conversion = "none",
        unavailable_reason = temp_reason
      ),
      msl = build_scalar_field(
        matches, lead_labels, "fc_msl_hpa", "obs_qnh_hpa",
        ecmwf_param = "msl", observed_column = obs$qnh_col,
        ecmwf_unit = "hPa", observed_unit = "hPa",
        conversion = "none",
        unavailable_reason = if (is.na(obs$qnh_col)) {
          "the METAR table has no qnh_hpa column"
        } else NULL
      ),
      `10fg` = build_scalar_field(
        matches, lead_labels, "fc_gust_kmh", "obs_gust_kmh",
        ecmwf_param = "10fg", observed_column = obs$gust_col,
        ecmwf_unit = "m/s", observed_unit = "km/h",
        conversion = "m/s_to_km/h",
        unavailable_reason = gust_reason
      ),
      wind_speed = build_scalar_field(
        matches, lead_labels, "fc_wind_speed_kmh", "obs_wind_speed_kmh",
        ecmwf_param = "10u/10v", observed_column = obs$wind_col,
        ecmwf_unit = "m/s", observed_unit = "km/h",
        conversion = "vector_magnitude_m/s_to_km/h",
        unavailable_reason = wind_reason
      ),
      wind_direction = build_direction_field(
        matches, lead_labels, "fc_wind_dir_deg", "obs_wind_dir_deg",
        observed_column = obs$dir_col,
        unavailable_reason = dir_reason
      )
    )
  }

  # Report the per-lead gate reason when the ECMWF side is unusable even
  # though observations exist. This keeps "no data" and "bad unit" distinct.
  for (p in c("2t", "msl", "10fg", "wind_speed", "wind_direction")) {
    key <- switch(p,
      `2t` = "temp", msl = "msl", `10fg` = "gust",
      wind_speed = "u", wind_direction = "u"
    )
    for (lb in lead_labels) {
      fok <- field_ok_by_lead[[lb]][[key]]
      if (isTRUE(fok$ok)) next
      if (identical(fields[[p]]$by_lead[[lb]]$status, "not_available_in_observations")) next
      if (as.integer(report$n_matches_by_lead[[lb]] %||% 0L) == 0L) next
      fields[[p]]$by_lead[[lb]]$status <- "not_comparable"
      fields[[p]]$by_lead[[lb]]$reason <- fok$reason
    }
    any_ok <- any(vapply(fields[[p]]$by_lead, function(x) identical(x$status, "ok"), logical(1)))
    if (report$n_matches > 0L && !any_ok &&
        !identical(fields[[p]]$status, "not_available_in_observations")) {
      fields[[p]]$status <- "not_comparable"
      fields[[p]]$reason <- "ecmwf_field_or_unit_not_usable"
    }
  }

  report$fields <- fields

  # --- Global status and notes --------------------------------------------
  n_comparisons <- sum(vapply(fields, function(f) as.integer(f$n_total %||% 0L), integer(1)))
  report$n_comparisons <- as.integer(n_comparisons)

  report$notes <- c(report$notes,
    "tp is not compared: it is an accumulation over the lead window with an unverified unit, not a like-for-like station observation",
    "one report per station and lead is used (nearest in time; ties broken by the earlier timestamp); NIL reports are excluded",
    "bias is mean(forecast - observed) in the observation unit; positive means the model is higher"
  )
  if (is.na(obs$temp_col)) {
    report$notes <- c(report$notes,
      "2t was not compared because the tidy METAR table carries no temperature column even though the raw METAR reports do; this is a parsing gap, not a model result")
  }
  if (report$n_matches == 0L) {
    metar_times <- metar$time_utc[!is.na(metar$time_utc)]
    if (length(metar_times) && length(valid_times)) {
      vmin <- min(do.call(c, valid_times))
      vmax <- max(do.call(c, valid_times))
      overlap <- max(min(metar_times), vmin) <= min(max(metar_times), vmax)
      report$notes <- c(report$notes, sprintf(
        "no temporal overlap: METAR spans %s to %s while forecast valid times span %s to %s",
        utc_stamp(min(metar_times)), utc_stamp(max(metar_times)),
        utc_stamp(vmin), utc_stamp(vmax)
      ))
      if (!overlap) {
        report$notes <- c(report$notes,
          "the two windows are disjoint, so a future run needs METAR reports that cover the forecast valid times; no row was fabricated to force a match")
      }
    }
    report$status <- "insufficient_data"
  } else if (n_comparisons == 0L) {
    report$status <- "not_comparable"
  } else {
    report$status <- "ok"
  }

  report
}

# --- Multi-cycle pooled validation -----------------------------------------

run_multicycle <- function(archive_dir, metar_path = DEFAULT_METAR,
                           leads = DEFAULT_LEADS, tol_min = DEFAULT_TOL_MIN) {
  if (is.null(archive_dir) || !dir.exists(archive_dir)) {
    return(list(script = "scripts/validate_ecmwf_stations.R", mode = "multicycle",
                status = "missing_input", n_cycles = 0L, n_matches = 0L,
                cycles = list(), fields = empty_fields(sprintf("%dh", leads), "missing_input"),
                errors = "archive_dir does not exist"))
  }
  files <- sort(list.files(archive_dir, pattern = SNAPSHOT_RE, full.names = TRUE))
  cycles <- unique(sub(".*_([0-9]{8}T[0-9]{4}Z)_[0-9]{3}h\\.json$", "\\1", basename(files)))
  cycles <- sort(cycles[nzchar(cycles)])
  if (!length(cycles)) {
    return(list(script = "scripts/validate_ecmwf_stations.R", mode = "multicycle",
                status = "insufficient_data", n_cycles = 0L, n_matches = 0L,
                cycles = list(), fields = empty_fields(sprintf("%dh", leads), "insufficient_data"),
                errors = "no archived ECMWF cycle snapshots found"))
  }
  per_cycle <- list()
  match_parts <- list()
  for (cyc in cycles) {
    cyc_files <- files[grepl(paste0("_", cyc, "_"), basename(files), fixed = TRUE)]
    lead0 <- cyc_files[grepl("_000h\\.json$", basename(cyc_files))]
    artifact <- if (length(lead0)) lead0[[1]] else cyc_files[[1]]
    rep <- tryCatch(
      run_validation(artifact, archive_dir, metar_path, leads = leads, tol_min = tol_min),
      error = function(e) NULL
    )
    if (is.null(rep)) {
      per_cycle[[length(per_cycle) + 1L]] <- list(cycle_utc = cyc, status = "error",
                                                   n_matches = 0L, error = "run_validation failed")
      next
    }
    per_cycle[[length(per_cycle) + 1L]] <- list(
      cycle_utc = rep$cycle_utc, status = rep$status, n_matches = rep$n_matches,
      leads_used = rep$leads_used, n_comparisons = rep$n_comparisons
    )
    if (length(rep$matches)) {
      md <- do.call(rbind, lapply(rep$matches, function(x) as.data.frame(x, stringsAsFactors = FALSE)))
      if (!is.null(md) && nrow(md)) {
        md$cycle_utc <- rep$cycle_utc
        match_parts[[length(match_parts) + 1L]] <- md
      }
    }
  }
  matches <- if (length(match_parts)) do.call(rbind, match_parts) else NULL
  lead_labels <- sprintf("%dh", sort(unique(as.integer(leads))))
  fields <- list()
  if (is.null(matches) || !nrow(matches)) {
    fields <- empty_fields(lead_labels, "insufficient_data")
  } else {
    prefix_col <- function(col) if (col %in% names(matches)) col else NA_character_
    fields <- list(
      `2t` = build_scalar_field(matches, lead_labels, "fc_temp_c", "obs_temp_c",
        ecmwf_param = "2t", observed_column = "temp_c", ecmwf_unit = "degC",
        observed_unit = "degC", conversion = "none",
        unavailable_reason = if (all(is.na(matches$obs_temp_c))) "no temperature observations" else NULL),
      msl = build_scalar_field(matches, lead_labels, "fc_msl_hpa", "obs_qnh_hpa",
        ecmwf_param = "msl", observed_column = "qnh_hpa", ecmwf_unit = "hPa",
        observed_unit = "hPa", conversion = "none",
        unavailable_reason = if (all(is.na(matches$obs_qnh_hpa))) "no qnh observations" else NULL),
      `10fg` = build_scalar_field(matches, lead_labels, "fc_gust_kmh", "obs_gust_kmh",
        ecmwf_param = "10fg", observed_column = "gust_kmh", ecmwf_unit = "m/s",
        observed_unit = "km/h", conversion = "m/s_to_km/h",
        unavailable_reason = if (all(is.na(matches$obs_gust_kmh))) "no gust observations" else NULL),
      wind_speed = build_scalar_field(matches, lead_labels, "fc_wind_speed_kmh", "obs_wind_speed_kmh",
        ecmwf_param = "10u/10v", observed_column = "wind_kmh", ecmwf_unit = "m/s",
        observed_unit = "km/h", conversion = "vector_magnitude_m/s_to_km/h",
        unavailable_reason = if (all(is.na(matches$obs_wind_speed_kmh))) "no wind observations" else NULL),
      wind_direction = build_direction_field(matches, lead_labels, "fc_wind_dir_deg", "obs_wind_dir_deg",
        observed_column = "wind_dir_deg",
        unavailable_reason = if (all(is.na(matches$obs_wind_dir_deg))) "no direction observations" else NULL)
    )
  }
  n_comparisons <- sum(vapply(fields, function(f) as.integer(f$n_total %||% 0L), integer(1)))
  n_matches <- if (is.null(matches)) 0L else nrow(matches)
  status <- if (n_matches == 0L) "insufficient_data" else if (n_comparisons == 0L) "not_comparable" else "ok"
  list(
    script = "scripts/validate_ecmwf_stations.R", mode = "multicycle",
    status = status,
    generated_utc = utc_stamp(),
    n_cycles = length(cycles),
    cycles_used = cycles,
    n_matches = as.integer(n_matches),
    n_comparisons = as.integer(n_comparisons),
    cycles = per_cycle,
    fields = fields,
    matches = if (is.null(matches)) list() else matches_to_list(matches),
    notes = c(
      "pooled over archived per-cycle snapshots; each cycle/lead/station pair is one match",
      "not independent across cycles or leads; descriptive diagnostic only"
    ),
    limitations = c(
      "overlapping cycles and stations are correlated; no bootstrap CI or significance test",
      "ECMWF Open Data is a rolling archive and cannot provide a multi-season historical W1 reforecast"
    )
  )
}

# --- CLI output ------------------------------------------------------------

print_validation <- function(report, path) {
  cat("ECMWF station validation:", report$generated_utc, "\n")
  cat("  status:", report$status, "| n_matches:", report$n_matches,
      "| cycle:", report$cycle_utc %||% "none", "\n")
  if (length(report$leads_used)) {
    cat("  leads used:", paste(report$leads_used, collapse = ","), "\n")
  }
  if (!is.null(report$grid)) {
    cat(sprintf("  grid: %d x %d | bbox %s | nearest cell, no interpolation\n",
                report$grid$nx, report$grid$ny,
                paste(report$grid$W, report$grid$S, report$grid$E, report$grid$N,
                      sep = ",")))
  }
  for (p in names(report$fields)) {
    f <- report$fields[[p]]
    for (lb in names(f$by_lead)) {
      b <- f$by_lead[[lb]]
      if (identical(b$status, "ok")) {
        if (identical(p, "wind_direction")) {
          cat(sprintf(
            "  %-14s lead %-4s | n %3d | mean abs err %7.2f deg | bias %+7.2f deg\n",
            p, lb, as.integer(b$n), b$mean_abs_error_deg, b$circular_bias_deg))
        } else {
          cat(sprintf(
            "  %-14s lead %-4s | n %3d | bias %+9.3f | MAE %8.3f | RMSE %8.3f | r %s\n",
            p, lb, as.integer(b$n), b$bias, b$mae, b$rmse,
            if (is.na(b$correlation)) "NA" else sprintf("%.3f", b$correlation)))
        }
      } else {
        cat(sprintf("  %-14s lead %-4s | %s (%s)\n",
                    p, lb, b$status, b$reason %||% ""))
      }
    }
  }
  if (length(report$notes)) {
    cat("  notes:\n")
    for (msg in report$notes) cat("    -", msg, "\n")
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

write_report <- function(report, path) {
  dir <- dirname(path)
  if (!dir.exists(dir)) dir.create(dir, recursive = TRUE, showWarnings = FALSE)
  jsonlite::write_json(report, path, pretty = TRUE, auto_unbox = TRUE,
                       na = "null", null = "null", digits = NA)
  path
}

resolve_out <- function(path) {
  if (is.null(path) || !nzchar(path)) path <- DEFAULT_OUT
  if (dir.exists(path) || !grepl("\\.json$", path, ignore.case = TRUE)) {
    return(file.path(path, basename(DEFAULT_OUT)))
  }
  path
}

# --- Selftest --------------------------------------------------------------

# Synthetic grid 5 x 5 over [-60, -30, -55, -20]; SGAS (-25.2398, -57.5192)
# falls in cell (ix = 2, iy = 2), index 13 in the row-major array.
selftest <- function() {
  tmp <- tempfile("ecmwf_station_selftest_")
  dir.create(tmp, recursive = TRUE)
  on.exit(unlink(tmp, recursive = TRUE), add = TRUE)
  archive <- file.path(tmp, "archive")
  dir.create(archive, recursive = TRUE)

  geom <- list(W = -60, S = -30, E = -55, N = -20, nx = 5L, ny = 5L,
               dlon = 1, dlat = 2)
  sc <- sample_cell(seq_len(25), geom, -25.2398, -57.5192)
  stopifnot(isTRUE(sc$ok), sc$grid_ix == 2L, sc$grid_iy == 2L, sc$value == 13)
  outside <- sample_cell(seq_len(25), geom, -40, -57)
  stopifnot(!isTRUE(outside$ok), identical(outside$reason, "station_outside_grid"))
  edge <- sample_cell(seq_len(25), geom, -29.5, -55.5)
  stopifnot(isTRUE(edge$ok), edge$grid_ix == 4L, edge$grid_iy == 4L)

  make_fields <- function(temp, msl, gust, u, v) {
    list(
      `2t` = list(status = "ok", unit = "degC", values = rep(temp, 25)),
      msl = list(status = "ok", unit = "hPa", values = rep(msl, 25)),
      `10fg` = list(status = "ok", unit = "m/s", values = rep(gust, 25)),
      `10u` = list(status = "ok", unit = "m/s", values = rep(u, 25)),
      `10v` = list(status = "ok", unit = "m/s", values = rep(v, 25)),
      tp = list(status = "ok", unit = NA_character_, values = rep(0.01, 25))
    )
  }
  base_artifact <- list(
    source = "selftest", license = "CC BY 4.0", model = "IFS 0.25",
    cycle_utc = "2026-12-08T12:00:00Z", step_hours = 3L,
    leads_requested = c(0L, 3L), leads_available = c(0L, 3L),
    bbox = c(-60, -30, -55, -20), nx = 5L, ny = 5L, n_cells = 25L,
    row_order = "north_to_south_row_major",
    fields = make_fields(21, 1004, 10, 0, 5)
  )
  artifact_path <- file.path(tmp, "ecmwf_open_latest.json")
  write_json(base_artifact, artifact_path, auto_unbox = TRUE, digits = NA)

  snap0 <- base_artifact
  snap0$step_hours <- 0L
  snap0$fields <- make_fields(25, 1008, 5, 5, 0)
  write_json(snap0, file.path(archive, "ecmwf_open_20261208T1200Z_000h.json"),
             auto_unbox = TRUE, digits = NA)
  write_json(base_artifact, file.path(archive, "ecmwf_open_20261208T1200Z_003h.json"),
             auto_unbox = TRUE, digits = NA)

  metar <- data.frame(
    icao = c("SGAS", "SGAS", "SGES", "SGES"),
    time_utc = c("2026-12-08T12:00:00Z", "2026-12-08T15:05:00Z",
                 "2026-12-08T12:10:00Z", "2026-12-08T13:45:00Z"),
    wind_dir_deg = c(270, 180, NA, 200),
    wind_kt = c(15, 10, NA, 12),
    wind_kmh = c(27.78, 18.52, NA, 22.22),
    gust_kt = c(20, 15, NA, NA),
    gust_kmh = c(37.04, 27.78, NA, NA),
    qnh_hpa = c(1010, 1006, NA, 1005),
    temp_c = c(26, 22, NA, 23),
    nil = c(FALSE, FALSE, TRUE, FALSE),
    raw = c("METAR SGAS ...", "METAR SGAS ...", "METAR SGES NIL=", "METAR SGES ..."),
    stringsAsFactors = FALSE
  )
  metar_path <- file.path(tmp, "metar_tidy.csv")
  utils::write.csv(metar, metar_path, row.names = FALSE, na = "")

  rep <- run_validation(artifact_path, archive, metar_path,
                        leads = c(0L, 3L), tol_min = 30)
  stopifnot(identical(rep$status, "ok"), rep$n_matches == 2L)
  stopifnot(identical(rep$n_matches_by_lead[["0h"]], 1L),
            identical(rep$n_matches_by_lead[["3h"]], 1L))

  # Sampling and temporal gap: the 12:10 NIL row is excluded and the 13:45
  # report is 75 min from the 15:00 valid time, so SGES never matches.
  stopifnot(all(rep$matches[[1]]$icao != "SGES"))
  stopifnot(all(rep$matches[[2]]$icao != "SGES"))

  # Lead 0: 2t 25 vs 26 -> -1; msl 1008 vs 1010 -> -2; gust 18 vs 37.04;
  # wind 18 vs 27.78; direction 270 vs 270.
  t0 <- rep$fields[["2t"]]$by_lead[["0h"]]
  stopifnot(t0$n == 1L, abs(t0$bias + 1) < 1e-9)
  m0 <- rep$fields$msl$by_lead[["0h"]]
  stopifnot(m0$n == 1L, abs(m0$bias + 2) < 1e-9)
  g0 <- rep$fields[["10fg"]]$by_lead[["0h"]]
  stopifnot(g0$n == 1L, abs(g0$bias - (18 - 37.04)) < 1e-6)
  w0 <- rep$fields$wind_speed$by_lead[["0h"]]
  stopifnot(w0$n == 1L, abs(w0$bias - (18 - 27.78)) < 1e-6)
  d0 <- rep$fields$wind_direction$by_lead[["0h"]]
  stopifnot(d0$n == 1L, abs(d0$mean_abs_error_deg) < 1e-9)

  # Lead 3: 2t 21 vs 22 -> -1; msl 1004 vs 1006 -> -2; wind from the south.
  t3 <- rep$fields[["2t"]]$by_lead[["3h"]]
  stopifnot(t3$n == 1L, abs(t3$bias + 1) < 1e-9)
  d3 <- rep$fields$wind_direction$by_lead[["3h"]]
  stopifnot(d3$n == 1L, abs(d3$mean_abs_error_deg) < 1e-9)
  stopifnot(abs(rep$matches[[2]]$fc_wind_dir_deg - 180) < 1e-6)

  # tp must never be compared.
  stopifnot(all(c("2t", "msl", "10fg", "wind_speed", "wind_direction") %in%
                  names(rep$fields)))
  stopifnot(!("tp" %in% names(rep$fields)))

  # JSON round-trip.
  out <- file.path(tmp, "report.json")
  write_report(rep, out)
  back <- jsonlite::fromJSON(out, simplifyVector = TRUE)
  stopifnot(identical(back$status, "ok"), back$n_matches == 2L)

  # No temporal overlap -> insufficient_data, zero fabricated rows.
  gap_metar <- metar[c(4), , drop = FALSE]
  gap_path <- file.path(tmp, "metar_gap.csv")
  utils::write.csv(gap_metar, gap_path, row.names = FALSE, na = "")
  gap <- run_validation(artifact_path, archive, gap_path,
                        leads = c(0L, 3L), tol_min = 30)
  stopifnot(identical(gap$status, "insufficient_data"), gap$n_matches == 0L)
  stopifnot(length(gap$matches) == 0L)

  # Missing artifact -> missing_input, still a valid report.
  missing <- run_validation(file.path(tmp, "nope.json"), archive, metar_path,
                            leads = c(0L, 3L), tol_min = 30)
  stopifnot(identical(missing$status, "missing_input"), missing$n_matches == 0L)

  multi <- run_multicycle(archive, metar_path, leads = c(0L, 3L), tol_min = 30)
  stopifnot(identical(multi$status, "ok"), multi$n_cycles == 1L, multi$n_matches == 2L,
            multi$fields[["2t"]]$status == "ok")

  cat("ecmwf station validation selftest: OK\n")
}

# --- CLI -------------------------------------------------------------------

args <- commandArgs(trailingOnly = TRUE)

usage <- function() {
  cat(
    "Usage: Rscript scripts/validate_ecmwf_stations.R\n",
    "  [--ecmwf FILE] [--archive-dir DIR] [--metar FILE] [--out FILE|DIR]\n",
    "  [--selftest] [--all-cycles]\n",
    "  --ecmwf FILE       ECMWF latest artifact (default ", DEFAULT_ECMWF, ")\n",
    "  --all-cycles       pool all archived cycles in --archive-dir\n",
    "  --archive-dir DIR  per-cycle/lead snapshots for the other leads (default ",
    DEFAULT_ARCHIVE_DIR, ")\n",
    "  --metar FILE       tidy METAR CSV from scripts/parse_metar.R (default ",
    DEFAULT_METAR, ")\n",
    "  --out FILE|DIR     report path (default ", DEFAULT_OUT, ")\n",
    "  --selftest         offline synthetic checks (sampling, matching, gap, insufficient_data)\n",
    sep = ""
  )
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

  ecmwf_opt <- get_opt("--ecmwf")
  archive_opt <- get_opt("--archive-dir")
  metar_opt <- get_opt("--metar")
  out_opt <- get_opt("--out")
  all_cycles <- "--all-cycles" %in% args

  allowed <- c("--selftest", "--all-cycles", "--ecmwf", "--archive-dir", "--metar", "--out",
               if (!is.null(ecmwf_opt)) ecmwf_opt,
               if (!is.null(archive_opt)) archive_opt,
               if (!is.null(metar_opt)) metar_opt,
               if (!is.null(out_opt)) out_opt)
  unknown <- setdiff(args, allowed)
  if (length(unknown)) {
    usage()
    quit(status = 2L)
  }

  if ("--selftest" %in% args) {
    if (length(setdiff(args, "--selftest"))) {
      usage()
      quit(status = 2L)
    }
    selftest()
    return(invisible(NULL))
  }

  report <- if (all_cycles) {
    run_multicycle(
      archive_dir = archive_opt %||% DEFAULT_ARCHIVE_DIR,
      metar_path = metar_opt %||% DEFAULT_METAR,
      leads = DEFAULT_LEADS,
      tol_min = DEFAULT_TOL_MIN
    )
  } else {
    run_validation(
      ecmwf_path = ecmwf_opt %||% DEFAULT_ECMWF,
      archive_dir = archive_opt %||% DEFAULT_ARCHIVE_DIR,
      metar_path = metar_opt %||% DEFAULT_METAR,
      leads = DEFAULT_LEADS,
      tol_min = DEFAULT_TOL_MIN
    )
  }
  target <- resolve_out(out_opt)
  path <- write_report(report, target)
  print_validation(report, path)
  invisible(NULL)
}

tryCatch(
  main(),
  error = function(e) {
    message("ERROR: ", conditionMessage(e))
    quit(status = 1L)
  }
)
