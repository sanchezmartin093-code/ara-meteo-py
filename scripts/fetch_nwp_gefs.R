#!/usr/bin/env Rscript
# NOAA GEFS 0.25-deg selected-field ensemble probabilities for Ára Alert.
#
# Public domain (NOAA). Downloads the control + perturbed members from NOMADS,
# computes the ensemble fractions required by `compute_hazard_cell` (including
# P(rain >= 30 mm/h) for the raudal intensity bonus), and writes the same JSON
# schema as `fetch_nwp_gfs.R` (only the optional fields differ).
#
# Default: 31 members (gec00 + gep01..gep30) and forecast hours 0/3/6/12/18/24.
# Override with GEFS_MEMBERS (e.g. 11 for a quick test) and GEFS_HOURS.

suppressPackageStartupMessages({
  library(terra)
  library(jsonlite)
})

args <- commandArgs(trailingOnly = TRUE)
out_json <- if (length(args) >= 1) args[1] else "datos/archive/nwp/gefs_live_latest.json"
dir.create(dirname(out_json), recursive = TRUE, showWarnings = FALSE)

hours <- as.integer(strsplit(Sys.getenv("GEFS_HOURS", "0,3,6,9,12,15,18,21,24,27,30"), ",")[[1]])
hours <- sort(unique(hours[is.finite(hours)]))
n_members <- as.integer(Sys.getenv("GEFS_MEMBERS", "31"))
n_members <- max(2L, min(31L, n_members))
members <- c("gec00", sprintf("gep%02d", seq_len(n_members - 1L)))

sa_ext <- ext(-82, -34, -56, 13)
py_ext <- ext(-63.5, -53.5, -28.5, -19.0)
tmpl_sa <- rast(nrows = 138, ncols = 96, ext = sa_ext, crs = "EPSG:4326")
tmpl_py <- rast(nrows = 165, ncols = 165, ext = py_ext, crs = "EPSG:4326")

fetch_url <- function(url, dest) {
  cfg <- tempfile(fileext = ".curlrc")
  writeLines(
    c(
      sprintf('url = "%s"', url),
      sprintf('output = "%s"', dest),
      "silent", "show-error", "fail", "location", "max-time = 120",
      "retry = 2", "retry-delay = 2"
    ),
    cfg
  )
  status <- system(paste("curl --config", shQuote(cfg)),
                   ignore.stdout = TRUE, ignore.stderr = TRUE)
  unlink(cfg)
  identical(status, 0L) && file.exists(dest) && file.info(dest)$size > 1000
}

now_utc <- as.POSIXct(Sys.time(), tz = "UTC")
cand_times <- now_utc - c(0, 3, 6, 9, 12, 18) * 3600
cycles <- unique(lapply(cand_times, function(t) {
  h6 <- floor(as.numeric(format(t, "%H")) / 6) * 6
  list(ymd = format(t, "%Y%m%d"), hh = sprintf("%02d", h6),
       iso = sprintf("%sT%02d:00:00Z", format(t, "%Y-%m-%d"), h6))
}))

build_url <- function(cy, member, fhr) {
  sprintf(
    paste0(
      "https://nomads.ncep.noaa.gov/cgi-bin/filter_gefs_atmos_0p25s.pl?",
      "dir=%%2Fgefs.%s%%2F%s%%2Fatmos%%2Fpgrb2sp25",
      "&file=%s.t%sz.pgrb2s.0p25.f%03d",
      "&var_APCP=on&var_GUST=on&var_CAPE=on&var_CIN=on",
      "&lev_surface=on",
      "&subregion=&toplat=13&leftlon=-82&rightlon=-34&bottomlat=-56"
    ),
    cy$ymd, cy$hh, member, cy$hh, fhr
  )
}

chosen <- NULL
tmp <- tempfile(fileext = ".grib2")
for (cy in cycles) {
  if (fetch_url(build_url(cy, members[1], 3), tmp)) {
    chosen <- cy
    break
  }
  Sys.sleep(1)
}
if (is.null(chosen)) stop("No available GEFS cycle found on NOMADS")

