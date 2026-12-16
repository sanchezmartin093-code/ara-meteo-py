#!/usr/bin/env Rscript
# Build a probability snapshot from all 31 GEFS member surface GUST messages.
# w1_probability is the member fraction with GUST >= threshold km/h.
suppressPackageStartupMessages({ library(terra); library(jsonlite) })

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
  threshold <- suppressWarnings(as.numeric(arg_value("--threshold-kmh", "90")))
  if (is.null(event_dir) || is.null(out_path)) stop("--event-dir and --out required", call. = FALSE)
  if (!is.finite(threshold) || threshold <= 0) stop("invalid --threshold-kmh", call. = FALSE)
  manifest_path <- file.path(event_dir, "manifest.json")
  if (!file.exists(manifest_path)) stop("missing manifest: ", manifest_path, call. = FALSE)
  manifest <- fromJSON(manifest_path, simplifyVector = TRUE)
  if (!identical(as.character(manifest$status), "ok")) stop("manifest not ok", call. = FALSE)
  grib_rel <- as.character(manifest$sources$grib$path)
  grib_path <- file.path(event_dir, grib_rel)
  if (!file.exists(grib_path)) stop("GRIB not found: ", grib_path, call. = FALSE)
  r <- rast(grib_path)
  n_members <- nlyr(r)
  if (n_members < 2) stop("expected multiple GEFS member layers, got ", n_members, call. = FALSE)
  tmpl <- rast(nrows = 165, ncols = 165, ext = ext(-63.5, -53.5, -28.5, -19.0), crs = "EPSG:4326")
  rr <- resample(r, tmpl, method = "bilinear")
  kmh <- as.matrix(rr) * 3.6
  if (nrow(kmh) != 165 * 165 || ncol(kmh) != n_members) stop("unexpected GEFS member matrix", call. = FALSE)
  if (anyNA(kmh)) stop("missing GEFS member values; refusing to invent probability", call. = FALSE)
  hits <- kmh >= threshold
  prob <- rowMeans(hits)
  mean_kmh <- rowMeans(kmh)
  spread_kmh <- sqrt(rowSums((kmh - mean_kmh)^2) / (n_members - 1))
  max_kmh <- apply(kmh, 1, max)
  lead <- as.integer(manifest$lead_hours)
  frame <- list(
    w1_probability = round(prob, 4),
    gust_mean_kmh = round(mean_kmh, 1),
    gust_spread_kmh = round(spread_kmh, 1),
    gust_max_member_kmh = round(max_kmh, 1)
  )
  snapshot <- list(
    meta = list(
      product = "Ara Alert GEFS 31-member hindcast snapshot",
      generated_utc = as.character(manifest$cycle_utc),
      valid_utc = as.character(manifest$valid_utc),
      data_mode = "hindcast_gefs_members",
      source = "NOAA GEFS 0.5 deg pgrb2b surface GUST, 31 members (NOAA AWS Open Data, public domain)",
      shadow_mode = TRUE,
      disclaimer = "NO OFICIAL — la autoridad competente es la DMH-DINAC.",
      forecast_hours = lead,
      py_grid = list(bbox = c(-63.5, -28.5, -53.5, -19.0), nx = 165L, ny = 165L),
      threshold_kmh = threshold,
      ensemble_members = n_members,
      probability_method = "member_fraction_ge_threshold",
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
  cat(sprintf("gefs members snapshot: %s (%d members, lead %dh, max P=%.3f)\n",
              out_path, n_members, lead, max(prob)))
}
main()
