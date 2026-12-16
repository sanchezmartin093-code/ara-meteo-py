#!/usr/bin/env Rscript
# Fetch latest live NOAA GOES-19 ABI C13 (10.3 um) & GLM lightning flashes
# from s3://noaa-goes19 (public domain), project South America to WebMercator PNG
# (~40-90 KB), and save GLM flashes JSON.

suppressPackageStartupMessages({
  library(terra)
  library(jsonlite)
})

args <- commandArgs(trailingOnly = TRUE)
out_dir <- if (length(args) >= 1) args[1] else "datos/archive/goes"
dir.create(out_dir, recursive = TRUE, showWarnings = FALSE)

frames_dir <- file.path(out_dir, "frames")
dir.create(frames_dir, recursive = TRUE, showWarnings = FALSE)
out_png <- file.path(out_dir, "goes19_c13_sa_latest.png")
out_glm <- file.path(out_dir, "goes19_glm_latest.json")

parse_goes_epoch <- function(key_path) {
  b <- basename(key_path)
  m <- regmatches(b, regexec("_s(\\d{4})(\\d{3})(\\d{2})(\\d{2})(\\d{2})", b, perl = TRUE))[[1]]
  if (length(m) < 6) return(NA_integer_)
  yr <- as.integer(m[2]); doy <- as.integer(m[3])
  hh <- as.integer(m[4]); mm <- as.integer(m[5]); ss <- as.integer(m[6])
  base_day <- as.POSIXct(sprintf("%04d-01-01 00:00:00", yr), tz = "UTC") + (doy - 1L) * 86400
  as.integer(as.numeric(base_day) + hh * 3600 + mm * 60 + ss)
}

list_s3_keys <- function(prefix) {
  url <- sprintf("https://noaa-goes19.s3.amazonaws.com/?list-type=2&prefix=%s&max-keys=100", prefix)
  tmp <- tempfile(fileext = ".xml")
  ok <- tryCatch(download.file(url, tmp, quiet = TRUE, mode = "wb"), error = function(e) 1)
  if (!identical(ok, 0L) || !file.exists(tmp)) return(character(0))
  txt <- paste(readLines(tmp, warn = FALSE), collapse = "")
  m <- gregexpr("<Key>([^<]+)</Key>", txt, perl = TRUE)
  hits <- regmatches(txt, m)[[1]]
  sub("^<Key>(.*)</Key>$", "\\1", hits)
}

now_utc <- as.POSIXct(Sys.time(), tz = "UTC")
# Collect up to 18 frames (~3 hours at 10-min cadence) in chronological order.
cand_hours <- list(now_utc - 10800, now_utc - 7200, now_utc - 3600, now_utc)

all_c13 <- character(0)
glm_keys <- character(0)

for (t in cand_hours) {
  yr <- format(t, "%Y")
  doy <- sprintf("%03d", as.integer(format(t, "%j")))
  hh <- format(t, "%H")
  keys <- list_s3_keys(sprintf("ABI-L2-CMIPF/%s/%s/%s/", yr, doy, hh))
  c13 <- sort(keys[grepl("M6C13_G19", keys)])
  if (length(c13) > 0) all_c13 <- c(all_c13, c13)
}
all_c13 <- tail(sort(unique(all_c13)), 18)
abi_key <- if (length(all_c13) > 0) tail(all_c13, 1) else NULL

for (t in rev(cand_hours)) {
  if (length(glm_keys) > 0) break
  yr <- format(t, "%Y")
  doy <- sprintf("%03d", as.integer(format(t, "%j")))
  hh <- format(t, "%H")
  gkeys <- sort(list_s3_keys(sprintf("GLM-L2-LCFA/%s/%s/%s/", yr, doy, hh)))
  if (length(gkeys) > 0) glm_keys <- tail(gkeys, 6) # last ~2 minutes of flashes
}

if (is.null(abi_key)) stop("No live GOES-19 ABI C13 key found")

