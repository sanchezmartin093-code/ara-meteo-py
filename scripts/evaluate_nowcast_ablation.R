#!/usr/bin/env Rscript
# Evaluate deterministic advection on archived GOES C13 frame triples.
#
# This is an ablation harness, not a full skill assessment:
#   * motion is estimated from t0 -> t1 and applied to t1 -> t2;
#   * t2 is the independent later frame, so the optical vector is a one-step
#     forecast, not an oracle computed from the verification pair;
#   * only persistence, a documented fixed NE demo vector and the optical
#     vector are available without a historical NWP cycle for the case.
#
# It computes MAE, bias and spatial FSS of the cold-cloud mask at 20/40/60 km.
# The sample is small and must be labelled as descriptive.
#
# Usage:
#   Rscript scripts/evaluate_nowcast_ablation.R
#   Rscript scripts/evaluate_nowcast_ablation.R --out /tmp/ablation.json
#   Rscript scripts/evaluate_nowcast_ablation.R --selftest
#
# See docs/NOWCAST_ABLATION.md.

suppressPackageStartupMessages({
  library(terra)
  library(jsonlite)
})

DEFAULT_FRAMES_DIR <- "datos/archive/goes"
DEFAULT_OUT <- "datos/outputs/nowcast_ablation.json"
SCHEMA_ID <- "ara-alert/nowcast-ablation/v1"
THRESHOLD_C <- -35
FSS_KM <- c(20, 40, 60)
FIXED_NE <- c(u_kmh = 10.0, v_kmh = 15.0)

arg_value <- function(name, default = NULL) {
  args <- commandArgs(trailingOnly = TRUE)
  hit <- which(args == name)
  if (length(hit) == 0) return(default)
  if (hit[1] == length(args)) stop("Missing value for ", name, call. = FALSE)
  args[hit[1] + 1]
}

has_flag <- function(name) name %in% commandArgs(trailingOnly = TRUE)

parse_frame_time <- function(path) {
  stamp <- sub(".*_([0-9]{14})[.]tif$", "\\1", basename(path))
  as.POSIXct(stamp, format = "%Y%m%d%H%M%S", tz = "UTC")
}

read_frame <- function(path) {
  r <- terra::rast(path)
  m <- terra::as.matrix(r, wide = TRUE)
  m[!is.finite(m)] <- NA_real_
  list(matrix = m, raster = r)
}

frame_geometry <- function(r) {
  e <- terra::ext(r)
  list(
    res_lon = terra::xres(r),
    res_lat = terra::yres(r),
    lat_mid = (e[3] + e[4]) / 2,
    nrow = terra::nrow(r),
    ncol = terra::ncol(r)
  )
}

advect_matrix <- function(m, u_kmh, v_kmh, lead_min, geom) {
  if (!is.finite(u_kmh) || !is.finite(v_kmh)) {
    return(matrix(NA_real_, nrow(m), ncol(m)))
  }
  km_lon <- geom$res_lon * 111.32 * cos(geom$lat_mid * pi / 180)
  km_lat <- geom$res_lat * 110.57
  if (!is.finite(km_lon) || km_lon <= 0 || !is.finite(km_lat) || km_lat <= 0) {
    return(matrix(NA_real_, nrow(m), ncol(m)))
  }
  dt_h <- lead_min / 60
  drow <- (v_kmh * dt_h) / km_lat
  dcol <- (u_kmh * dt_h) / km_lon

  nr <- nrow(m)
  nc <- ncol(m)
  out <- matrix(NA_real_, nr, nc)
  for (r in seq_len(nr)) {
    for (c in seq_len(nc)) {
      sr <- r + drow
      sc <- c - dcol
      if (sr < 1 || sr > nr || sc < 1 || sc > nc) next
      r0 <- floor(sr)
      c0 <- floor(sc)
      fr <- sr - r0
      fc <- sc - c0
      r1 <- min(r0 + 1, nr)
      c1 <- min(c0 + 1, nc)
      r0 <- min(max(r0, 1), nr)
      c0 <- min(max(c0, 1), nc)
      vals <- m[cbind(c(r0, r0, r1, r1), c(c0, c1, c0, c1))]
      if (anyNA(vals)) next
      top <- vals[1] * (1 - fc) + vals[2] * fc
      bottom <- vals[3] * (1 - fc) + vals[4] * fc
      out[r, c] <- top * (1 - fr) + bottom * fr
    }
  }
  out
}

