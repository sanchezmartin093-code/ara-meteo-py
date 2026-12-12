#!/usr/bin/env Rscript
# nowcast_optical_flow.R -- observed cloud motion from archived GOES-19 C13 grids.
#
# Purpose
# -------
# Estimate a single, scene-wide displacement between two consecutive apparent
# C13 brightness-temperature grids archived by scripts/fetch_goes_products.R
# (datos/archive/goes/goes19_c13_bt_apparent_YYYYMMDDHHMMSS.tif). The result is
# converted to km/h and written as JSON that scripts/nowcast_motion.R can
# consume as a displacement record (lon0/lat0/lon1/lat1/dt_min).
#
# Method
# ------
# The primary estimator is a zero-padded, two-dimensional cross-correlation
# computed with the FFT. Both frames are reduced to a non-negative "cold cloud
# weight" field (threshold - BT for pixels colder than --threshold, zero
# elsewhere). A non-negative field with a zero background avoids the pedestal
# bias that mean subtraction introduces for isolated convective objects, and
# zero padding to twice the domain removes the circular wrap of the FFT. The
# correlation peak is refined to sub-cell precision with a one-dimensional
# parabolic fit along each axis. A weighted-centroid displacement is always
# computed as an independent cross-check.
#
# This is intentionally NOT Lucas-Kanade, DARTS, or a dense optical-flow field.
# It returns one rigid vector for the whole domain, has no deformation or
# growth/decay term, and is not wired into the Rust server or the alert path.
# See docs/NOWCAST_OPTICAL_FLOW.md for the limitations.
#
# Geometry and sign conventions
# -----------------------------
# * The grids are row-major with row 1 at the northern edge (north -> south).
# * dx_cells is positive eastward and dy_cells is positive northward.
# * dx_km = dx_cells * res_lon_deg * 111.32 * cos(lat_mid)
#   dy_km = dy_cells * res_lat_deg * 110.57
# * u_kmh is eastward and v_kmh is northward ("flow toward"), the same
#   convention as scripts/nowcast_motion.R and the GFS/GEFS ingestion.
#
# Usage
# -----
#   Rscript scripts/nowcast_optical_flow.R --selftest
#   Rscript scripts/nowcast_optical_flow.R --out motion.json
#   Rscript scripts/nowcast_optical_flow.R \
#     --prev datos/archive/goes/goes19_c13_bt_apparent_20261212022020.tif \
#     --cur  datos/archive/goes/goes19_c13_bt_apparent_20261212024020.tif \
#     --out  /tmp/motion.json
#
# No network access, no writes outside --out, no modifications to datos/raw/
# or auditoria/fase0_linea_base/. Dependencies: terra, jsonlite, base R.

suppressPackageStartupMessages({
  library(terra)
  library(jsonlite)
})

# Local equirectangular constants, identical to scripts/nowcast_motion.R and
# the Rust assimilation code.
KM_PER_DEG_LON_EQ <- 111.32
KM_PER_DEG_LAT <- 110.57

DEFAULT_DIR <- "datos/archive/goes"
DEFAULT_THRESHOLD_C <- -35
DEFAULT_MAX_SHIFT <- 24L
DEFAULT_TRIM <- 0L
DEFAULT_MIN_FINITE_FRAC <- 0.05
DEFAULT_MIN_COLD_FRAC <- 0.01
FRAME_PATTERN <- "^goes19_c13_bt_apparent_([0-9]{12}|[0-9]{14})\\.tif$"

CTX <- new.env(parent = emptyenv())
CTX$warnings <- character(0)

add_warning <- function(msg) {
  CTX$warnings <- c(CTX$warnings, msg)
  invisible(msg)
}

log_msg <- function(fmt, ...) cat(sprintf(fmt, ...), "\n", sep = "")

`%||%` <- function(x, y) if (is.null(x)) y else x

# ---------------------------------------------------------------------------
# Small utilities
# ---------------------------------------------------------------------------

fmt_utc <- function(t) {
  if (is.null(t) || !length(t) || !is.finite(as.numeric(t))) return(NULL)
  format(as.POSIXct(t, origin = "1970-01-01", tz = "UTC"),
         "%Y-%m-%dT%H:%M:%SZ", tz = "UTC")
}

rel_path <- function(p) {
  if (is.null(p) || !nzchar(p)) return(NULL)
  wd <- normalizePath(getwd(), winslash = "/", mustWork = FALSE)
  np <- normalizePath(p, winslash = "/", mustWork = FALSE)
  if (startsWith(np, paste0(wd, "/"))) {
    sub(paste0("^", wd, "/"), "", np)
  } else {
    basename(np)
  }
}

# Timestamp encoded in an archive filename. Both the current 14-digit
# (seconds) and the legacy 12-digit (minutes) forms are accepted. Files
# without a recognisable stamp return NA and must be paired with --dt-min.
parse_frame_time <- function(path) {
  b <- basename(path)
  m <- regmatches(b, regexec(FRAME_PATTERN, b))[[1]]
  if (!length(m)) return(as.POSIXct(NA, tz = "UTC"))
  stamp <- m[2]
  fmt <- if (nchar(stamp) == 14L) "%Y%m%d%H%M%S" else "%Y%m%d%H%M"
  as.POSIXct(stamp, format = fmt, tz = "UTC")
}

# Direction helpers copied from scripts/nowcast_motion.R so this script is
# self-contained and the conventions cannot drift silently.
direction_from_uv <- function(u, v) {
  speed <- sqrt(u^2 + v^2)
  d <- (270 - atan2(v, u) * 180 / pi) %% 360
  d[!is.finite(speed) | speed < 1e-9] <- NA_real_
  d
}

direction_to_uv <- function(u, v) {
  speed <- sqrt(u^2 + v^2)
  d <- (90 - atan2(v, u) * 180 / pi) %% 360
  d[!is.finite(speed) | speed < 1e-9] <- NA_real_
  d
}