pick_layer <- function(rr, pattern, default = 0) {
  idx <- grep(pattern, names(rr))
  if (!length(idx)) return(rep(default, ncell(rr)))
  v <- values(rr[[idx[1]]], mat = FALSE)
  v[is.na(v)] <- default
  as.numeric(v)
}

# GEFS APCP accumulations are grouped in 6 h blocks: f003 = 0-3 h,
# f006 = 0-6 h, f009 = 6-9 h, f012 = 6-12 h, ... . A 6 h window can be
# differenced against the preceding 3 h window only when both start at the
# same time; a 3 h window at the start of a new block must be used directly.
# Subtracting the previous 6 h block (what the old code did) made every
# 6-9, 12-15, 18-21, 24-27 h interval negative and clamped it to zero.
last3h_rain <- function(apcp, h, dur_h, prev_apcp = NULL, prev_h = NA_real_,
                        prev_dur = NA_real_) {
  if (is.null(apcp) || h <= 0 || !is.finite(dur_h) || dur_h <= 0) {
    return(rep(0, if (is.null(apcp)) 0L else length(apcp)))
  }
  if (dur_h <= 3) return(pmax(0, apcp) / dur_h)
  same_start <- is.finite(prev_h) && abs(prev_h - (h - 3)) < 1e-9 &&
    is.finite(prev_dur) && abs((prev_h - prev_dur) - (h - dur_h)) < 1e-9 &&
    !is.null(prev_apcp)
  if (same_start) return(pmax(0, apcp - prev_apcp) / 3)
  # Custom non-contiguous GEFS_HOURS: never invent a split, use the mean rate.
  pmax(0, apcp) / dur_h
}

# Accumulators (SA and Paraguay grids).
acc <- function(n) list(
  n = 0L,
  rain1 = rep(0, n), rain15 = rep(0, n), rain30 = rep(0, n),
  gust70 = rep(0, n), gust90 = rep(0, n), gust110 = rep(0, n),
  cape = rep(0, n), cin = rep(0, n), rain_rate = rep(0, n), gust = rep(0, n)
)
n_sa <- ncell(tmpl_sa); n_py <- ncell(tmpl_py)
a_sa <- setNames(lapply(hours, function(h) acc(n_sa)), as.character(hours))
a_py <- setNames(lapply(hours, function(h) acc(n_py)), as.character(hours))

for (m in members) {
  prev_apcp_sa <- NULL; prev_apcp_py <- NULL
  prev_h <- NA_real_; prev_dur <- NA_real_
  for (h in hours) {
    u <- build_url(chosen, m, h)
    if (!fetch_url(u, tmp)) {
      warning(sprintf("GEFS member %s f%03d failed", m, h))
      next
    }
    r <- rast(tmp)
    apcp_name <- grep("^APCP", names(r), value = TRUE)
    apcp_dur <- if (length(apcp_name)) {
      suppressWarnings(as.numeric(sub("^APCP0*([0-9]+).*", "\\1", apcp_name[[1]])))
    } else {
      NA_real_
    }
    rsa <- resample(r, tmpl_sa, method = "bilinear")
    rpy <- resample(r, tmpl_py, method = "cubic")

    apcp_sa <- pick_layer(rsa, "^APCP"); apcp_py <- pick_layer(rpy, "^APCP")
    rate_sa <- last3h_rain(apcp_sa, h, apcp_dur, prev_apcp_sa, prev_h, prev_dur)
    rate_py <- last3h_rain(apcp_py, h, apcp_dur, prev_apcp_py, prev_h, prev_dur)
    prev_apcp_sa <- apcp_sa; prev_apcp_py <- apcp_py
    prev_h <- h; prev_dur <- apcp_dur

    gust_sa <- pmax(0, pick_layer(rsa, "^GUST") * 3.6)
    gust_py <- pmax(0, pick_layer(rpy, "^GUST") * 3.6)
    cape_sa <- pmax(0, pick_layer(rsa, "^CAPE"))
    cape_py <- pmax(0, pick_layer(rpy, "^CAPE"))
    cin_sa <- abs(pick_layer(rsa, "^CIN"))
    cin_py <- abs(pick_layer(rpy, "^CIN"))

    key <- as.character(h)
    sa <- a_sa[[key]]; py <- a_py[[key]]
    sa$n <- sa$n + 1L; py$n <- py$n + 1L
    sa$rain1 <- sa$rain1 + (rate_sa >= 1)
    sa$rain15 <- sa$rain15 + (rate_sa >= 15)
    sa$rain30 <- sa$rain30 + (rate_sa >= 30)
    sa$gust70 <- sa$gust70 + (gust_sa >= 70)
    sa$gust90 <- sa$gust90 + (gust_sa >= 90)
    sa$gust110 <- sa$gust110 + (gust_sa >= 110)
    sa$cape <- sa$cape + cape_sa
    sa$cin <- sa$cin + cin_sa
    sa$rain_rate <- sa$rain_rate + rate_sa
    sa$gust <- sa$gust + gust_sa

    py$rain1 <- py$rain1 + (rate_py >= 1)
    py$rain15 <- py$rain15 + (rate_py >= 15)
    py$rain30 <- py$rain30 + (rate_py >= 30)
    py$gust70 <- py$gust70 + (gust_py >= 70)
    py$gust90 <- py$gust90 + (gust_py >= 90)
    py$gust110 <- py$gust110 + (gust_py >= 110)
    py$cape <- py$cape + cape_py
    py$cin <- py$cin + cin_py
    py$rain_rate <- py$rain_rate + rate_py
    py$gust <- py$gust + gust_py
    a_sa[[key]] <- sa; a_py[[key]] <- py
    Sys.sleep(0.2)
  }
}

