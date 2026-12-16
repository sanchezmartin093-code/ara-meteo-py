#!/usr/bin/env Rscript
# Build a probability snapshot from one GEFS mean/std GUST event directory.
#
# The snapshot stores a 165x165 py_grid frame with:
#   * w1_probability      Gaussian tail P(GUST >= threshold) from geavg/gespr
#   * gust_mean_kmh       ensemble mean surface gust (km/h)
#   * gust_spread_kmh     ensemble standard deviation (km/h)
#
# This is a Gaussian parameterisation of the official GEFS ensemble mean and
# standard deviation, not a member-fraction product. Missing cells stay null.

suppressPackageStartupMessages({
  library(terra)
  library(jsonlite)
})

arg_value <- function(name, default = NULL) {
  args <- commandArgs(trailingOnly = TRUE)
  hit <- which(args == name)
  if (!length(hit)) return(default)
  if (hit[1] == length(args)) stop("Missing value for ", name, call. = FALSE)
  args[hit[1] + 1]
}

main <- function() {
  event_dir <- arg_value("--event-dir")
  out_path <- arg_value("--out")
  threshold_arg <- suppressWarnings(as.numeric(arg_value("--threshold-kmh", "90")))
  if (is.null(event_dir) || is.null(out_path)) {
    stop("--event-dir and --out are required", call. = FALSE)
  }
  manifest_path <- file.path(event_dir, "manifest.json")
  if (!file.exists(manifest_path)) stop("manifest not found: ", manifest_path, call. = FALSE)
  manifest <- fromJSON(manifest_path, simplifyVector = TRUE)
  if (!identical(as.character(manifest$status), "ok")) {
    stop("event manifest status is not ok", call. = FALSE)
  }

  threshold <- if (is.finite(threshold_arg) && threshold_arg > 0) {
    threshold_arg
  } else suppressWarnings(as.numeric(manifest$threshold_kmh))
  if (!is.finite(threshold) || threshold <= 0) stop("invalid threshold", call. = FALSE)

  mean_rel <- manifest$sources$mean$path
  spread_rel <- manifest$sources$spread$path
  if (is.null(mean_rel) || is.null(spread_rel)) {
    stop("manifest lacks mean/spread GRIB paths", call. = FALSE)
  }
  mean_path <- file.path(event_dir, as.character(mean_rel))
  spread_path <- file.path(event_dir, as.character(spread_rel))
  if (!file.exists(mean_path) || !file.exists(spread_path)) {
    stop("GEFS GRIB file missing", call. = FALSE)
  }

  tmpl <- rast(nrows = 165, ncols = 165, ext = ext(-63.5, -53.5, -28.5, -19.0),
               crs = "EPSG:4326")
  read_kmh <- function(path) {
    r <- rast(path)
    if (nlyr(r) < 1) stop("empty GRIB raster: ", path, call. = FALSE)
    # GEFS GUST is m/s on the 0.25 deg global grid; terra handles the grid.
    rr <- resample(r[[1]], tmpl, method = "bilinear")
    as.numeric(values(rr, mat = FALSE)) * 3.6
  }
  mean_kmh <- read_kmh(mean_path)
  spread_kmh <- read_kmh(spread_path)
  if (length(mean_kmh) != 165 * 165 || length(spread_kmh) != 165 * 165) {
    stop("unexpected GEFS grid size after resampling", call. = FALSE)
  }
  finite <- is.finite(mean_kmh) & is.finite(spread_kmh)
  prob <- rep(NA_real_, length(mean_kmh))
  pos <- finite & spread_kmh > 0
  prob[pos] <- pnorm((threshold - mean_kmh[pos]) / spread_kmh[pos], lower.tail = FALSE)
  zero <- finite & spread_kmh <= 0
  prob[zero] <- ifelse(mean_kmh[zero] >= threshold, 1, 0)
  prob <- pmin(1, pmax(0, prob))
  mean_kmh[!is.finite(mean_kmh)] <- NA_real_
  spread_kmh[!is.finite(spread_kmh)] <- NA_real_

  lead <- as.integer(manifest$lead_hours)
  cycle <- as.character(manifest$cycle_utc)
  valid <- as.character(manifest$valid_utc)
  frame <- list(
    w1_probability = round(prob, 4),
    gust_mean_kmh = round(mean_kmh, 1),
    gust_spread_kmh = round(spread_kmh, 1)
  )
  snapshot <- list(
    meta = list(
      product = "Ara Alert GEFS hindcast snapshot",
      generated_utc = cycle,
      valid_utc = valid,
      data_mode = "hindcast_gefs_summary",
      source = paste(
        "NOAA GEFS 0.25 deg ensemble mean/std (geavg/gespr),",
        "NOAA AWS Open Data (public domain)"
      ),
      shadow_mode = TRUE,
      disclaimer = "NO OFICIAL — la autoridad competente es la DMH-DINAC.",
      forecast_hours = lead,
      py_grid = list(bbox = c(-63.5, -28.5, -53.5, -19.0), nx = 165L, ny = 165L),
      threshold_kmh = threshold,
      probability_method = "gaussian_ens_mean_spread",
      probability_field = "w1_probability",
      event_time_utc = as.character(manifest$event_time_utc),
      valid_gap_minutes = manifest$valid_gap_minutes
    ),
    frames = list(),
    py_frames = setNames(list(frame), as.character(lead))
  )
  dir.create(dirname(out_path), recursive = TRUE, showWarnings = FALSE)
  tmp <- paste0(out_path, ".tmp")
  write_json(snapshot, tmp, auto_unbox = TRUE, digits = 4, na = "null")
  file.rename(tmp, out_path)
  cat(sprintf("gefs snapshot: %s (lead %dh, max P=%.3f)\n",
              out_path, lead, max(prob, na.rm = TRUE)))
}

main()