# ---------------------------------------------------------------------------
# Frame discovery and reading
# ---------------------------------------------------------------------------

# Newest-first list of apparent C13 archives, with a parsed timestamp.
list_apparent_frames <- function(dir, max_candidates = 50L) {
  files <- list.files(dir, pattern = FRAME_PATTERN, full.names = TRUE)
  if (!length(files)) {
    return(data.frame(path = character(0), time_num = numeric(0),
                      stringsAsFactors = FALSE))
  }
  times <- as.POSIXct(
    vapply(files, function(f) as.numeric(parse_frame_time(f)), numeric(1)),
    origin = "1970-01-01", tz = "UTC"
  )
  df <- data.frame(path = files, time_num = as.numeric(times),
                   stringsAsFactors = FALSE)
  df <- df[order(df$time_num, decreasing = TRUE, na.last = TRUE), , drop = FALSE]
  utils::head(df, as.integer(max_candidates))
}

# A frame is usable when it opens and has a non-trivial fraction of finite
# pixels. This rejects truncated downloads and all-fill archives.
frame_is_valid <- function(path, min_finite_frac = DEFAULT_MIN_FINITE_FRAC) {
  r <- tryCatch(suppressWarnings(terra::rast(path)), error = function(e) NULL)
  if (is.null(r)) return(FALSE)
  v <- tryCatch(
    as.numeric(terra::values(r[[1]], mat = FALSE)),
    error = function(e) numeric(0)
  )
  if (!length(v)) return(FALSE)
  isTRUE(mean(is.finite(v)) >= min_finite_frac)
}

# The two most recent valid frames, newest as `cur` and the previous as
# `prev`. Raises an actionable error when fewer than two exist.
find_recent_pair <- function(dir, min_finite_frac = DEFAULT_MIN_FINITE_FRAC) {
  cand <- list_apparent_frames(dir)
  if (nrow(cand) < 2L) {
    stop(
      "Need at least two apparent C13 frames in '", dir, "'; found ",
      nrow(cand), ". Archive another fetch or pass --prev/--cur explicitly.",
      call. = FALSE
    )
  }
  valid <- vapply(cand$path, frame_is_valid, logical(1),
                  min_finite_frac = min_finite_frac)
  cand <- cand[valid, , drop = FALSE]
  if (nrow(cand) < 2L) {
    stop(
      "Fewer than two *valid* apparent C13 frames in '", dir,
      "' (invalid or unreadable files were skipped).",
      call. = FALSE
    )
  }
  list(
    prev = cand$path[2L],
    cur = cand$path[1L],
    prev_time = as.POSIXct(cand$time_num[2L], origin = "1970-01-01", tz = "UTC"),
    cur_time = as.POSIXct(cand$time_num[1L], origin = "1970-01-01", tz = "UTC")
  )
}

read_raster <- function(path) {
  if (!file.exists(path)) stop("Frame not found: ", path, call. = FALSE)
  r <- tryCatch(suppressWarnings(terra::rast(path)), error = function(e) NULL)
  if (is.null(r)) stop("Cannot open raster: ", path, call. = FALSE)
  if (terra::nlyr(r) > 1L) r <- r[[1L]]
  r
}

# Put a frame on the current frame's grid. Identical grids are untouched;
# different resolutions/extents are resampled bilinearly; different CRSs are
# projected. This keeps the nominal 165 x 165 archive geometry fixed and makes
# the script tolerant of a legacy grid during a transition.
align_to <- function(r, template) {
  same <- tryCatch(
    isTRUE(terra::compareGeom(r, template, stopOnError = FALSE)),
    error = function(e) FALSE
  )
  if (same) return(r)
  out <- tryCatch({
    if (!isTRUE(terra::same.crs(r, template))) {
      terra::project(r, template, method = "bilinear")
    } else {
      terra::resample(r, template, method = "bilinear")
    }
  }, error = function(e) NULL)
  if (is.null(out)) {
    stop("Cannot align frames to a common grid", call. = FALSE)
  }
  add_warning("frames had different geometry; the previous frame was resampled")
  out
}

# Matrix view of a raster. terra::values() is row-major (row 1 = northern
# edge), so byrow = TRUE reconstructs the north -> south orientation.
frame_matrix <- function(r, trim = 0L) {
  nr <- terra::nrow(r)
  nc <- terra::ncol(r)
  if (nr < 8L || nc < 8L) stop("Raster is too small for optical flow", call. = FALSE)
  v <- as.numeric(terra::values(r, mat = FALSE))
  if (length(v) != nr * nc) {
    stop("Unexpected raster value count; is the file multi-layer?", call. = FALSE)
  }
  m <- matrix(v, nrow = nr, ncol = nc, byrow = TRUE)

  ext <- as.vector(terra::ext(r))
  rs <- terra::res(r)
  trim <- as.integer(trim)
  if (trim > 0L) {
    if (nr - 2L * trim < 8L || nc - 2L * trim < 8L) {
      stop("--trim is too large for this grid", call. = FALSE)
    }
    rows <- (1L + trim):(nr - trim)
    cols <- (1L + trim):(nc - trim)
    m <- m[rows, cols, drop = FALSE]
    ext <- c(
      ext[1] + trim * rs[1], ext[2] - trim * rs[1],
      ext[3] + trim * rs[2], ext[4] - trim * rs[2]
    )
    nr <- nrow(m)
    nc <- ncol(m)
  }

  n_missing <- sum(!is.finite(m))
  list(
    matrix = m,
    nrow = nr,
    ncol = nc,
    xmin = ext[1], xmax = ext[2], ymin = ext[3], ymax = ext[4],
    res_lon = (ext[2] - ext[1]) / nc,
    res_lat = (ext[4] - ext[3]) / nr,
    lat_mid = (ext[3] + ext[4]) / 2,
    n_total = nr * nc,
    n_missing = n_missing,
    n_valid = nr * nc - n_missing
  )
}

