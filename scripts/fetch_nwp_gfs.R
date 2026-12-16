#!/usr/bin/env Rscript
# Fetch real-time NOAA GFS 0.25-deg hourly subset for South America & Paraguay
# from NOMADS (public domain) and export physical fields plus transparent
# experimental indices to JSON.
#
# Phase-1 physics added on 2026-12-11:
#   * most-unstable CAPE and CIN (180-0 mb layer), not just surface CAPE
#   * 0-6 km bulk shear (10 m -> 500 hPa)
#   * 0 C isotherm height from TMP/HGT at 850/700/500 hPa
#   * PWAT and 700-500 hPa lapse rate
#   * top-layer (0-10 cm) volumetric soil moisture for the raudal antecedent
#     wetness. One f000 request is reused for every lead; JSON null when NOMADS
#     omits the field, and per-cell nulls mark masked/water cells.
#   * directional SALLJ test (v850 < 0, speed >= 12 m/s, 850-700 shear >= 6 m/s)
#
# Phase-2 Corfidi inputs added on 2026-12-11 (per docs/NOWCAST_MOTION.md):
#   * 300 hPa UGRD/VGRD requested from NOMADS (`lev_300_mb=on`)
#   * simple (unweighted) 850-300 hPa mean wind from 850, 700, 500 and 300 hPa
#   * Corfidi (1996, 1998) downshear motion vector, with 850 hPa as the LLJ
#   * documented 850-500 hPa fallback mean, flagged separately and never
#     relabelled as 850-300 hPa
#
# The Corfidi layer is OPTIONAL. It only contributes steering information for
# the Phase-2 nowcast research; `clima-server` ignores the new keys today and
# `compute_hazard_cell` remains the single source of truth for the final hazard
# probabilities. If NOMADS does not return 300 hPa, the 850-300 fields are
# written as empty arrays (`[]`) with `corfidi_available = false`; no value is
# invented.
#
# Usage:
#   Rscript scripts/fetch_nwp_gfs.R [out.json]
#   Rscript scripts/fetch_nwp_gfs.R --selftest     # no network, no files

suppressPackageStartupMessages({
  library(terra)
  library(jsonlite)
})

args <- commandArgs(trailingOnly = TRUE)
out_json <- if (length(args) >= 1) args[1] else "datos/archive/nwp/gfs_live_latest.json"
has_flag <- function(name) name %in% args

# ---------------------------------------------------------------------------
# Small numerical helpers (pure, no network, unit-tested by --selftest)
# ---------------------------------------------------------------------------

clamp01 <- function(x) pmin(1, pmax(0, x))

pick_layer <- function(rr, patterns, default = 0) {
  nms <- names(rr)
  for (p in patterns) {
    idx <- grep(p, nms)
    if (length(idx) > 0) {
      v <- values(rr[[idx[1]]], mat = FALSE)
      v[is.na(v)] <- default
      return(as.numeric(v))
    }
  }
  rep(default, ncell(rr))
}

# Same lookup as pick_layer() but returns NULL when the field is absent and
# keeps NA values instead of substituting a default. Used for optional layers
# (today: 300 hPa) where a zero would silently fabricate a wind.
pick_layer_optional <- function(rr, patterns) {
  nms <- names(rr)
  for (p in patterns) {
    idx <- grep(p, nms)
    if (length(idx) > 0) {
      return(as.numeric(values(rr[[idx[1]]], mat = FALSE)))
    }
  }
  NULL
}

# True when a layer exists and carries at least one finite value. A GRIB
# message with every cell masked is treated as missing.
layer_present <- function(x) {
  !is.null(x) && length(x) > 0 && any(!is.na(x))
}

# Simple arithmetic mean of the supplied wind layers (one element per level).
# This is deliberately an UNWEIGHTED average of the mandatory pressure levels,
# not a mass-weighted (thickness or density weighted) mean. It is the
# documented approximation used for the Corfidi mean wind. NA in any level
# propagates to NA for that cell (missing stays missing; it is never calm).
mean_wind_components <- function(u_layers, v_layers) {
  if (length(u_layers) != length(v_layers) || length(u_layers) < 1) {
    stop("u_layers and v_layers must have the same, non-zero length", call. = FALSE)
  }
  list(
    u = Reduce(`+`, u_layers) / length(u_layers),
    v = Reduce(`+`, v_layers) / length(v_layers)
  )
}