# South America bbox [-82, -56, -34, 13] in EPSG:3857
sa_4326 <- ext(-82, -34, -56, 13)
sa_3857 <- project(sa_4326, from = "EPSG:4326", to = "EPSG:3857")
tmpl_3857 <- rast(nrows = 575, ncols = 400, ext = sa_3857, crs = "EPSG:3857")

render_abi_png <- function(key, dest_png) {
  tmp_abi <- tempfile(fileext = ".nc")
  on.exit(unlink(tmp_abi), add = TRUE)
  abi_url <- paste0("https://noaa-goes19.s3.amazonaws.com/", key)
  ok <- tryCatch(download.file(abi_url, tmp_abi, quiet = TRUE, mode = "wb"), error = function(e) 1)
  if (!identical(ok, 0L) || !file.exists(tmp_abi)) return(FALSE)

  r_abi <- rast(tmp_abi)[[1]]
  ext(r_abi) <- ext(as.vector(ext(r_abi)) * 35786023)
  crs(r_abi) <- "+proj=geos +lon_0=-75.2 +h=35786023 +x_0=0 +y_0=0 +ellps=GRS80 +units=m +no_defs +sweep=x"

  r_sa <- project(r_abi, tmpl_3857, method = "bilinear")
  bt_c <- values(r_sa, mat = TRUE) - 273.15
  bt_mat <- matrix(bt_c[, 1], nrow = 575, ncol = 400, byrow = TRUE)

  nr <- 575; nc <- 400
  rgba <- array(0, dim = c(nr, nc, 4))

  m1 <- !is.na(bt_mat) & bt_mat <= -15 & bt_mat > -35
  m2 <- !is.na(bt_mat) & bt_mat <= -35 & bt_mat > -52
  m3 <- !is.na(bt_mat) & bt_mat <= -52 & bt_mat > -68
  m4 <- !is.na(bt_mat) & bt_mat <= -68

  t1 <- pmin(1, pmax(0, (-15 - bt_mat) / 20))
  t2 <- pmin(1, pmax(0, (-35 - bt_mat) / 17))
  t3 <- pmin(1, pmax(0, (-52 - bt_mat) / 16))
  t4 <- pmin(1, pmax(0, (-68 - bt_mat) / 20))

  rgba[,,1][m1] <- 0.25 + 0.15 * t1[m1]
  rgba[,,2][m1] <- 0.55 + 0.25 * t1[m1]
  rgba[,,3][m1] <- 0.85
  rgba[,,4][m1] <- 0.45 + 0.40 * t1[m1]

  rgba[,,1][m2] <- 0.95
  rgba[,,2][m2] <- 0.85 - 0.35 * t2[m2]
  rgba[,,3][m2] <- 0.15
  rgba[,,4][m2] <- 0.80 + 0.15 * t2[m2]

  rgba[,,1][m3] <- 0.92
  rgba[,,2][m3] <- 0.45 - 0.38 * t3[m3]
  rgba[,,3][m3] <- 0.10 + 0.10 * t3[m3]
  rgba[,,4][m3] <- 0.92

  rgba[,,1][m4] <- 0.85 + 0.15 * t4[m4]
  rgba[,,2][m4] <- 0.15 + 0.75 * t4[m4]
  rgba[,,3][m4] <- 0.85 + 0.15 * t4[m4]
  rgba[,,4][m4] <- 0.98

  tmp_png <- paste0(dest_png, ".tmp.png")
  grDevices::png(tmp_png, width = nc, height = nr, bg = "transparent")
  par(mar = c(0, 0, 0, 0), xaxs = "i", yaxs = "i")
  plot.new()
  rasterImage(grDevices::as.raster(rgba), 0, 0, 1, 1, interpolate = TRUE)
  dev.off()
  file.rename(tmp_png, dest_png)
  TRUE
}