# ---------------------------------------------------------------------------
# Fields and displacement estimation
# ---------------------------------------------------------------------------

# Non-negative cloud weight. The primary field is (-threshold + coldness),
# i.e. threshold - BT for pixels at or below the threshold and zero elsewhere.
# This keeps a true zero background, which is what makes the FFT correlation
# unbiased for isolated objects. If too few cold pixels exist (clear sky or a
# warm scene), a cold anomaly relative to the median is used instead and a
# warning is recorded; the score will normally be low and must be inspected.
weight_field <- function(m, threshold = DEFAULT_THRESHOLD_C,
                         min_cold_frac = DEFAULT_MIN_COLD_FRAC) {
  finite <- is.finite(m)
  n_valid <- sum(finite)
  if (n_valid == 0L) stop("Frame has no finite pixels", call. = FALSE)

  cold <- finite & m <= threshold
  n_cold <- sum(cold)
  min_cold <- max(10L, as.integer(ceiling(min_cold_frac * n_valid)))

  if (n_cold >= min_cold) {
    w <- matrix(0, nrow = nrow(m), ncol = ncol(m))
    w[cold] <- threshold - m[cold]
    field <- "cold_cloud_weight"
  } else {
    med <- stats::median(m[finite])
    w <- med - m
    w[w < 0] <- 0
    w[!finite] <- 0
    field <- "bt_cold_anomaly"
    add_warning(sprintf(
      "only %d pixels at or below %.1f C; using a median-referenced cold anomaly",
      n_cold, threshold
    ))
  }

  w[!is.finite(w)] <- 0
  if (sum(w) <= 0) {
    stop("Field has no positive weight; the frames have no usable contrast",
         call. = FALSE)
  }
  if (stats::sd(as.numeric(w)) < 1e-9) {
    stop(
      "Field has no spatial contrast (uniform values); cannot estimate motion",
      call. = FALSE
    )
  }
  list(
    w = w,
    field = field,
    n_cold = n_cold,
    n_valid = n_valid,
    threshold = threshold
  )
}

normalise_field <- function(w) {
  s <- sqrt(sum(w^2))
  if (!is.finite(s) || s <= 0) stop("Cannot normalise an empty field", call. = FALSE)
  w / s
}

# FFT cross-correlation of two non-negative fields. Both fields are normalised
# to unit L2 norm and zero-padded to twice the domain, so the linear
# correlation is recovered without circular wrap. Returns the integer peak
# (sr = row shift, positive south; sc = column shift, positive east), a
# parabolic sub-cell refinement, the normalised peak score and the margin
# against the strongest peak at least two cells away.
fft_correlation <- function(prev_w, cur_w, max_shift = DEFAULT_MAX_SHIFT) {
  nr <- nrow(prev_w)
  nc <- ncol(prev_w)
  if (!identical(dim(prev_w), dim(cur_w))) {
    stop("Field dimensions differ", call. = FALSE)
  }
  max_shift <- as.integer(max_shift)
  if (max_shift < 1L) stop("max_shift must be >= 1", call. = FALSE)
  max_shift <- min(max_shift, nr - 1L, nc - 1L)

  a <- normalise_field(prev_w)
  b <- normalise_field(cur_w)

  mr <- 2L * nr
  mc <- 2L * nc
  ap <- matrix(0, nrow = mr, ncol = mc)
  bp <- matrix(0, nrow = mr, ncol = mc)
  ap[seq_len(nr), seq_len(nc)] <- a
  bp[seq_len(nr), seq_len(nc)] <- b

  # cc[sr + 1, sc + 1] = sum_ij a[i, j] * b[i + sr, j + sc] with the signed
  # shifts wrapped into the padded domain.
  cc <- Re(fft(Conj(fft(ap)) * fft(bp), inverse = TRUE)) / (mr * mc)
  getv <- function(kr, kc) cc[((kr %% mr) + 1L), ((kc %% mc) + 1L)]

  best <- -Inf
  sr <- 0L
  sc <- 0L
  for (kr in -max_shift:max_shift) {
    for (kc in -max_shift:max_shift) {
      v <- getv(kr, kc)
      if (v > best) {
        best <- v
        sr <- kr
        sc <- kc
      }
    }
  }

  # Strongest competing peak at least two cells away from the winner. This is
  # computed in a second pass so an adjacent sample cannot be mistaken for an
  # independent peak when the maximum moves during the first pass.
  second <- -Inf
  for (kr in -max_shift:max_shift) {
    for (kc in -max_shift:max_shift) {
      if (abs(kr - sr) <= 2L && abs(kc - sc) <= 2L) next
      v <- getv(kr, kc)
      if (v > second) second <- v
    }
  }

  # Guard against numerical overshoot; for non-negative fields the population
  # correlation cannot exceed one.
  best <- min(1, max(0, best))

  edge <- abs(sr) >= max_shift || abs(sc) >= max_shift

  # Parabolic vertex offset for the three correlation values around the peak.
  # It is a refinement of the integer peak, not an independent measurement.
  parabolic <- function(ym, y0, yp) {
    denom <- ym - 2 * y0 + yp
    if (!is.finite(denom) || abs(denom) < 1e-12) return(0)
    d <- 0.5 * (ym - yp) / denom
    if (!is.finite(d)) return(0)
    max(-0.5, min(0.5, d))
  }
  if (edge) {
    sub_r <- 0
    sub_c <- 0
  } else {
    sub_r <- parabolic(getv(sr - 1L, sc), getv(sr, sc), getv(sr + 1L, sc))
    sub_c <- parabolic(getv(sr, sc - 1L), getv(sr, sc), getv(sr, sc + 1L))
  }

  list(
    sr = sr,
    sc = sc,
    sr_sub = sr + sub_r,
    sc_sub = sc + sub_c,
    score = best,
    peak_margin = if (is.finite(second)) best - second else NA_real_,
    peak_at_search_edge = edge,
    max_shift = max_shift
  )
}