focal_fraction <- function(binary, radius_km, geom) {
  km_lon <- geom$res_lon * 111.32 * cos(geom$lat_mid * pi / 180)
  km_lat <- geom$res_lat * 110.57
  k_col <- 2 * floor(radius_km / km_lon) + 1
  k_row <- 2 * floor(radius_km / km_lat) + 1
  k_col <- min(max(k_col, 3), geom$ncol)
  k_row <- min(max(k_row, 3), geom$nrow)
  if (k_col %% 2 == 0) k_col <- max(3, k_col - 1)
  if (k_row %% 2 == 0) k_row <- max(3, k_row - 1)
  r <- terra::rast(binary)
  w <- matrix(1, nrow = k_row, ncol = k_col)
  f <- terra::focal(r, w = w, fun = mean, na.rm = TRUE, fillvalue = NA)
  terra::as.matrix(f, wide = TRUE)
}

fss <- function(forecast_cold, truth_cold, radius_km, geom) {
  f <- focal_fraction(forecast_cold, radius_km, geom)
  o <- focal_fraction(truth_cold, radius_km, geom)
  valid <- is.finite(f) & is.finite(o)
  if (!any(valid)) return(NA_real_)
  denom <- sum(f[valid]^2 + o[valid]^2)
  if (!is.finite(denom) || denom == 0) return(NA_real_)
  1 - sum((f[valid] - o[valid])^2) / denom
}

binary_metrics <- function(forecast_cold, truth_cold) {
  valid <- is.finite(forecast_cold) & is.finite(truth_cold)
  f <- forecast_cold[valid] == 1
  o <- truth_cold[valid] == 1
  h <- sum(f & o)
  fa <- sum(f & !o)
  miss <- sum(!f & o)
  cn <- sum(!f & !o)
  list(
    hits = as.integer(h),
    false_alarms = as.integer(fa),
    misses = as.integer(miss),
    correct_negatives = as.integer(cn),
    pod = if (h + miss > 0) h / (h + miss) else NA_real_,
    far = if (h + fa > 0) fa / (h + fa) else NA_real_,
    csi = if (h + miss + fa > 0) h / (h + miss + fa) else NA_real_
  )
}

optical_motion <- function(prev, cur, generated_utc) {
  out <- tempfile(fileext = ".json")
  on.exit(unlink(out), add = TRUE)
  args <- c(
    "scripts/nowcast_optical_flow.R",
    "--prev", prev,
    "--cur", cur,
    "--out", out,
    "--generated-utc", generated_utc
  )
  proc <- tryCatch(
    system2("Rscript", args, stdout = TRUE, stderr = TRUE),
    error = function(e) NULL
  )
  status <- attr(proc, "status")
  if (is.null(status)) status <- 0L
  if (status != 0 || !file.exists(out)) {
    return(list(ok = FALSE, reason = paste(proc, collapse = " ")))
  }
  js <- tryCatch(fromJSON(out, simplifyVector = TRUE), error = function(e) NULL)
  if (is.null(js) || is.null(js$motion)) {
    return(list(ok = FALSE, reason = "optical JSON has no motion"))
  }
  list(
    ok = TRUE,
    u_kmh = as.numeric(js$motion$u_kmh),
    v_kmh = as.numeric(js$motion$v_kmh),
    speed_kmh = as.numeric(js$motion$speed_kmh),
    dir_to_deg = as.numeric(js$motion$dir_to_deg),
    score = as.numeric(js$score),
    confidence = as.character(js$confidence),
    source = "optical"
  )
}