# Meteorological direction TOWARD which a vector points, degrees clockwise
# from north. Calm or non-finite vectors have an undefined direction (NA).
direction_to_uv <- function(u, v) {
  speed <- sqrt(u^2 + v^2)
  d <- (90 - atan2(v, u) * 180 / pi) %% 360
  d[!is.finite(speed) | speed < 1e-9] <- NA_real_
  d
}

# Corfidi (1996, 1998) downshear propagation vector:
#   V_LLJ    = (u850, v850)        low-level inflow, flow-toward
#   V_mean   = (u_mean, v_mean)    850-300 hPa mean wind (simple average)
#   V_prop   = V_mean - V_LLJ      propagation vector
#   V_motion = V_mean + V_prop     advection + propagation
# `corfidi_u`/`corfidi_v` in the JSON are V_motion. NA inputs propagate to NA.
corfidi_motion <- function(u850, v850, u_mean, v_mean) {
  u_prop <- u_mean - u850
  v_prop <- v_mean - v850
  u_motion <- u_mean + u_prop
  v_motion <- v_mean + v_prop
  speed_kmh <- sqrt(u_motion^2 + v_motion^2) * 3.6
  list(
    u_prop = u_prop,
    v_prop = v_prop,
    u = u_motion,
    v = v_motion,
    speed_kmh = speed_kmh,
    dir_to_deg = direction_to_uv(u_motion, v_motion)
  )
}

# Assemble the optional Corfidi block for one frame. When 300 hPa is absent or
# entirely masked, the 850-300 mean and all Corfidi outputs are empty numeric
# vectors (JSON `[]`) and `corfidi_available` is false. The 850-500 mean is
# always computed as an explicitly labelled fallback.
compute_corfidi_fields <- function(u850, v850, u700, v700, u500, v500,
                                   u300 = NULL, v300 = NULL) {
  mean_850_500 <- mean_wind_components(
    list(u850, u700, u500), list(v850, v700, v500)
  )
  has_300 <- layer_present(u300) && layer_present(v300)

  out <- list(
    u_mean_850_500 = round(mean_850_500$u, 1),
    v_mean_850_500 = round(mean_850_500$v, 1),
    corfidi_available = has_300
  )

  if (has_300) {
    mean_850_300 <- mean_wind_components(
      list(u850, u700, u500, u300), list(v850, v700, v500, v300)
    )
    cf <- corfidi_motion(u850, v850, mean_850_300$u, mean_850_300$v)
    out$u_mean_850_300 <- round(mean_850_300$u, 1)
    out$v_mean_850_300 <- round(mean_850_300$v, 1)
    out$corfidi_u <- round(cf$u, 1)
    out$corfidi_v <- round(cf$v, 1)
    out$corfidi_speed_kmh <- round(cf$speed_kmh, 1)
    out$corfidi_dir_to_deg <- round(cf$dir_to_deg, 1)
  } else {
    out$u_mean_850_300 <- numeric(0)
    out$v_mean_850_300 <- numeric(0)
    out$corfidi_u <- numeric(0)
    out$corfidi_v <- numeric(0)
    out$corfidi_speed_kmh <- numeric(0)
    out$corfidi_dir_to_deg <- numeric(0)
  }

  out
}

# Linear interpolation of the 0 C isotherm height (m MSL) from the mandatory
# levels. GFS temperatures are in Celsius and heights in geopotential metres.
freezing_level <- function(t850, t700, t500, h850, h700, h500) {
  fzl <- rep(NA_real_, length(t850))
  i <- is.na(fzl) & t850 > 0 & t700 <= 0
  fzl[i] <- h850[i] + (t850[i] / (t850[i] - t700[i])) * (h700[i] - h850[i])
  i <- is.na(fzl) & t700 > 0 & t500 <= 0
  fzl[i] <- h700[i] + (t700[i] / (t700[i] - t500[i])) * (h500[i] - h700[i])
  i <- is.na(fzl) & t500 > 0
  fzl[i] <- h500[i] + (t500[i] / 6.5) * 1000
  i <- is.na(fzl)
  fzl[i] <- h850[i]
  pmin(6000, pmax(1000, fzl))
}