# Weighted centroid of the cold-cloud field. dx is positive east and dy is
# positive north, matching the FFT convention. Returns NULL when either field
# has no weight.
centroid_shift <- function(prev_w, cur_w) {
  if (sum(prev_w) <= 0 || sum(cur_w) <= 0) return(NULL)
  nr <- nrow(prev_w)
  nc <- ncol(prev_w)
  rr <- row(prev_w)
  cc <- col(cur_w)
  row_prev <- sum(prev_w * rr) / sum(prev_w)
  col_prev <- sum(prev_w * cc) / sum(prev_w)
  row_cur <- sum(cur_w * rr) / sum(cur_w)
  col_cur <- sum(cur_w * cc) / sum(cur_w)
  list(
    dx_cells = col_cur - col_prev,
    dy_cells = -(row_cur - row_prev)
  )
}

# Combine the primary estimator and the cross-check. dx/dy follow the
# eastward/northward convention used everywhere else in the repository.
estimate_motion <- function(prev_w, cur_w, method = c("fft", "centroid"),
                            max_shift = DEFAULT_MAX_SHIFT) {
  method <- match.arg(method)
  fft <- fft_correlation(prev_w, cur_w, max_shift)
  cen <- centroid_shift(prev_w, cur_w)

  if (identical(method, "fft")) {
    dx <- fft$sc_sub
    dy <- -fft$sr_sub
    cross <- if (!is.null(cen)) {
      list(
        method = "centroid",
        dx_cells = round(cen$dx_cells, 4),
        dy_cells = round(cen$dy_cells, 4),
        agreement_cells = round(max(abs(dx - cen$dx_cells),
                                    abs(dy - cen$dy_cells)), 4)
      )
    } else {
      NULL
    }
  } else {
    if (is.null(cen)) stop("Centroid method has no usable field", call. = FALSE)
    dx <- cen$dx_cells
    dy <- cen$dy_cells
    cross <- list(
      method = "fft",
      dx_cells = round(fft$sc_sub, 4),
      dy_cells = round(-fft$sr_sub, 4),
      agreement_cells = round(max(abs(dx - fft$sc_sub),
                                  abs(dy + fft$sr_sub)), 4)
    )
  }

  list(
    method = method,
    dx_cells = dx,
    dy_cells = dy,
    score = fft$score,
    peak_margin = fft$peak_margin,
    peak_at_search_edge = fft$peak_at_search_edge,
    max_shift = fft$max_shift,
    fft = list(
      dx_cells = fft$sc_sub,
      dy_cells = -fft$sr_sub,
      dx_cells_int = fft$sc,
      dy_cells_int = -fft$sr,
      score = fft$score,
      peak_margin = fft$peak_margin,
      peak_at_search_edge = fft$peak_at_search_edge,
      max_shift = fft$max_shift
    ),
    centroid = if (!is.null(cen)) {
      list(
        dx_cells = cen$dx_cells,
        dy_cells = cen$dy_cells
      )
    } else {
      NULL
    },
    crosscheck = cross
  )
}

# Convert a cell displacement to km and km/h with the same constants used by
# scripts/nowcast_motion.R. The frame centre is the reference point.
shift_to_motion <- function(dx_cells, dy_cells, frame, dt_min) {
  if (!is.finite(dt_min) || dt_min <= 0) {
    stop("dt_min must be > 0 minutes", call. = FALSE)
  }
  km_per_deg_lon <- KM_PER_DEG_LON_EQ * cos(frame$lat_mid * pi / 180)
  km_per_deg_lat <- KM_PER_DEG_LAT

  dx_km <- dx_cells * frame$res_lon * km_per_deg_lon
  dy_km <- dy_cells * frame$res_lat * km_per_deg_lat
  dt_h <- dt_min / 60
  u_kmh <- dx_km / dt_h
  v_kmh <- dy_km / dt_h

  lon0 <- (frame$xmin + frame$xmax) / 2
  lat0 <- (frame$ymin + frame$ymax) / 2

  list(
    dx_cells = dx_cells,
    dy_cells = dy_cells,
    dx_km = dx_km,
    dy_km = dy_km,
    dt_h = dt_h,
    u_kmh = u_kmh,
    v_kmh = v_kmh,
    speed_kmh = sqrt(u_kmh^2 + v_kmh^2),
    dir_from_deg = direction_from_uv(u_kmh, v_kmh),
    dir_to_deg = direction_to_uv(u_kmh, v_kmh),
    lon0 = lon0,
    lat0 = lat0,
    lon1 = lon0 + dx_cells * frame$res_lon,
    lat1 = lat0 + dy_cells * frame$res_lat,
    km_per_cell_lon = frame$res_lon * km_per_deg_lon,
    km_per_cell_lat = frame$res_lat * km_per_deg_lat
  )
}

# Merge the geometric conversion with the estimator metadata that the JSON
# payload needs (score, peak margin, cross-check, estimator blocks).
combine_estimate <- function(est, frame, dt_min) {
  m <- shift_to_motion(est$dx_cells, est$dy_cells, frame, dt_min)
  c(
    m,
    est[c(
      "method", "score", "peak_margin", "peak_at_search_edge", "max_shift",
      "fft", "centroid", "crosscheck"
    )]
  )
}

# Heuristic, uncalibrated confidence label. It exists to make a low-contrast
# scene visible in the JSON, not to certify the estimate.
confidence_label <- function(score, margin) {
  if (!is.finite(score)) return("none")
  if (score >= 0.6 && (score >= 0.9 || (is.finite(margin) && margin >= 0.05))) {
    return("high")
  }
  if (score >= 0.3) return("medium")
  "low"
}