if (any(vapply(a_sa, function(a) a$n < 2, logical(1)))) {
  stop("Not enough GEFS members downloaded for some forecast hours")
}

norm <- function(a, field, n) round(a[[field]] / max(1, a$n), 4)
make_frame <- function(a, n) {
  list(
    rain = as.integer(round(pmin(1, pmax(0, norm(a, "rain_rate", n) / 15)) * 100)),
    storm = rep(0L, n),
    wind_gust = as.integer(round(pmin(1, pmax(0, (norm(a, "gust", n) - 20) / 70)) * 100)),
    hail_proxy = rep(0L, n),
    flash_flood = rep(0L, n),
    rain_mmh = round(norm(a, "rain_rate", n), 1),
    gust_kmh = round(norm(a, "gust", n), 1),
    cape_jkg = as.integer(round(norm(a, "cape", n))),
    cin_jkg = as.integer(round(norm(a, "cin", n))),
    ens_rain_1mm = norm(a, "rain1", n),
    ens_rain_15mm = norm(a, "rain15", n),
    ens_rain_30mm = norm(a, "rain30", n),
    ens_gust_70kmh = norm(a, "gust70", n),
    ens_gust_90kmh = norm(a, "gust90", n),
    ens_gust_110kmh = norm(a, "gust110", n),
    polygons = list()
  )
}

frames_sa <- list(); frames_py <- list()
for (h in hours) {
  key <- as.character(h)
  frames_sa[[key]] <- make_frame(a_sa[[key]], n_sa)
  frames_py[[key]] <- make_frame(a_py[[key]], n_py)
}

member_hours <- sum(vapply(a_sa, function(a) a$n, integer(1)))
payload <- list(
  source = sprintf("NOAA GEFS 0.25 deg %d-member (NOMADS public domain)", length(members)),
  cycle_utc = chosen$iso,
  fetched_utc = format(Sys.time(), "%Y-%m-%dT%H:%M:%SZ", tz = "UTC"),
  members = length(members),
  member_hours = member_hours,
  grid = list(bbox = c(-82, -56, -34, 13), nx = 96L, ny = 138L),
  py_grid = list(bbox = c(-63.5, -28.5, -53.5, -19.0), nx = 165L, ny = 165L),
  frames = frames_sa,
  py_frames = frames_py
)

tmp_json <- paste0(out_json, ".tmp")
write_json(payload, tmp_json, auto_unbox = TRUE, digits = 4, na = "null")
file.rename(tmp_json, out_json)
cat(sprintf("GEFS %s (%d member-hours, %d members) written to %s\n",
            chosen$iso, member_hours, length(members), out_json))
