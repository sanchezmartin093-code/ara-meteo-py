#!/usr/bin/env Rscript
# Build the station-level feature table for the exploratory W1 calibrated blend.
#
# Inputs:
#   * W1 station catalogue (observed, station/time)
#   * GFS 0.25 deg environmental GRIBs from fetch_gfs_env_hindcast.py
#   * GEFS mean/spread snapshots from hindcast_gefs_run.py
# Output:
#   * one CSV row per catalog event with GFS physical features, GEFS summary
#     features and the chronological event-level split (60/20/20 by event time).
#
# Usage:
#   Rscript scripts/build_w1_feature_table.R \
#     --catalog datos/hindcast/events_w1_2021_2026.csv \
#     --gfs-raw-dir datos/hindcast/gfs_env/raw \
#     --gefs-snapshots-dir datos/hindcast/gefs_run/snapshots \
#     --out datos/hindcast/w1_blend/w1_features.csv
#   Rscript scripts/build_w1_feature_table.R --selftest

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

has_flag <- function(name) name %in% commandArgs(trailingOnly = TRUE)

parse_utc <- function(x) {
  as.POSIXct(sub("Z$", "", trimws(as.character(x))), format = "%Y-%m-%dT%H:%M:%S", tz = "UTC")
}

assign_splits <- function(times, train_fraction = 0.6, validation_fraction = 0.2) {
  rounded <- floor(as.numeric(times) / 3600) * 3600
  unique_keys <- sort(unique(rounded))
  n <- length(unique_keys)
  if (n == 0) return(character(0))
  if (n < 3) {
    splits <- rep("train", n)
  } else {
    n_train <- max(1L, floor(train_fraction * n))
    n_val <- max(1L, floor((train_fraction + validation_fraction) * n) - n_train)
    if (n_train + n_val >= n) n_val <- max(1L, n - n_train - 1L)
    if (n_train + n_val >= n) n_train <- max(1L, n - n_val - 1L)
    splits <- c(
      rep("train", n_train),
      rep("validation", n_val),
      rep("test", n - n_train - n_val)
    )
  }
  map <- setNames(splits, format(as.POSIXct(unique_keys, origin = "1970-01-01", tz = "UTC"),
                                  "%Y-%m-%d %H:%M:%S", tz = "UTC"))
  unname(map[format(as.POSIXct(rounded, origin = "1970-01-01", tz = "UTC"),
                    "%Y-%m-%d %H:%M:%S", tz = "UTC")])
}

sample_nearest_grid <- function(grid, field, lat, lon) {
  bbox <- as.numeric(grid$bbox)
  nx <- as.integer(grid$nx); ny <- as.integer(grid$ny)
  if (length(bbox) != 4 || anyNA(c(nx, ny, bbox)) || nx < 2 || ny < 2) return(NA_real_)
  if (lat < bbox[2] || lat > bbox[4] || lon < bbox[1] || lon > bbox[3]) return(NA_real_)
  ix <- (lon - bbox[1]) / (bbox[3] - bbox[1]) * (nx - 1)
  iy <- (bbox[4] - lat) / (bbox[4] - bbox[2]) * (ny - 1)
  col <- max(0L, min(nx - 1L, as.integer(floor(ix + 0.5))))
  row <- max(0L, min(ny - 1L, as.integer(floor(iy + 0.5))))
  val <- field[row * nx + col + 1L]
  if (length(val) != 1 || is.null(val) || !is.finite(val)) NA_real_ else as.numeric(val)
}

layer_column <- function(df, pattern) {
  hit <- grep(pattern, names(df))
  if (!length(hit)) return(rep(NA_real_, nrow(df)))
  suppressWarnings(as.numeric(df[[hit[1]]]))
}