# ---------------------------------------------------------------------------
# JSON assembly
# ---------------------------------------------------------------------------

build_payload <- function(prev_path, cur_path, prev_time, cur_time,
                          frame, fields, motion, dt_min, generated_utc = NULL) {
  warnings <- unique(CTX$warnings)
  confidence <- confidence_label(motion$score, motion$peak_margin)

  if (isTRUE(motion$peak_at_search_edge)) {
    add_warning("correlation peak reached the search boundary; increase --max-shift")
    warnings <- unique(CTX$warnings)
  }
  if (identical(confidence, "low")) {
    add_warning("low correlation confidence; inspect score and peak margin before use")
    warnings <- unique(CTX$warnings)
  }

  n_pixels <- sum((fields$prev$w > 0) | (fields$cur$w > 0))

  list(
    schema = "ara-alert/nowcast-optical-flow/v0",
    phase = "phase-2",
    status = "research-not-integrated",
    generated_utc = generated_utc %||%
      format(Sys.time(), "%Y-%m-%dT%H:%M:%SZ", tz = "UTC"),
    method = if (identical(motion$method, "fft")) {
      "fft_cross_correlation"
    } else {
      "weighted_centroid"
    },
    field = fields$prev$field,
    threshold_c = fields$prev$threshold,
    score = round(motion$score, 6),
    peak_margin = if (is.null(motion$peak_margin) ||
                      !is.finite(motion$peak_margin)) {
      NULL
    } else {
      round(motion$peak_margin, 6)
    },
    confidence = confidence,
    n_pixels = as.integer(n_pixels),
    n_total = as.integer(frame$n_total),
    n_valid_prev = as.integer(fields$prev$n_valid),
    n_valid_cur = as.integer(fields$cur$n_valid),
    n_missing_prev = as.integer(frame$n_total - fields$prev$n_valid),
    n_missing_cur = as.integer(frame$n_total - fields$cur$n_valid),
    source_frames = list(
      prev = rel_path(prev_path),
      cur = rel_path(cur_path),
      prev_utc = fmt_utc(prev_time),
      cur_utc = fmt_utc(cur_time)
    ),
    grid = list(
      nrow = as.integer(frame$nrow),
      ncol = as.integer(frame$ncol),
      xmin = round(frame$xmin, 6),
      xmax = round(frame$xmax, 6),
      ymin = round(frame$ymin, 6),
      ymax = round(frame$ymax, 6),
      res_lon_deg = round(frame$res_lon, 8),
      res_lat_deg = round(frame$res_lat, 8),
      lat_mid = round(frame$lat_mid, 6),
      km_per_cell_lon = round(motion$km_per_cell_lon, 4),
      km_per_cell_lat = round(motion$km_per_cell_lat, 4)
    ),
    displacement = list(
      dx_cells = round(motion$dx_cells, 4),
      dy_cells = round(motion$dy_cells, 4),
      dx_cells_int = as.integer(round(motion$dx_cells)),
      dy_cells_int = as.integer(round(motion$dy_cells)),
      dx_km = round(motion$dx_km, 3),
      dy_km = round(motion$dy_km, 3),
      dt_min = round(dt_min, 3)
    ),
    motion = list(
      u_kmh = round(motion$u_kmh, 3),
      v_kmh = round(motion$v_kmh, 3),
      speed_kmh = round(motion$speed_kmh, 3),
      dir_from_deg = round(motion$dir_from_deg, 3),
      dir_to_deg = round(motion$dir_to_deg, 3),
      convention = "u eastward, v northward; flow-toward"
    ),
    crosscheck = motion$crosscheck,
    estimators = list(
      fft = list(
        dx_cells = round(motion$fft$dx_cells, 4),
        dy_cells = round(motion$fft$dy_cells, 4),
        score = round(motion$fft$score, 6),
        peak_margin = if (is.finite(motion$fft$peak_margin)) {
          round(motion$fft$peak_margin, 6)
        } else {
          NULL
        },
        peak_at_search_edge = motion$fft$peak_at_search_edge,
        max_shift_cells = as.integer(motion$fft$max_shift)
      ),
      centroid = if (!is.null(motion$centroid)) {
        list(
          dx_cells = round(motion$centroid$dx_cells, 4),
          dy_cells = round(motion$centroid$dy_cells, 4)
        )
      } else {
        NULL
      }
    ),
    # Top-level displacement fields make this file directly consumable by
    # scripts/nowcast_motion.R as a displacement record.
    lon0 = round(motion$lon0, 6),
    lat0 = round(motion$lat0, 6),
    lon1 = round(motion$lon1, 6),
    lat1 = round(motion$lat1, 6),
    dt_min = round(dt_min, 3),
    integration = list(
      rust_server = "not integrated (Phase 2)",
      alerting = "not wired",
      note = paste(
        "This is an offline research estimator. It does not change the",
        "server ETA vectors, shadow_mode, or any public message."
      )
    ),
    limitations = as.list(c(
      "One rigid vector for the whole domain.",
      "Not Lucas-Kanade, DARTS, or a dense optical-flow field.",
      "No deformation, growth, decay, or cell splitting.",
      "Uses apparent (uncorrected) C13 pixels, so a cloud-top height change between frames contaminates the displacement.",
      "The FFT peak has a one-cell resolution; the sub-cell fit is a refinement, not a measurement.",
      "Clear-sky or low-contrast scenes degrade to a weak median-referenced fallback.",
      "No uncertainty distribution or ensemble is produced.",
      "The Python/Rust operational pipeline does not consume this JSON yet."
    )),
    warnings = as.list(warnings)
  )
}