# NOMADS intermittently drops PWAT from multi-variable requests. This
# approximate profile integration (Bolton saturation vapour pressure) keeps
# the physical field available and is flagged by the `pwat_estimated` key.
estimate_pwat <- function(psfc_hpa, t2, rh2, t850, rh850, t700, rh700, t500, rh500) {
  es <- function(t) 6.112 * exp(17.67 * t / (t + 243.5))
  q <- function(t, rh, p) {
    e <- pmax(0, rh / 100 * es(t))
    0.622 * e / pmax(1, p - 0.378 * e)
  }
  q2 <- q(t2, rh2, psfc_hpa)
  q850 <- q(t850, rh850, 850)
  q700 <- q(t700, rh700, 700)
  q500 <- q(t500, rh500, 500)
  p_sfc <- pmax(850, psfc_hpa)
  n <- length(q2)
  dp <- cbind(p_sfc - 850, rep(150, n), rep(200, n), rep(200, n)) * 100 # Pa
  q_mid <- cbind(q2, (q850 + q700) / 2, (q700 + q500) / 2, q500)
  pmin(100, pmax(0, rowSums(q_mid * dp) / 9.81))
}

extract_frame <- function(r, tmpl, soilw_vec = NULL) {
  # Use cubic resampling on the high-resolution national grid (~6 km) to preserve
  # convective peak gradients instead of smoothing them with bilinear averaging.
  rs_method <- if (ncell(tmpl) > 20000) "cubic" else "bilinear"
  rr <- resample(r, tmpl, method = rs_method)
  prate <- pmax(0, pick_layer(rr, c("^PRATE")))
  mucape <- pmax(0, pick_layer(rr, c("^CAPE_.*SPDL", "^CAPE")))
  cin <- abs(pick_layer(rr, c("^CIN_.*SPDL", "^CIN")))
  gust_ms <- pmax(0, pick_layer(rr, c("^GUST")))
  prmsl_pa <- pick_layer(rr, c("^PRMSL"))
  u10 <- pick_layer(rr, c("^UGRD_10"))
  v10 <- pick_layer(rr, c("^VGRD_10"))
  u500 <- pick_layer(rr, c("^UGRD_50000"))
  v500 <- pick_layer(rr, c("^VGRD_50000"))
  u700 <- pick_layer(rr, c("^UGRD_70000"))
  v700 <- pick_layer(rr, c("^VGRD_70000"))
  u850 <- pick_layer(rr, c("^UGRD_85000"))
  v850 <- pick_layer(rr, c("^VGRD_85000"))
  # Optional 300 hPa winds, required for the true 850-300 hPa Corfidi mean.
  u300 <- pick_layer_optional(rr, c("^UGRD_30000"))
  v300 <- pick_layer_optional(rr, c("^VGRD_30000"))
  t850 <- pick_layer(rr, c("^TMP_85000"))
  t700 <- pick_layer(rr, c("^TMP_70000"))
  t500 <- pick_layer(rr, c("^TMP_50000"))
  h850 <- pick_layer(rr, c("^HGT_85000"))
  h700 <- pick_layer(rr, c("^HGT_70000"))
  h500 <- pick_layer(rr, c("^HGT_50000"))
  t2 <- pick_layer(rr, c("^TMP_2-HTGL"))
  rh2 <- pick_layer(rr, c("^RH_2-HTGL"), default = 70)
  rh850 <- pick_layer(rr, c("^RH_85000"), default = 70)
  rh700 <- pick_layer(rr, c("^RH_70000"), default = 50)
  rh500 <- pick_layer(rr, c("^RH_50000"), default = 40)
  pwat <- pick_layer(rr, c("^PWAT"))
  pwat_estimated <- FALSE
  if (max(pwat, na.rm = TRUE) <= 0.1) {
    pwat <- estimate_pwat(prmsl_pa / 100, t2, rh2, t850, rh850, t700, rh700, t500, rh500)
    pwat_estimated <- TRUE
  }
  # Top-layer volumetric soil moisture (m3/m3) for the raudal antecedent
  # wetness. The f000 state is passed in for every lead; if that request failed
  # the field is JSON null and the server falls back to the dry-soil floor
  # instead of inventing saturation.
  soilw <- soilw_vec
  if (is.null(soilw)) {
    soilw <- pick_layer_optional(rr, c("^SOILW_0-0.1"))
    if (!layer_present(soilw)) soilw <- NULL
  }

  rain_mmh <- round(pmax(0, prate * 3600), 1)
  gust_kmh <- round(pmax(0, gust_ms * 3.6), 1)
  qnh_hpa <- round(ifelse(prmsl_pa > 80000, prmsl_pa / 100, 1013), 1)

  # 0-6 km bulk shear: 10 m wind -> 500 hPa wind (standard approximation).
  shear_ms <- sqrt((u500 - u10)^2 + (v500 - v10)^2)
  fzl_m <- freezing_level(t850, t700, t500, h850, h700, h500)
  lapse_700_500 <- (t700 - t500) / pmax(0.1, (h500 - h700) / 1000)
  lapse_term <- clamp01((lapse_700_500 - 4.0) / 5.0)

  # Directional SALLJ: northerly flow (v < 0), >= 12 m/s at 850 hPa and a
  # 850-700 hPa speed maximum of at least 6 m/s.
  speed850 <- sqrt(u850^2 + v850^2)
  speed700 <- sqrt(u700^2 + v700^2)
  sallj_flag <- (v850 < 0) & (speed850 >= 12) & ((speed850 - speed700) >= 6)
  sallj_kmh <- ifelse(sallj_flag, speed850 * 3.6, 0)

  cape_term <- clamp01(mucape / 2500)
  cin_penalty <- 1 - 0.60 * clamp01(cin / 200)
  cape_eff <- cape_term * cin_penalty
  shear_term <- clamp01(shear_ms / 20)
  rain_term <- clamp01(rain_mmh / 15)
  fzl_factor <- pmax(0.1, pmin(1, (4800 - fzl_m) / 1800))

  rain_idx <- as.integer(round(clamp01(rain_mmh / 15.0) * 100))
  wind_idx <- as.integer(round(clamp01((gust_kmh - 20.0) / 70.0) * 100))
  storm_idx <- as.integer(round(clamp01(0.55 * cape_eff + 0.25 * shear_term + 0.20 * rain_term) * 100))
  # Transparent SHIP-like proxy: CAPE * deep shear * 700-500 lapse rate *
  # freezing-level factor. It is explicitly not the operational SHIP.
  hail_idx <- as.integer(round(clamp01(cape_eff * shear_term * lapse_term * fzl_factor * 1.4) * 100))
  pwat_term <- clamp01((pwat - 20) / 40)
  flood_idx <- as.integer(round(clamp01((rain_mmh / 25.0) * (0.5 + 0.5 * pwat_term)) * 100))

  frame <- list(
    rain = rain_idx,
    storm = storm_idx,
    wind_gust = wind_idx,
    hail_proxy = hail_idx,
    flash_flood = flood_idx,
    rain_mmh = rain_mmh,
    gust_kmh = gust_kmh,
    sallj_kmh = round(sallj_kmh, 1),
    sallj_flag = as.integer(sallj_flag),
    qnh_hpa = qnh_hpa,
    cape_jkg = as.integer(round(mucape)),
    cin_jkg = as.integer(round(cin)),
    shear_0_6km_ms = round(shear_ms, 1),
    freezing_level_m = round(fzl_m, 0),
    lapse_700_500_c_km = round(lapse_700_500, 1),
    pwat_mm = round(pwat, 1),
    pwat_estimated = pwat_estimated,
    soil_moisture_0_10cm = if (is.null(soilw)) NULL else round(soilw, 3),
    polygons = list()
  )

  # Optional Phase-2 Corfidi block; keys are appended after the Phase-1 fields
  # and are ignored by clima-server until it opts in.
  c(frame, compute_corfidi_fields(
    u850, v850, u700, v700, u500, v500, u300, v300
  ))
}