latest_frame <- NULL
for (k in all_c13) {
  ep <- parse_goes_epoch(k)
  if (is.na(ep)) next
  fpath <- file.path(frames_dir, sprintf("c13_%d.png", ep))
  if (!file.exists(fpath)) {
    ok_r <- render_abi_png(k, fpath)
    if (!ok_r && identical(k, abi_key)) stop("Failed to render latest GOES-19 ABI frame")
  }
  if (file.exists(fpath)) latest_frame <- fpath
}

if (is.null(latest_frame) || !file.exists(latest_frame)) {
  stop("No rendered GOES-19 frame available")
}
tmp_latest <- paste0(out_png, ".tmp.png")
file.copy(latest_frame, tmp_latest, overwrite = TRUE)
file.rename(tmp_latest, out_png)

existing_frames <- sort(list.files(frames_dir, pattern = "^c13_\\d+\\.png$", full.names = TRUE))
if (length(existing_frames) > 18) {
  unlink(head(existing_frames, length(existing_frames) - 18))
}

# Extract GLM lightning flashes over South America
flashes <- list()
for (gk in glm_keys) {
  tg <- tempfile(fileext = ".nc")
  u <- paste0("https://noaa-goes19.s3.amazonaws.com/", gk)
  ok_g <- tryCatch(download.file(u, tg, quiet = TRUE, mode = "wb"), error = function(e) 1)
  if (!identical(ok_g, 0L)) next
  # Read flash_lon and flash_lat via terra or ncdf4/RNetCDF if present; fallback to ncdump
  lat_txt <- tryCatch(system2("ncdump", c("-v", "flash_lat", "-l", "100000", tg), stdout = TRUE, stderr = FALSE), error = function(e) NULL)
  lon_txt <- tryCatch(system2("ncdump", c("-v", "flash_lon", "-l", "100000", tg), stdout = TRUE, stderr = FALSE), error = function(e) NULL)
  parse_nc_vec <- function(lines, varname) {
    if (is.null(lines)) return(numeric(0))
    txt <- paste(lines, collapse = " ")
    m <- regexpr(paste0(varname, "\\s*=\\s*([^;]+);"), txt, perl = TRUE)
    if (m[1] < 0) return(numeric(0))
    sub_s <- sub(paste0(".*", varname, "\\s*=\\s*([^;]+);.*"), "\\1", regmatches(txt, m))
    vals <- suppressWarnings(as.numeric(strsplit(sub_s, ",")[[1]]))
    vals[!is.na(vals)]
  }
  lats <- parse_nc_vec(lat_txt, "flash_lat")
  lons <- parse_nc_vec(lon_txt, "flash_lon")
  n <- min(length(lats), length(lons))
  if (n > 0) {
    keep <- lons[1:n] >= -82 & lons[1:n] <= -34 & lats[1:n] >= -56 & lats[1:n] <= 13
    if (any(keep)) {
      idx <- which(keep)
      for (ii in idx) {
        flashes[[length(flashes) + 1]] <- c(round(lons[ii], 3), round(lats[ii], 3))
      }
    }
  }
}

scan_ts <- sub(".*_s(\\d{4})(\\d{3})(\\d{2})(\\d{2}).*", "\\1-\\2 \\3:\\4Z", basename(abi_key))
glm_payload <- list(
  source = "NOAA GOES-19 ABI C13 + GLM-L2-LCFA",
  abi_key = basename(abi_key),
  scan_label = scan_ts,
  fetched_utc = format(Sys.time(), "%Y-%m-%dT%H:%M:%SZ", tz = "UTC"),
  bbox = c(-82, -56, -34, 13),
  n_flashes = length(flashes),
  flashes = flashes
)

tmp_glm <- paste0(out_glm, ".tmp")
write_json(glm_payload, tmp_glm, auto_unbox = TRUE)
file.rename(tmp_glm, out_glm)

cat(sprintf("GOES-19 C13 PNG (%s, %.1f KB) + %d GLM flashes written.\n",
            basename(abi_key), file.info(out_png)$size / 1024, length(flashes)))