write_payload <- function(payload, out) {
  dir.create(dirname(out), recursive = TRUE, showWarnings = FALSE)
  tmp <- paste0(out, ".tmp")
  on.exit(unlink(tmp), add = TRUE)
  jsonlite::write_json(
    payload, tmp, pretty = TRUE, auto_unbox = TRUE, na = "null",
    null = "null", digits = 6
  )
  check <- jsonlite::fromJSON(tmp, simplifyVector = FALSE)
  if (!identical(check$schema, payload$schema)) {
    stop("Output validation failed: schema mismatch", call. = FALSE)
  }
  if (is.null(check$displacement) || is.null(check$motion)) {
    stop("Output validation failed: missing displacement or motion block",
         call. = FALSE)
  }
  if (!file.rename(tmp, out)) {
    stop("Could not move the temporary JSON into place: ", out, call. = FALSE)
  }
  invisible(out)
}

# ---------------------------------------------------------------------------
# Command line
# ---------------------------------------------------------------------------

usage <- function() {
  cat(
    "Usage:\n",
    "  Rscript scripts/nowcast_optical_flow.R --selftest\n",
    "  Rscript scripts/nowcast_optical_flow.R --out motion.json\n",
    "  Rscript scripts/nowcast_optical_flow.R --prev A.tif --cur B.tif --out motion.json\n",
    "\n",
    "Options:\n",
    "  --selftest             Run offline numerical checks and exit.\n",
    "  --prev PATH            Previous C13 apparent GeoTIFF.\n",
    "  --cur PATH             Current C13 apparent GeoTIFF.\n",
    "  --out PATH             Output JSON path (required unless --selftest/--help).\n",
    "  --dir DIR              Archive directory for automatic pairing\n",
    "                         (default: datos/archive/goes).\n",
    "  --dt-min MIN           Override the time step derived from filenames.\n",
    "  --method NAME          fft (default) or centroid.\n",
    "  --threshold C          Cold-cloud threshold in degrees Celsius (default: -35).\n",
    "  --max-shift CELLS      Maximum absolute displacement searched (default: 24).\n",
    "  --trim CELLS           Crop this many border cells before analysis (default: 0).\n",
    "  --generated-utc TIME   Pin generated_utc for reproducible fixtures.\n",
    "  --help, -h             Show this message.\n",
    sep = ""
  )
}

parse_args <- function(args) {
  cli <- list(
    selftest = FALSE,
    help = FALSE,
    prev = NULL,
    cur = NULL,
    out = NULL,
    dir = DEFAULT_DIR,
    dt_min = NULL,
    method = "fft",
    threshold = DEFAULT_THRESHOLD_C,
    max_shift = DEFAULT_MAX_SHIFT,
    trim = DEFAULT_TRIM,
    generated_utc = NULL
  )

  i <- 1L
  while (i <= length(args)) {
    a <- args[[i]]
    if (a %in% c("-h", "--help")) {
      cli$help <- TRUE
      i <- i + 1L
    } else if (a == "--selftest") {
      cli$selftest <- TRUE
      i <- i + 1L
    } else if (a %in% c("--prev", "--cur", "--out", "--dir", "--dt-min",
                        "--method", "--threshold", "--max-shift", "--trim",
                        "--generated-utc")) {
      if (i == length(args)) stop("Missing value for ", a, call. = FALSE)
      val <- args[[i + 1L]]
      if (a == "--prev") cli$prev <- val
      else if (a == "--cur") cli$cur <- val
      else if (a == "--out") cli$out <- val
      else if (a == "--dir") cli$dir <- val
      else if (a == "--dt-min") cli$dt_min <- as.numeric(val)
      else if (a == "--method") cli$method <- tolower(val)
      else if (a == "--threshold") cli$threshold <- as.numeric(val)
      else if (a == "--max-shift") cli$max_shift <- as.integer(val)
      else if (a == "--trim") cli$trim <- as.integer(val)
      else if (a == "--generated-utc") cli$generated_utc <- val
      i <- i + 2L
    } else {
      stop("Unknown option: ", a, call. = FALSE)
    }
  }

  if (!cli$method %in% c("fft", "centroid")) {
    stop("--method must be 'fft' or 'centroid'", call. = FALSE)
  }
  if (!is.finite(cli$threshold) || cli$threshold >= 30 || cli$threshold <= -120) {
    stop("--threshold must be in (-120, 30) degrees Celsius", call. = FALSE)
  }
  if (is.na(cli$max_shift) || cli$max_shift < 1L) {
    stop("--max-shift must be >= 1", call. = FALSE)
  }
  if (is.na(cli$trim) || cli$trim < 0L) {
    stop("--trim must be >= 0", call. = FALSE)
  }
  if (!is.null(cli$dt_min) &&
      (!is.finite(cli$dt_min) || cli$dt_min <= 0)) {
    stop("--dt-min must be > 0", call. = FALSE)
  }
  cli
}

# ---------------------------------------------------------------------------
# Offline self-test
# ---------------------------------------------------------------------------

# Deterministic integer shift for synthetic tests. Positive dr moves rows
# south (down), positive dc moves columns east (right). Pixels outside the
# source domain are set to zero, which is the correct background for the
# non-negative weight field.
shift_matrix_test <- function(m, dr, dc) {
  nr <- nrow(m)
  nc <- ncol(m)
  out <- matrix(0, nrow = nr, ncol = nc)
  rows <- seq_len(nr)
  cols <- seq_len(nc)
  src_r <- rows - dr
  src_c <- cols - dc
  ok_r <- src_r >= 1L & src_r <= nr
  ok_c <- src_c >= 1L & src_c <= nc
  out[ok_r, ok_c] <- m[src_r[ok_r], src_c[ok_c], drop = FALSE]
  out
}