# ---------------------------------------------------------------------------
# NOMADS access
# ---------------------------------------------------------------------------

build_nomads_url <- function(ymd, hh, fhr) {
  sprintf(
    paste0(
      "https://nomads.ncep.noaa.gov/cgi-bin/filter_gfs_0p25_1hr.pl?",
      "dir=%%2Fgfs.%s%%2F%s%%2Fatmos&file=gfs.t%sz.pgrb2.0p25.f%03d",
      "&var_PRATE=on&var_CAPE=on&var_CIN=on&var_GUST=on&var_PRMSL=on",
      "&var_UGRD=on&var_VGRD=on&var_TMP=on&var_RH=on&var_HGT=on&var_PWAT=on",
      "&lev_surface=on&lev_mean_sea_level=on&lev_10_m_above_ground=on",
      "&lev_2_m_above_ground=on",
      "&lev_850_mb=on&lev_700_mb=on&lev_500_mb=on&lev_300_mb=on",
      "&lev_180-0_mb_above_ground=on",
      "&lev_entire_atmosphere=%%5C%%28considered_as_a_single_layer%%5C%%29=on",
      "&subregion=&toplat=13&leftlon=-82&rightlon=-34&bottomlat=-56"
    ),
    ymd, hh, hh, fhr
  )
}