evaluate_case <- function(t0_path, t1_path, t2_path, threshold_c, fss_km) {
  t0 <- read_frame(t0_path)
  t1 <- read_frame(t1_path)
  t2 <- read_frame(t2_path)
  geom <- frame_geometry(t1$raster)
  lead_min <- as.numeric(difftime(parse_frame_time(t2_path),
                                  parse_frame_time(t1_path), units = "mins"))
  generated <- format(parse_frame_time(t1_path), "%Y-%m-%dT%H:%M:%SZ", tz = "UTC")
  optical <- optical_motion(t0_path, t1_path, generated)

  modes <- list(
    persistence = list(u_kmh = 0, v_kmh = 0, available = TRUE),
    fixed_ne = list(u_kmh = FIXED_NE[["u_kmh"]], v_kmh = FIXED_NE[["v_kmh"]], available = TRUE)
  )
  if (isTRUE(optical$ok)) {
    modes$optical <- list(
      u_kmh = optical$u_kmh,
      v_kmh = optical$v_kmh,
      available = TRUE,
      score = optical$score,
      confidence = optical$confidence
    )
  }

  truth_cold <- (t2$matrix <= threshold_c) * 1
  results <- list()
  for (name in names(modes)) {
    mode <- modes[[name]]
    forecast <- advect_matrix(t1$matrix, mode$u_kmh, mode$v_kmh, lead_min, geom)
    valid <- is.finite(forecast) & is.finite(t2$matrix)
    mae <- if (any(valid)) mean(abs(forecast[valid] - t2$matrix[valid])) else NA_real_
    bias <- if (any(valid)) mean(forecast[valid] - t2$matrix[valid]) else NA_real_
    forecast_cold <- (forecast <= threshold_c) * 1
    fss_values <- setNames(lapply(fss_km, function(km) {
      fss(forecast_cold, truth_cold, km, geom)
    }), paste0("fss_", fss_km, "km"))
    results[[name]] <- list(
      u_kmh = mode$u_kmh,
      v_kmh = mode$v_kmh,
      available = mode$available,
      score = if (!is.null(mode$score)) mode$score else NA_real_,
      confidence = if (!is.null(mode$confidence)) mode$confidence else NA_character_,
      mae_bt_c = mae,
      bias_bt_c = bias,
      coverage = if (any(valid)) sum(valid) / length(valid) else 0,
      cold = binary_metrics(forecast_cold, truth_cold),
      fss = fss_values
    )
  }

  list(
    case_id = paste0("c13_", format(parse_frame_time(t1_path), "%Y%m%dT%H%MZ", tz = "UTC")),
    t0_utc = format(parse_frame_time(t0_path), "%Y-%m-%dT%H:%M:%SZ", tz = "UTC"),
    t1_utc = format(parse_frame_time(t1_path), "%Y-%m-%dT%H:%M:%SZ", tz = "UTC"),
    t2_utc = format(parse_frame_time(t2_path), "%Y-%m-%dT%H:%M:%SZ", tz = "UTC"),
    lead_min = lead_min,
    optical = optical,
    modes = results
  )
}

discover_cases <- function(frames_dir) {
  files <- sort(list.files(frames_dir, pattern = "^goes19_c13_bt_apparent_.*[.]tif$",
                           full.names = TRUE))
  if (length(files) < 3) return(list())
  times <- as.numeric(as.POSIXct(
    sub(".*_([0-9]{14})[.]tif$", "\\1", basename(files)),
    format = "%Y%m%d%H%M%S", tz = "UTC"
  ))
  cases <- list()
  for (i in seq_len(length(files) - 2)) {
    gap1 <- (times[i + 1] - times[i]) / 60
    gap2 <- (times[i + 2] - times[i + 1]) / 60
    if (!is.finite(gap1) || !is.finite(gap2)) next
    if (gap1 < 15 || gap1 > 90 || gap2 < 15 || gap2 > 90) next
    # A one-step motion estimate can be applied over a different target lead;
    # require the two intervals to be within a factor of two so the constant
    # velocity assumption remains defensible.
    ratio <- gap1 / gap2
    if (!is.finite(ratio) || ratio < 0.5 || ratio > 2) next
    cases[[length(cases) + 1]] <- list(
      t0 = files[i], t1 = files[i + 1], t2 = files[i + 2]
    )
  }
  cases
}

summarise_modes <- function(cases) {
  if (!length(cases)) return(list())
  modes <- unique(unlist(lapply(cases, function(x) names(x$modes))))
  out <- list()
  for (mode in modes) {
    rows <- lapply(cases, function(case) case$modes[[mode]])
    rows <- rows[!vapply(rows, is.null, logical(1))]
    if (!length(rows)) next
    fss_names <- paste0("fss_", FSS_KM, "km")
    out[[mode]] <- list(
      n_cases = length(rows),
      mean_mae_bt_c = mean(vapply(rows, function(x) x$mae_bt_c, numeric(1)), na.rm = TRUE),
      mean_bias_bt_c = mean(vapply(rows, function(x) x$bias_bt_c, numeric(1)), na.rm = TRUE),
      mean_coverage = mean(vapply(rows, function(x) x$coverage, numeric(1)), na.rm = TRUE),
      fss = setNames(lapply(fss_names, function(name) {
        mean(vapply(rows, function(x) x$fss[[name]], numeric(1)), na.rm = TRUE)
      }), fss_names)
    )
  }
  out
}