run_selftest <- function() {
  checks <- 0L
  check <- function(name, cond) {
    if (!isTRUE(cond)) stop(sprintf("selftest FAILED: %s", name), call. = FALSE)
    checks <<- checks + 1L
    cat(sprintf("  ok  %s\n", name))
  }
  nearly <- function(a, b, tol = 1e-6) {
    isTRUE(all.equal(as.numeric(a), as.numeric(b), tolerance = tol))
  }

  cat("nowcast_optical_flow.R selftest\n")

  # Synthetic scene: two compact cold blobs well away from the edges.
  nr <- 65L
  nc <- 65L
  g <- expand.grid(r = seq_len(nr), c = seq_len(nc))
  blob <- function(r0, c0, amp, scale) {
    matrix(amp * exp(-((g$r - r0)^2 + (g$c - c0)^2) / scale), nr, nc)
  }
  base <- pmax(blob(32, 32, 1.0, 90), blob(18, 48, 0.8, 40))

  # Requested check: +3 cells east and +2 cells north. In row/column index
  # space this is dc = +3, dr = -2.
  cur <- shift_matrix_test(base, dr = -2, dc = 3)
  est <- estimate_motion(base, cur, method = "fft", max_shift = 12)
  check("FFT recovers +3 cells east (tolerance +/-1)",
        abs(est$dx_cells - 3) <= 1)
  check("FFT recovers +2 cells north (tolerance +/-1)",
        abs(est$dy_cells - 2) <= 1)
  check("integer peak is exactly (+3 east, +2 north)",
        est$fft$dx_cells_int == 3L && est$fft$dy_cells_int == 2L)
  check("high correlation score for an exact synthetic shift",
        est$score > 0.95)
  check("centroid cross-check agrees with the FFT",
        !is.null(est$crosscheck) && est$crosscheck$agreement_cells <= 1)

  # Opposite quadrant: 4 cells west and 2 cells south.
  cur2 <- shift_matrix_test(base, dr = 2, dc = -4)
  est2 <- estimate_motion(base, cur2, method = "fft", max_shift = 12)
  check("FFT recovers -4 cells east (tolerance +/-1)",
        abs(est2$dx_cells + 4) <= 1)
  check("FFT recovers -2 cells north (tolerance +/-1)",
        abs(est2$dy_cells + 2) <= 1)

  # Zero displacement must peak at the origin with the maximum score.
  est0 <- estimate_motion(base, base, method = "fft", max_shift = 12)
  check("zero displacement is recovered exactly",
        est0$fft$dx_cells_int == 0L && est0$fft$dy_cells_int == 0L)
  check("zero displacement score is one", nearly(est0$score, 1, 1e-7))

  # Centroid-only method must agree with the FFT on the same scene.
  estc <- estimate_motion(base, cur, method = "centroid", max_shift = 12)
  check("centroid method recovers the synthetic shift",
        abs(estc$dx_cells - 3) <= 1 && abs(estc$dy_cells - 2) <= 1)

  # NaN cleaning: a missing corner must not change the result. The field
  # passed to weight_field() must be a brightness temperature in degrees
  # Celsius, so the synthetic blob scene is mapped to a physical range.
  base_bt <- 10 - 80 * base
  base_na <- base_bt
  base_na[1, 1] <- NA_real_
  cur_na <- shift_matrix_test(base_na, dr = -2, dc = 3)
  f_prev <- weight_field(base_na)
  f_cur <- weight_field(cur_na)
  est_na <- estimate_motion(f_prev$w, f_cur$w, method = "fft", max_shift = 12)
  check("NaN pixels are cleaned without changing the displacement",
        abs(est_na$dx_cells - 3) <= 1 && abs(est_na$dy_cells - 2) <= 1)
  check("missing pixels are counted in the field metadata",
        f_prev$n_valid == nr * nc - 1L)

  # A spatially uniform field has no motion information and must be rejected
  # instead of returning a meaningless perfect score.
  flat <- matrix(-50, nrow = 20L, ncol = 20L)
  bad_flat <- try(weight_field(flat), silent = TRUE)
  check("a spatially uniform field is rejected",
        inherits(bad_flat, "try-error"))

  # Unit conversion: one 0.05 deg cell per hour at the equator.
  frame <- list(
    nrow = 10L, ncol = 10L,
    xmin = -0.25, xmax = 0.25, ymin = -0.25, ymax = 0.25,
    res_lon = 0.05, res_lat = 0.05, lat_mid = 0,
    n_total = 100L, n_missing = 0L, n_valid = 100L
  )
  mv <- shift_to_motion(1, 1, frame, dt_min = 60)
  check("eastward km/h uses 111.32 km per degree at the equator",
        nearly(mv$u_kmh, 0.05 * 111.32, 1e-9))
  check("northward km/h uses 110.57 km per degree",
        nearly(mv$v_kmh, 0.05 * 110.57, 1e-9))
  check("frame-centre coordinates are propagated",
        nearly(mv$lon0, 0) && nearly(mv$lat0, 0) &&
          nearly(mv$lon1, 0.05) && nearly(mv$lat1, 0.05))

  # Direction conventions: eastward flow comes from 270 and points to 90.
  check("direction helpers follow the meteorological convention",
        nearly(direction_from_uv(1, 0), 270) &&
          nearly(direction_to_uv(1, 0), 90))

  # Output contract: build a payload from in-memory fields and round-trip it.
  fields <- list(prev = f_prev, cur = f_cur)
  motion <- combine_estimate(est_na, frame, dt_min = 20)
  payload <- build_payload(
    "prev.tif", "cur.tif",
    as.POSIXct("2026-12-12 02:20:20", tz = "UTC"),
    as.POSIXct("2026-12-12 02:40:20", tz = "UTC"),
    frame, fields, motion, dt_min = 20,
    generated_utc = "2026-12-12T03:00:00Z"
  )
  td <- tempfile("nowcast_optical_flow_selftest_")
  on.exit(unlink(td, recursive = TRUE), add = TRUE)
  dir.create(td)
  out <- file.path(td, "motion.json")
  write_payload(payload, out)
  parsed <- jsonlite::fromJSON(out, simplifyVector = FALSE)
  check("payload writes valid JSON with the expected schema",
        identical(parsed$schema, "ara-alert/nowcast-optical-flow/v0"))
  check("payload exposes nowcast_motion displacement fields",
        all(c("lon0", "lat0", "lon1", "lat1", "dt_min") %in% names(parsed)))
  check("payload carries method, score, n_pixels and source_frames",
        all(c("method", "score", "n_pixels", "source_frames") %in% names(parsed)))

  # Frame discovery: two correctly named synthetic files, newest first.
  tin <- file.path(td, "frames")
  dir.create(tin)
  r <- terra::rast(
    nrows = 20, ncols = 20,
    ext = terra::ext(-60, -58, -26, -24), crs = "EPSG:4326"
  )
  terra::values(r) <- 1
  terra::writeRaster(r, file.path(tin, "goes19_c13_bt_apparent_20261212022020.tif"),
                     overwrite = TRUE)
  terra::writeRaster(r, file.path(tin, "goes19_c13_bt_apparent_20261212024020.tif"),
                     overwrite = TRUE)
  pair <- find_recent_pair(tin)
  check("automatic pairing picks the newest frame as cur",
        grepl("024020", pair$cur) && grepl("022020", pair$prev))
  check("automatic pairing derives dt_min from filenames",
        nearly(as.numeric(difftime(pair$cur_time, pair$prev_time, units = "mins")), 20))
  check("legacy 12-digit archive stamps are parsed",
        !is.na(as.numeric(parse_frame_time(
          "goes19_c13_bt_apparent_202612120220.tif"
        ))))

  cat(sprintf("selftest: %d checks passed\n", checks))
  invisible(TRUE)
}