# NOMADS occasionally drops PWAT when several variables share the "entire
# atmosphere" level in one request. A tiny second request is cheap and makes
# the field deterministic across cycles.
build_pwat_url <- function(ymd, hh, fhr) {
  sprintf(
    paste0(
      "https://nomads.ncep.noaa.gov/cgi-bin/filter_gfs_0p25_1hr.pl?",
      "dir=%%2Fgfs.%s%%2F%s%%2Fatmos&file=gfs.t%sz.pgrb2.0p25.f%03d",
      "&var_PWAT=on",
      "&lev_entire_atmosphere=%%5C%%28considered_as_a_single_layer%%5C%%29=on",
      "&subregion=&toplat=13&leftlon=-82&rightlon=-34&bottomlat=-56"
    ),
    ymd, hh, hh, fhr
  )
}

# Soil moisture is a slow state, so one f000 request is reused as the
# antecedent condition for every lead. Keeping it out of the main multi-field
# request avoids making each hourly download heavier and more failure-prone.
build_soilw_url <- function(ymd, hh, fhr = 0L) {
  sprintf(
    paste0(
      "https://nomads.ncep.noaa.gov/cgi-bin/filter_gfs_0p25_1hr.pl?",
      "dir=%%2Fgfs.%s%%2F%s%%2Fatmos&file=gfs.t%sz.pgrb2.0p25.f%03d",
      "&var_SOILW=on",
      "&lev_0-0.1_m_below_ground=on&lev_0.1-0.4_m_below_ground=on",
      "&lev_0.4-1_m_below_ground=on&lev_1-2_m_below_ground=on",
      "&subregion=&toplat=13&leftlon=-82&rightlon=-34&bottomlat=-56"
    ),
    ymd, hh, hh, fhr
  )
}

# `download.file()` and `system2()` normalise percent-encoded parentheses
# differently across R builds; a curl config file sends the NOMADS URL verbatim.
fetch_url <- function(url, dest) {
  # A curl config file avoids shell interpretation of `&` in the NOMADS
  # query string and keeps percent-encoded parentheses intact.
  cfg <- tempfile(fileext = ".curlrc")
  writeLines(
    c(
      sprintf('url = "%s"', url),
      sprintf('output = "%s"', dest),
      "silent",
      "show-error",
      "fail",
      "location",
      "max-time = 120",
      "retry = 3",
      "retry-delay = 2",
      "retry-max-time = 300"
    ),
    cfg
  )
  status <- system(
    paste("curl --config", shQuote(cfg)),
    ignore.stdout = TRUE,
    ignore.stderr = TRUE
  )
  unlink(cfg)
  identical(status, 0L) && file.exists(dest) && file.info(dest)$size > 1000
}

# ---------------------------------------------------------------------------
# Self-test (pure numerics; no network, no disk writes)
# ---------------------------------------------------------------------------