selftest <- function() {
  checks <- 0
  check <- function(ok, msg) {
    if (!isTRUE(ok)) stop(msg, call. = FALSE)
    checks <<- checks + 1
  }

  nr <- 41
  nc <- 41
  blob <- function(r0, c0) {
    m <- matrix(0, nr, nc)
    rr <- seq_len(nr)
    cc <- seq_len(nc)
    m <- outer(rr, cc, function(r, c) exp(-(((r - r0)^2 + (c - c0)^2) / 8)))
    m
  }
  t1 <- blob(15, 15)
  t2 <- blob(13, 17)
  geom <- list(res_lon = 1, res_lat = 1, lat_mid = 0, nrow = nr, ncol = nc)
  # +2 columns east and +2 rows north in 60 min.
  adv <- advect_matrix(t1, 2 * 111.32, 2 * 110.57, 60, geom)
  mae_adv <- mean(abs(adv - t2), na.rm = TRUE)
  mae_persist <- mean(abs(t1 - t2), na.rm = TRUE)
  check(mae_adv < mae_persist, "advection must beat persistence on a synthetic blob")

  identical <- fss((t1 <= 0.5) * 1, (t1 <= 0.5) * 1, 10, geom)
  check(abs(identical - 1) < 1e-9, "FSS identical must be 1")
  a <- matrix(0, nr, nc)
  b <- matrix(0, nr, nc)
  a[5, 5] <- 1
  b[35, 35] <- 1
  disjoint <- fss(a, b, 2, geom)
  check(disjoint < 0.1, "FSS disjoint must be low")

  bm <- binary_metrics((t1 > 0.5) * 1, (t1 > 0.5) * 1)
  check(bm$pod == 1 && bm$far == 0 && bm$csi == 1, "binary metrics")

  cat(sprintf("selftest: OK (%d checks)\n", checks))
  invisible(NULL)
}

main <- function() {
  if (has_flag("--selftest")) {
    selftest()
    return(invisible(NULL))
  }

  frames_dir <- arg_value("--frames-dir", DEFAULT_FRAMES_DIR)
  out_path <- arg_value("--out", DEFAULT_OUT)
  threshold_c <- as.numeric(arg_value("--threshold-c", as.character(THRESHOLD_C)))
  fss_km <- as.numeric(strsplit(arg_value("--fss-km", paste(FSS_KM, collapse = ",")), ",")[[1]])
  generated_utc <- arg_value("--generated-utc",
                             format(Sys.time(), "%Y-%m-%dT%H:%M:%SZ", tz = "UTC"))

  cases <- discover_cases(frames_dir)
  if (!length(cases)) {
    stop("No consecutive C13 frame triples found in ", frames_dir, call. = FALSE)
  }
  evaluated <- lapply(cases, function(case) {
    evaluate_case(case$t0, case$t1, case$t2, threshold_c, fss_km)
  })

  payload <- list(
    schema = SCHEMA_ID,
    generated_utc = generated_utc,
    frames_dir = frames_dir,
    threshold_c = threshold_c,
    fss_km = fss_km,
    fixed_ne_kmh = list(u = FIXED_NE[["u_kmh"]], v = FIXED_NE[["v_kmh"]]),
    n_cases = length(evaluated),
    cases = evaluated,
    summary = summarise_modes(evaluated),
    limitations = c(
      "Small opportunistic sample from the archive; descriptive only.",
      "The optical vector is estimated from t0->t1 and applied to t1->t2; it is a one-step forecast, not an oracle on the verification pair.",
      "No historical NWP cycle is paired with these frames, so steering/blend modes are not evaluated here.",
      "FSS uses approximate rectangular neighbourhoods based on mean cell size; it is not the frozen 20/40/60 km SAP implementation.",
      "This is an advection diagnostic, not a calibrated probability or an alert-skill claim."
    )
  )

  dir.create(dirname(out_path), recursive = TRUE, showWarnings = FALSE)
  write_json(payload, out_path, auto_unbox = TRUE, pretty = TRUE,
             na = "null", null = "null", digits = NA)
  cat(sprintf("nowcast ablation: %d cases, modes %s\n",
              length(evaluated), paste(names(payload$summary), collapse = ", ")))
  cat("output:", out_path, "\n")
}

if (sys.nframe() == 0) main()