selftest <- function() {
  times <- as.POSIXct(sprintf("2025-01-%02d 00:00:00", 1:10), tz = "UTC")
  splits <- assign_splits(times)
  stopifnot(sum(splits == "train") == 6, sum(splits == "validation") == 2, sum(splits == "test") == 2)
  grid <- list(bbox = c(-60, -30, -50, -20), nx = 3L, ny = 3L)
  field <- c(1, 2, 3, 4, 5, 6, 7, 8, 9)
  stopifnot(sample_nearest_grid(grid, field, -25, -55) == 5)
  stopifnot(is.na(sample_nearest_grid(grid, field, 0, 0)))
  cat("w1 feature table selftest: OK\n")
  invisible(NULL)
}

main <- function() {
  if (has_flag("--selftest")) {
    selftest()
    return(invisible(NULL))
  }
  catalog_path <- arg_value("--catalog")
  gfs_raw_dir <- arg_value("--gfs-raw-dir")
  gefs_snapshots_dir <- arg_value("--gefs-snapshots-dir")
  glm_features_path <- arg_value("--glm-features", NULL)
  out_path <- arg_value("--out")
  if (is.null(catalog_path) || is.null(gfs_raw_dir) || is.null(gefs_snapshots_dir) || is.null(out_path)) {
    stop("--catalog, --gfs-raw-dir, --gefs-snapshots-dir and --out are required", call. = FALSE)
  }
  cat_tbl <- read.csv(catalog_path, stringsAsFactors = FALSE, check.names = FALSE)
  required <- c("event_id", "event_time_utc", "station_id", "lat", "lon", "observed")
  if (length(setdiff(required, names(cat_tbl)))) {
    stop("catalog missing required columns", call. = FALSE)
  }
  times <- parse_utc(cat_tbl$event_time_utc)
  splits <- assign_splits(times)

  rows <- vector("list", nrow(cat_tbl))
  for (i in seq_len(nrow(cat_tbl))) {
    event_id <- as.character(cat_tbl$event_id[i])
    lat <- as.numeric(cat_tbl$lat[i]); lon <- as.numeric(cat_tbl$lon[i])
    event_dir <- file.path(gfs_raw_dir, event_id)
    manifest_path <- file.path(event_dir, "manifest.json")
    if (!file.exists(manifest_path)) stop("missing GFS env manifest: ", manifest_path, call. = FALSE)
    manifest <- fromJSON(manifest_path, simplifyVector = TRUE)
    if (!identical(as.character(manifest$status), "ok")) stop("GFS env manifest not ok: ", event_id, call. = FALSE)
    grib_rel <- as.character(manifest$sources$grib$path)
    grib_path <- file.path(event_dir, grib_rel)
    r <- rast(grib_path)
    pts <- data.frame(x = lon, y = lat)
    ex <- terra::extract(r, pts, method = "bilinear")
    if (!nrow(ex)) stop("GFS extract failed: ", event_id, call. = FALSE)
    gust <- layer_column(ex, "^GUST")[1] * 3.6
    mucape <- layer_column(ex, "^CAPE")[1]
    cin <- abs(layer_column(ex, "^CIN")[1])
    prmsl <- layer_column(ex, "^PRMSL")[1]
    qnh <- if (is.finite(prmsl)) if (prmsl > 80000) prmsl / 100 else prmsl else NA_real_
    pwat <- layer_column(ex, "^PWAT")[1]
    u10 <- layer_column(ex, "^UGRD_10")[1]; v10 <- layer_column(ex, "^VGRD_10")[1]
    u850 <- layer_column(ex, "^UGRD_85000")[1]; v850 <- layer_column(ex, "^VGRD_85000")[1]
    u700 <- layer_column(ex, "^UGRD_70000")[1]; v700 <- layer_column(ex, "^VGRD_70000")[1]
    u500 <- layer_column(ex, "^UGRD_50000")[1]; v500 <- layer_column(ex, "^VGRD_50000")[1]
    shear <- if (all(is.finite(c(u10, v10, u500, v500)))) sqrt((u500 - u10)^2 + (v500 - v10)^2) else NA_real_
    s850 <- if (all(is.finite(c(u850, v850)))) sqrt(u850^2 + v850^2) else NA_real_
    s700 <- if (all(is.finite(c(u700, v700)))) sqrt(u700^2 + v700^2) else NA_real_
    sallj <- if (all(is.finite(c(v850, s850, s700)))) as.integer(v850 < 0 & s850 >= 12 & (s850 - s700) >= 6) else NA_integer_

    snap_path <- file.path(gefs_snapshots_dir, paste0("mvp_", event_id, ".json"))
    gefs_prob <- NA_real_; gefs_mean <- NA_real_; gefs_spread <- NA_real_
    if (file.exists(snap_path)) {
      js <- fromJSON(snap_path, simplifyVector = TRUE)
      fr_name <- names(js$py_frames)[1]
      fr <- js$py_frames[[fr_name]]
      grid <- js$meta$py_grid
      gefs_prob <- sample_nearest_grid(grid, as.numeric(fr$w1_probability), lat, lon)
      gefs_mean <- sample_nearest_grid(grid, as.numeric(fr$gust_mean_kmh), lat, lon)
      gefs_spread <- sample_nearest_grid(grid, as.numeric(fr$gust_spread_kmh), lat, lon)
    }
    rows[[i]] <- data.frame(
      event_id = event_id,
      event_time_utc = cat_tbl$event_time_utc[i],
      station_id = cat_tbl$station_id[i],
      lat = lat, lon = lon,
      observed = as.integer(cat_tbl$observed[i]),
      split = splits[i],
      gfs_gust_kmh = round(gust, 2),
      gfs_mucape_jkg = round(mucape, 1),
      gfs_cin_jkg = round(cin, 1),
      gfs_shear_ms = round(shear, 2),
      gfs_u10 = round(u10, 2), gfs_v10 = round(v10, 2),
      gfs_u850 = round(u850, 2), gfs_v850 = round(v850, 2),
      gfs_u700 = round(u700, 2), gfs_v700 = round(v700, 2),
      gfs_u500 = round(u500, 2), gfs_v500 = round(v500, 2),
      gfs_sallj_flag = sallj,
      gfs_pwat_mm = round(pwat, 1),
      gfs_qnh_hpa = round(qnh, 1),
      gefs_prob = round(gefs_prob, 5),
      gefs_mean_kmh = round(gefs_mean, 2),
      gefs_spread_kmh = round(gefs_spread, 2),
      stringsAsFactors = FALSE
    )
  }
  out <- do.call(rbind, rows)
  if (!is.null(glm_features_path) && nzchar(glm_features_path)) {
    if (!file.exists(glm_features_path)) stop("GLM features file not found: ", glm_features_path, call. = FALSE)
    gf <- read.csv(glm_features_path, stringsAsFactors = FALSE, check.names = FALSE)
    keep <- intersect(c("event_id", "glm_status", "glm_n_files", "glm_flash_count_total",
                        "glm_flash_count_25km", "glm_flash_count_100km",
                        "glm_flash_energy_100km", "glm_any_100km"), names(gf))
    gf <- gf[, keep, drop = FALSE]
    gf <- gf[!duplicated(gf$event_id), , drop = FALSE]
    idx <- match(out$event_id, gf$event_id)
    for (col in setdiff(keep, "event_id")) out[[col]] <- gf[[col]][idx]
    cat(sprintf("GLM features joined: %d/%d events\n", sum(!is.na(idx)), nrow(out)))
  }
  dir.create(dirname(out_path), recursive = TRUE, showWarnings = FALSE)
  write.csv(out, out_path, row.names = FALSE, na = "", quote = TRUE)
  cat(sprintf("w1 feature table: %d rows, %d train / %d validation / %d test -> %s\n",
              nrow(out), sum(out$split == "train"), sum(out$split == "validation"),
              sum(out$split == "test"), out_path))
}

main()