run_selftest <- function() {
  # 1. Simple mean of the four levels: (10+8+6+4)/4 = 7, (0+2+4+6)/4 = 3.
  m <- mean_wind_components(list(10, 8, 6, 4), list(0, 2, 4, 6))
  stopifnot(abs(m$u - 7) < 1e-12, abs(m$v - 3) < 1e-12)

  # Missing at any level propagates to NA (never imputed as calm).
  m_na <- mean_wind_components(list(10, 8), list(0, NA_real_))
  stopifnot(is.na(m_na$v), m_na$u == 9)

  # 2. Corfidi with all four levels. LLJ = (0, -15), mean = (4.5, -3.75),
  #    so V_prop = (4.5, 11.25) and V_motion = (9, 7.5). Bearing is NE.
  #    Outputs are rounded to one decimal, so compare the rounded values
  #    (R's round() is banker's rounding: -3.75 -> -3.8, 14/3 -> 4.7).
  f <- compute_corfidi_fields(0, -15, 8, 0, 6, 0, 4, 0)
  stopifnot(
    isTRUE(f$corfidi_available),
    abs(f$u_mean_850_300 - 4.5) < 1e-12,
    abs(f$v_mean_850_300 - (-3.8)) < 1e-12,
    abs(f$u_mean_850_500 - 4.7) < 1e-12,
    abs(f$v_mean_850_500 - (-5)) < 1e-12,
    abs(f$corfidi_u - 9) < 1e-12,
    abs(f$corfidi_v - 7.5) < 1e-12,
    abs(f$corfidi_speed_kmh - round(sqrt(9^2 + 7.5^2) * 3.6, 1)) < 1e-9,
    abs(f$corfidi_dir_to_deg - round((90 - atan2(7.5, 9) * 180 / pi) %% 360, 1)) < 1e-9,
    f$corfidi_dir_to_deg > 0, f$corfidi_dir_to_deg < 90
  )

  # The 850-500 fallback must differ from the 850-300 mean when 300 hPa winds
  # differ, so a relabelled fallback cannot pass unnoticed.
  stopifnot(abs(f$u_mean_850_300 - f$u_mean_850_500) > 0.1)

  # 3. Missing 300 hPa: empty arrays, flag false, fallback still populated.
  g <- compute_corfidi_fields(0, -15, 8, 0, 6, 0)
  stopifnot(
    identical(g$corfidi_available, FALSE),
    length(g$u_mean_850_300) == 0L,
    length(g$v_mean_850_300) == 0L,
    length(g$corfidi_u) == 0L,
    length(g$corfidi_v) == 0L,
    length(g$corfidi_speed_kmh) == 0L,
    length(g$corfidi_dir_to_deg) == 0L,
    length(g$u_mean_850_500) == 1L
  )

  # An all-masked 300 hPa layer is treated as missing, not as zero wind.
  h <- compute_corfidi_fields(0, -15, 8, 0, 6, 0, NA_real_, NA_real_)
  stopifnot(identical(h$corfidi_available, FALSE),
            length(h$corfidi_u) == 0L)

  # 4. Rounding to one decimal on the emitted fields.
  for (nm in c("u_mean_850_300", "v_mean_850_300", "u_mean_850_500",
               "v_mean_850_500", "corfidi_u", "corfidi_v",
               "corfidi_speed_kmh", "corfidi_dir_to_deg")) {
    v <- f[[nm]]
    stopifnot(all(abs(v * 10 - round(v * 10)) < 1e-9))
  }

  # 5. Calm mean wind: zero motion, zero speed, undefined direction.
  z <- compute_corfidi_fields(0, 0, 0, 0, 0, 0, 0, 0)
  stopifnot(
    z$corfidi_u == 0, z$corfidi_v == 0, z$corfidi_speed_kmh == 0,
    is.na(z$corfidi_dir_to_deg)
  )

  # 6. Pure northerly inflow with no mean flow -> motion due north (0 deg).
  n <- compute_corfidi_fields(0, -15, 0, 5, 0, 5, 0, 5)
  stopifnot(
    abs(n$u_mean_850_300) < 1e-12,
    abs(n$v_mean_850_300) < 1e-12,
    abs(n$corfidi_u) < 1e-12,
    abs(n$corfidi_v - 15) < 1e-12,
    abs(n$corfidi_dir_to_deg) < 1e-12
  )

  # 7. NA inputs propagate: no fabricated direction, no zero substitution.
  a <- compute_corfidi_fields(NA_real_, NA_real_, 8, 0, 6, 0, 4, 0)
  stopifnot(is.na(a$corfidi_u), is.na(a$corfidi_speed_kmh),
            is.na(a$corfidi_dir_to_deg))

  # 8. The separate soil-moisture request keeps all four GFS layers and asks
  # for f000, which is the antecedent state reused across leads.
  su <- build_soilw_url("20261212", "00", 0)
  stopifnot(
    grepl("var_SOILW=on", su, fixed = TRUE),
    grepl("lev_0-0.1_m_below_ground=on", su, fixed = TRUE),
    grepl("lev_0.4-1_m_below_ground=on", su, fixed = TRUE),
    grepl("f000", su, fixed = TRUE)
  )

  cat("fetch_nwp_gfs selftest: OK\n")
}

# ---------------------------------------------------------------------------
# Main pipeline
# ---------------------------------------------------------------------------

