#!/usr/bin/env Rscript
# Fetch real-time NOAA GFS 0.25-deg hourly subset for South America & Paraguay
# from NOMADS (public domain) and export quantized + physical fields to JSON.

suppressPackageStartupMessages({
  library(terra)
  library(jsonlite)
})

args <- commandArgs(trailingOnly = TRUE)
out_json <- if (length(args) >= 1) args[1] else "datos/archive/nwp/gfs_live_latest.json"
dir.create(dirname(out_json), recursive = TRUE, showWarnings = FALSE)

hours <- c(0, 1, 2, 3, 6, 12, 18, 24)
sa_ext <- ext(-82, -34, -56, 13)
py_ext <- ext(-63.5, -53.5, -28.5, -19.0)

tmpl_sa <- rast(nrows = 138, ncols = 96, ext = sa_ext, crs = "EPSG:4326")
tmpl_py <- rast(nrows = 110, ncols = 110, ext = py_ext, crs = "EPSG:4326")

# Find latest available GFS cycle (try current and recent 6h cycles)
now_utc <- as.POSIXct(Sys.time(), tz = "UTC")
cand_times <- now_utc - c(0, 3, 6, 9, 12, 18) * 3600
cycles <- unique(lapply(cand_times, function(t) {
  h6 <- floor(as.numeric(format(t, "%H")) / 6) * 6
  list(
    ymd = format(t, "%Y%m%d"),
    hh  = sprintf("%02d", h6),
    iso = sprintf("%sT%02d:00:00Z", format(t, "%Y-%m-%d"), h6)
  )
}))

build_nomads_url <- function(ymd, hh, fhr) {
  sprintf(
    "https://nomads.ncep.noaa.gov/cgi-bin/filter_gfs_0p25_1hr.pl?dir=%%2Fgfs.%s%%2F%s%%2Fatmos&file=gfs.t%sz.pgrb2.0p25.f%03d&var_PRATE=on&var_CAPE=on&var_GUST=on&var_PRMSL=on&var_UGRD=on&var_VGRD=on&lev_surface=on&lev_mean_sea_level=on&lev_850_mb=on&subregion=&toplat=13&leftlon=-82&rightlon=-34&bottomlat=-56",
    ymd, hh, hh, fhr
  )
}

chosen <- NULL
tmp_grib <- tempfile(fileext = ".grib2")
for (cy in cycles) {
  u <- build_nomads_url(cy$ymd, cy$hh, 1)
  res <- tryCatch(download.file(u, tmp_grib, quiet = TRUE, mode = "wb"), error = function(e) 1)
  if (identical(res, 0L) && file.exists(tmp_grib) && file.info(tmp_grib)$size > 10000) {
    chosen <- cy
    break
  }
}

if (is.null(chosen)) {
  stop("No available GFS 0.25 cycle found on NOMADS")
}

clamp01 <- function(x) pmin(1, pmax(0, x))

extract_frame <- function(r, tmpl) {
  rr <- resample(r, tmpl, method = "bilinear")
  nms <- names(rr)
  get_lyr <- function(pattern) {
    idx <- grep(pattern, nms)
    if (length(idx) == 0) return(rep(0, ncell(tmpl)))
    v <- values(rr[[idx[1]]], mat = FALSE)
    v[is.na(v)] <- 0
    as.numeric(v)
  }

  prate_kg_m2_s <- get_lyr("^PRATE")
  cape_jkg <- get_lyr("^CAPE")
  gust_ms <- get_lyr("^GUST")
  prmsl_pa <- get_lyr("^PRMSL")
  u850_ms <- get_lyr("^UGRD.*850")
  v850_ms <- get_lyr("^VGRD.*850")

  rain_mmh <- round(pmax(0, prate_kg_m2_s * 3600), 1)
  gust_kmh <- round(pmax(0, gust_ms * 3.6), 1)
  sallj_kmh <- round(sqrt(u850_ms^2 + v850_ms^2) * 3.6, 1)
  qnh_hpa <- round(ifelse(prmsl_pa > 80000, prmsl_pa / 100, 1013), 1)

  # Transparent physical-to-index normalization (0..100)
  rain_idx <- as.integer(round(clamp01(rain_mmh / 15.0) * 100))
  wind_idx <- as.integer(round(clamp01((gust_kmh - 20.0) / 70.0) * 100))
  cape_norm <- clamp01(cape_jkg / 2500.0)
  storm_idx <- as.integer(round(clamp01(0.65 * cape_norm + 0.35 * clamp01(rain_mmh / 8.0)) * 100))
  hail_idx <- as.integer(round(clamp01(cape_norm * clamp01(gust_kmh / 60.0)) * 100))
  flood_idx <- as.integer(round(clamp01(rain_mmh / 25.0) * 100))

  list(
    rain = rain_idx,
    storm = storm_idx,
    wind_gust = wind_idx,
    hail_proxy = hail_idx,
    flash_flood = flood_idx,
    rain_mmh = rain_mmh,
    gust_kmh = gust_kmh,
    sallj_kmh = sallj_kmh,
    qnh_hpa = qnh_hpa,
    cape_jkg = as.integer(round(cape_jkg)),
    polygons = list()
  )
}

frames_sa <- list()
frames_py <- list()

for (h in hours) {
  u <- build_nomads_url(chosen$ymd, chosen$hh, h)
  ok <- tryCatch(download.file(u, tmp_grib, quiet = TRUE, mode = "wb"), error = function(e) 1)
  if (!identical(ok, 0L) || file.info(tmp_grib)$size < 10000) {
    stop(sprintf("Failed to fetch GFS f%03d", h))
  }
  r <- rast(tmp_grib)
  frames_sa[[as.character(h)]] <- extract_frame(r, tmpl_sa)
  frames_py[[as.character(h)]] <- extract_frame(r, tmpl_py)
}

payload <- list(
  source = "NOAA GFS 0.25 deg (NOMADS public domain)",
  cycle_utc = chosen$iso,
  fetched_utc = format(Sys.time(), "%Y-%m-%dT%H:%M:%SZ", tz = "UTC"),
  grid = list(bbox = c(-82, -56, -34, 13), nx = 96L, ny = 138L),
  py_grid = list(bbox = c(-63.5, -28.5, -53.5, -19.0), nx = 110L, ny = 110L),
  frames = frames_sa,
  py_frames = frames_py
)

tmp_json <- paste0(out_json, ".tmp")
write_json(payload, tmp_json, auto_unbox = TRUE)
file.rename(tmp_json, out_json)
cat(sprintf("GFS %s (%s) written to %s\n", chosen$iso, paste(hours, collapse=","), out_json))