# ---------------------------------------------------------------------------
# Main
# ---------------------------------------------------------------------------

main <- function() {
  cli <- parse_args(commandArgs(trailingOnly = TRUE))

  if (cli$help) {
    usage()
    return(invisible(0L))
  }
  if (cli$selftest) {
    run_selftest()
    return(invisible(0L))
  }

  CTX$warnings <- character(0)

  if (xor(is.null(cli$prev), is.null(cli$cur))) {
    stop("Provide both --prev and --cur, or neither for automatic pairing",
         call. = FALSE)
  }

  if (is.null(cli$prev)) {
    if (!dir.exists(cli$dir)) {
      stop("Archive directory not found: ", cli$dir, call. = FALSE)
    }
    pair <- find_recent_pair(cli$dir)
    prev_path <- pair$prev
    cur_path <- pair$cur
    prev_time <- pair$prev_time
    cur_time <- pair$cur_time
  } else {
    prev_path <- cli$prev
    cur_path <- cli$cur
    prev_time <- parse_frame_time(prev_path)
    cur_time <- parse_frame_time(cur_path)
  }

  dt_min <- if (!is.null(cli$dt_min)) {
    cli$dt_min
  } else {
    if (is.na(as.numeric(prev_time)) || is.na(as.numeric(cur_time))) {
      stop(
        "Cannot derive the time step from the filenames; pass --dt-min",
        call. = FALSE
      )
    }
    as.numeric(difftime(cur_time, prev_time, units = "mins"))
  }
  if (!is.finite(dt_min) || dt_min <= 0) {
    stop(
      "The time step is not positive; check the frame order or pass --dt-min",
      call. = FALSE
    )
  }

  prev_r <- read_raster(prev_path)
  cur_r <- read_raster(cur_path)
  prev_r <- align_to(prev_r, cur_r)

  prev_frame <- frame_matrix(prev_r, trim = cli$trim)
  cur_frame <- frame_matrix(cur_r, trim = cli$trim)

  if (prev_frame$n_valid < 10L || cur_frame$n_valid < 10L) {
    stop("One of the frames has too few finite pixels", call. = FALSE)
  }
  if (prev_frame$n_missing > 0L) {
    add_warning(sprintf(
      "%d missing pixels in the previous frame were treated as zero weight",
      prev_frame$n_missing
    ))
  }
  if (cur_frame$n_missing > 0L) {
    add_warning(sprintf(
      "%d missing pixels in the current frame were treated as zero weight",
      cur_frame$n_missing
    ))
  }

  f_prev <- weight_field(prev_frame$matrix, threshold = cli$threshold)
  f_cur <- weight_field(cur_frame$matrix, threshold = cli$threshold)
  if (!identical(f_prev$field, f_cur$field)) {
    add_warning("the two frames fell back to different weight fields")
  }

  est <- estimate_motion(f_prev$w, f_cur$w, method = cli$method,
                         max_shift = cli$max_shift)
  motion <- combine_estimate(est, cur_frame, dt_min)

  payload <- build_payload(
    prev_path, cur_path, prev_time, cur_time,
    cur_frame,
    list(prev = f_prev, cur = f_cur),
    motion, dt_min,
    generated_utc = cli$generated_utc
  )

  if (is.null(cli$out)) stop("--out is required", call. = FALSE)
  write_payload(payload, cli$out)

  log_msg(
    paste0(
      "nowcast_optical_flow: dx=%.2f dy=%.2f cells | ",
      "u=%.1f v=%.1f km/h | score=%.3f | dt=%.1f min"
    ),
    est$dx_cells, est$dy_cells, motion$u_kmh, motion$v_kmh,
    est$score, dt_min
  )
  log_msg("output: %s", cli$out)
  invisible(0L)
}

if (sys.nframe() == 0L) {
  status <- tryCatch(
    main(),
    error = function(e) {
      cat("ERROR:", conditionMessage(e), "\n", file = stderr())
      1L
    }
  )
  quit(save = "no", status = as.integer(status))
}