main <- function() {
  dir.create(dirname(out_json), recursive = TRUE, showWarnings = FALSE)

  hours_env <- trimws(Sys.getenv("GFS_HOURS", ""))
  hours <- if (nzchar(hours_env)) {
    parsed <- as.integer(strsplit(hours_env, ",")[[1]])
    sort(unique(parsed[is.finite(parsed) & parsed >= 0L]))
  } else {
    0:30
  }
  sa_ext <- ext(-82, -34, -56, 13)
  py_ext <- ext(-63.5, -53.5, -28.5, -19.0)

  tmpl_sa <- rast(nrows = 138, ncols = 96, ext = sa_ext, crs = "EPSG:4326")
  tmpl_py <- rast(nrows = 165, ncols = 165, ext = py_ext, crs = "EPSG:4326")

  # Find latest available GFS cycle (try current and recent 6h cycles).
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

  chosen <- NULL
  tmp_grib <- tempfile(fileext = ".grib2")
  for (cy in cycles) {
    # Probe the longest requested lead, not f001: a cycle can publish f001
    # while f012/f024 are still missing, which used to abort mid-run.
    u <- build_nomads_url(cy$ymd, cy$hh, max(hours))
    if (fetch_url(u, tmp_grib)) {
      chosen <- cy
      break
    }
    Sys.sleep(1)
  }

  if (is.null(chosen)) {
    stop("No available GFS 0.25 cycle found on NOMADS")
  }

  # One f000 soil-moisture request, reused as the antecedent state for every
  # lead. A failure leaves the field null; it never aborts the GFS run.
  soilw_sa <- NULL
  soilw_py <- NULL
  tmp_soilw <- tempfile(fileext = ".grib2")
  if (fetch_url(build_soilw_url(chosen$ymd, chosen$hh, 0), tmp_soilw)) {
    rs <- tryCatch(rast(tmp_soilw), error = function(e) NULL)
    if (!is.null(rs)) {
      idx <- grep("^SOILW_0-0.1", names(rs))
      if (length(idx)) {
        layer <- rs[[idx[1]]]
        soilw_sa <- values(resample(layer, tmpl_sa, method = "bilinear"), mat = FALSE)
        soilw_py <- values(resample(layer, tmpl_py, method = "bilinear"), mat = FALSE)
        if (!any(is.finite(soilw_sa))) soilw_sa <- NULL
        if (!any(is.finite(soilw_py))) soilw_py <- NULL
      }
    }
  }
  unlink(tmp_soilw)

  frames_sa <- list()
  frames_py <- list()

  for (h in hours) {
    u <- build_nomads_url(chosen$ymd, chosen$hh, h)
    if (!fetch_url(u, tmp_grib)) {
      stop(sprintf("Failed to fetch GFS f%03d", h))
    }
    r <- rast(tmp_grib)

    if (length(grep("^PWAT", names(r))) == 0) {
      tmp_pwat <- tempfile(fileext = ".grib2")
      if (fetch_url(build_pwat_url(chosen$ymd, chosen$hh, h), tmp_pwat)) {
        r <- c(r, rast(tmp_pwat))
      }
      unlink(tmp_pwat)
    }

    frames_sa[[as.character(h)]] <- extract_frame(r, tmpl_sa, soilw_sa)
    frames_py[[as.character(h)]] <- extract_frame(r, tmpl_py, soilw_py)
    Sys.sleep(1)
  }

  payload <- list(
    source = "NOAA GFS 0.25 deg (NOMADS public domain)",
    cycle_utc = chosen$iso,
    fetched_utc = format(Sys.time(), "%Y-%m-%dT%H:%M:%SZ", tz = "UTC"),
    grid = list(bbox = c(-82, -56, -34, 13), nx = 96L, ny = 138L),
    py_grid = list(bbox = c(-63.5, -28.5, -53.5, -19.0), nx = 165L, ny = 165L),
    frames = frames_sa,
    py_frames = frames_py
  )

  tmp_json <- paste0(out_json, ".tmp")
  write_json(payload, tmp_json, auto_unbox = TRUE, digits = 4, na = "null")
  file.rename(tmp_json, out_json)
  cat(sprintf("GFS %s (%s) written to %s\n", chosen$iso, paste(hours, collapse = ","), out_json))
}

# `source()` this file to reuse `extract_frame()` without launching a NOMADS
# download. `Rscript scripts/fetch_nwp_gfs.R` still runs normally.
if (sys.nframe() == 0) {
  if (has_flag("--selftest")) {
    run_selftest()
  } else {
    main()
  }
}
