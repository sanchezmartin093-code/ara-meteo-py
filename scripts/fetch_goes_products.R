#!/usr/bin/env Rscript
# fetch_goes_products.R -- quantitative GOES-19 ABI/GLM ingestion for Ara Alert.
#
# Purpose
#   Download the latest available GOES-19 ABI L2 CMIPF full-disk frames for
#   bands C08 (6.2 um), C13 (10.3 um) and C15 (12.3 um), regrid them to a
#   Paraguay window, and derive the cloud-top diagnostics used by the
#   nowcasting rule engine:
#
#     * brightness temperature (BT) at 10.3 um (C13), in degrees Celsius;
#     * split-window / water-vapour differences BTD(C08-C13) and BTD(C13-C15);
#     * cloud-top cooling rate dBT/dt from the previous archived C13 grid,
#       computed on the stable ABI fixed grid before parallax displacement;
#     * cloud-top parallax correction using the GOES-R PUG geostationary
#       geometry (lon_0 = -75.2 deg, orbital radius H = 42 164 160 m,
#       perspective height 35 786 023 m above the GRS80 ellipsoid);
#     * GLM-L2-LCFA flash locations for the last ~2 minutes, a per-cell flash
#       density proxy gridded onto the Paraguay window, and an explicit
#       availability record for the gridded GLM products FED, MFA and TOE.
#
# Outputs
#   * goes19_products_latest.json -- human-readable summary (statistics, paths,
#     band/GLM diagnostics), schema schemas/goes_products.schema.json.
#   * goes19_numeric_latest.json -- compact flat numeric grid (5 arrays of
#     nx*ny entries, row-major north->south, west->east) for machine
#     consumption by the Rust server. Arrays are NOT duplicated in the
#     summary; the summary keeps statistics only.
#
# Data contract and caveats
#   * This script writes only to --out-dir (default datos/archive/goes) and
#     --products-dir (default datos/outputs/goes_products). It never writes to
#     datos/raw/ or auditoria/fase0_linea_base/.
#   * BT is the ABI calibrated brightness temperature. Pixels with DQF >= 2
#     (bad), DQF < 0 (fill) or missing DQF are masked. DQF 1 (conditionally
#     usable) is retained and counted in the output metadata.
#   * Parallax heights are a deliberately crude operational approximation:
#     12 km for BT < -52 C, 8 km for -52 C <= BT < -35 C, and no displacement
#     for warmer pixels. The geometric correction is the ellipsoid-ray
#     intersection from the GOES-R Product User Guide, adapted from
#     scripts/analyze_goes.R. It is not a retrieved cloud-top height and must
#     not be interpreted as one.
#   * GLM-L2-LCFA contains event/group/flash records, not the gridded FED
#     (flash_extent_density), MFA (minimum_flash_area) or TOE
#     (total_optical_energy) fields. If those variables are absent the script
#     returns JSON null and documents the absence; it never synthesises them.
#   * glm_flash_density is a point-count proxy: flash centroids are counted per
#     cell of the fixed Paraguay grid and rescaled to flashes per 10 minutes per
#     cell. It is NOT FED, MFA or TOE and does not measure flash extent. When
#     the records cannot be read, the observation window is unusable, or no
#     flash centroid falls inside the domain, the field is JSON null; it is
#     never filled with invented values.
#   * A missing band or a missing GLM product degrades the output; it does not
#     abort the whole ingestion. A JSON file is still written.
#
# Usage
#   Rscript scripts/fetch_goes_products.R
#   Rscript scripts/fetch_goes_products.R --out-dir /tmp/goes --products-dir /tmp/goes/products
#   Rscript scripts/fetch_goes_products.R --selftest
#
# Exit codes
#   0  at least the C13 reference frame was processed (possibly partial)
#   2  no usable ABI frame was available; a JSON diagnostic was still written
#   1  invalid command line or unexpected fatal error
#
# Public-domain data: NOAA GOES-19 (s3://noaa-goes19). Not an official DMH/DINAC
# product. See AGENTS.md and docs/SAP.md.

suppressPackageStartupMessages({
  library(terra)
  library(jsonlite)
})

S3_BASE <- "https://noaa-goes19.s3.amazonaws.com"
GOES_LON0 <- -75.2
# Perspective point height above the GRS80 ellipsoid. The orbital radius used
# by the PUG equations is H = GOES_HEIGHT_M + GRS80_A = 42 164 160 m.
GOES_HEIGHT_M <- 35786023
GRS80_A <- 6378137
GRS80_B <- 6356752.31414
GEOS_CRS <- paste0(
  "+proj=geos +lon_0=", GOES_LON0, " +h=", GOES_HEIGHT_M,
  " +x_0=0 +y_0=0 +ellps=GRS80 +units=m +no_defs +sweep=x"
)

PY_BBOX <- c(xmin = -63.5, ymin = -28.5, xmax = -53.5, ymax = -19.0)
PY_NROW <- 165L
PY_NCOL <- 165L

DEFAULT_OUT_DIR <- "datos/archive/goes"
DEFAULT_PRODUCTS_DIR <- "datos/outputs/goes_products"
DEFAULT_MAX_HOURS <- 4L
DEFAULT_GLM_FILES <- 6L
DEFAULT_MAX_COOLING_MINUTES <- 30
PARALLAX_RADIUS_DEG <- 0.15  # ~15 km search radius when re-gridding shifted pixels

# Compact numeric grid for the Rust server. The arrays live in their own file so
# the summary JSON stays small and schema-compatible; nothing is duplicated.
NUMERIC_SCHEMA_VERSION <- "1.0.0"
NUMERIC_FILENAME <- "goes19_numeric_latest.json"

CTX <- new.env(parent = emptyenv())
CTX$warnings <- character(0)

add_warning <- function(msg) {
  CTX$warnings <- c(CTX$warnings, msg)
  invisible(msg)
}

log_msg <- function(fmt, ...) {
  cat(sprintf(fmt, ...), "\n", sep = "")
}

usage <- function() {
  cat(
    "Usage: Rscript scripts/fetch_goes_products.R [options]\n",
    "\n",
    "Options:\n",
    "  --selftest                 Run offline geometry/statistics tests and exit.\n",
    "  --out-dir DIR              Archive/output directory (default: datos/archive/goes).\n",
    "  --products-dir DIR         PNG/CSV directory (default: datos/outputs/goes_products).\n",
    "  --max-hours N              Hours of S3 listings to scan for the latest frame (default 4).\n",
    "  --glm-files N              Number of latest GLM-L2-LCFA files to read (default 6, ~2 min).\n",
    "  --max-cooling-minutes N    Oldest previous C13 grid accepted for dBT/dt (default 30).\n",
    "  --cache-dir DIR            Optional cache for downloaded NetCDF files.\n",
    "  --no-figure                Do not write the diagnostic PNG.\n",
    "  --no-csv                   Do not write the gridded CSV.\n",
    "  --quiet                    Suppress progress messages.\n",
    "  --help                     Show this message.\n",
    sep = ""
  )
}

parse_args <- function(args) {
  cli <- list(
    selftest = FALSE,
    help = FALSE,
    quiet = FALSE,
    out_dir = DEFAULT_OUT_DIR,
    out_dir_set = FALSE,
    products_dir = NULL,
    products_dir_set = FALSE,
    max_hours = DEFAULT_MAX_HOURS,
    glm_files = DEFAULT_GLM_FILES,
    max_cooling_minutes = DEFAULT_MAX_COOLING_MINUTES,
    cache_dir = NULL,
    figure = TRUE,
    csv = TRUE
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
    } else if (a == "--quiet") {
      cli$quiet <- TRUE
      i <- i + 1L
    } else if (a == "--no-figure") {
      cli$figure <- FALSE
      i <- i + 1L
    } else if (a == "--no-csv") {
      cli$csv <- FALSE
      i <- i + 1L
    } else if (a %in% c("--out-dir", "--products-dir", "--max-hours",
                        "--glm-files", "--max-cooling-minutes", "--cache-dir")) {
      if (i == length(args)) stop("Missing value for ", a, call. = FALSE)
      val <- args[[i + 1L]]
      if (a == "--out-dir") {
        cli$out_dir <- val
        cli$out_dir_set <- TRUE
      } else if (a == "--products-dir") {
        cli$products_dir <- val
        cli$products_dir_set <- TRUE
      } else if (a == "--max-hours") {
        cli$max_hours <- as.integer(val)
      } else if (a == "--glm-files") {
        cli$glm_files <- as.integer(val)
      } else if (a == "--max-cooling-minutes") {
        cli$max_cooling_minutes <- as.numeric(val)
      } else if (a == "--cache-dir") {
        cli$cache_dir <- val
      }
      i <- i + 2L
    } else if (startsWith(a, "-")) {
      stop("Unknown option: ", a, call. = FALSE)
    } else if (!cli$out_dir_set) {
      # Backwards-friendly positional form: first positional argument is out-dir.
      cli$out_dir <- a
      cli$out_dir_set <- TRUE
      i <- i + 1L
    } else {
      stop("Unexpected argument: ", a, call. = FALSE)
    }
  }

  if (is.na(cli$max_hours) || cli$max_hours < 0) stop("--max-hours must be >= 0", call. = FALSE)
  if (is.na(cli$glm_files) || cli$glm_files < 1) stop("--glm-files must be >= 1", call. = FALSE)
  if (is.na(cli$max_cooling_minutes) || cli$max_cooling_minutes <= 0) {
    stop("--max-cooling-minutes must be > 0", call. = FALSE)
  }
  cli
}

# ---------------------------------------------------------------------------
# Small utilities
# ---------------------------------------------------------------------------

fmt_utc <- function(t) {
  if (is.null(t) || length(t) == 0 || !is.finite(as.numeric(t))) return(NULL)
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

curl_fetch <- function(url, dest, max_time = 180, min_bytes = 1) {
  if (!nzchar(Sys.which("curl"))) {
    add_warning("curl is not available; cannot reach NOAA S3")
    return(FALSE)
  }
  cfg <- tempfile(fileext = ".curlrc")
  on.exit(unlink(cfg), add = TRUE)
  writeLines(
    c(
      sprintf('url = "%s"', gsub('"', '\\\\"', url)),
      sprintf('output = "%s"', gsub('"', '\\\\"', dest)),
      "silent",
      "show-error",
      "fail",
      "location",
      sprintf("max-time = %d", as.integer(max_time)),
      "retry = 3",
      "retry-delay = 2",
      "retry-max-time = 300"
    ),
    cfg
  )
  status <- suppressWarnings(system(
    paste("curl --config", shQuote(cfg)),
    ignore.stdout = TRUE,
    ignore.stderr = TRUE
  ))
  ok <- identical(status, 0L) && file.exists(dest) &&
    isTRUE(file.info(dest)$size >= min_bytes)
  if (!ok) add_warning(sprintf("download failed: %s", basename(url)))
  ok
}

parse_s3_keys <- function(xml_text) {
  m <- gregexpr("<Key>([^<]+)</Key>", xml_text, perl = TRUE)
  hits <- regmatches(xml_text, m)[[1]]
  if (!length(hits)) return(character(0))
  sub("^<Key>(.*)</Key>$", "\\1", hits)
}

parse_s3_prefixes <- function(xml_text) {
  m <- gregexpr(
    "<CommonPrefixes>[[:space:]]*<Prefix>([^<]+)</Prefix>[[:space:]]*</CommonPrefixes>",
    xml_text, perl = TRUE
  )
  hits <- regmatches(xml_text, m)[[1]]
  if (!length(hits)) return(character(0))
  sub(
    "^<CommonPrefixes>[[:space:]]*<Prefix>(.*)</Prefix>[[:space:]]*</CommonPrefixes>$",
    "\\1", hits
  )
}

list_s3_keys <- function(prefix, max_keys = 1000L) {
  url <- sprintf(
    "%s/?list-type=2&prefix=%s&max-keys=%d",
    S3_BASE, gsub(" ", "%20", prefix), as.integer(max_keys)
  )
  tmp <- tempfile(fileext = ".xml")
  on.exit(unlink(tmp), add = TRUE)
  if (!curl_fetch(url, tmp, max_time = 90, min_bytes = 100)) return(character(0))
  parse_s3_keys(paste(readLines(tmp, warn = FALSE), collapse = ""))
}

list_s3_prefixes <- function(prefix) {
  url <- sprintf(
    "%s/?list-type=2&prefix=%s&delimiter=%%2F",
    S3_BASE, gsub(" ", "%20", prefix)
  )
  tmp <- tempfile(fileext = ".xml")
  on.exit(unlink(tmp), add = TRUE)
  if (!curl_fetch(url, tmp, max_time = 90, min_bytes = 100)) return(character(0))
  parse_s3_prefixes(paste(readLines(tmp, warn = FALSE), collapse = ""))
}

# ABI and GLM keys encode scan start as _sYYYYDDDHHMMSSt (tenths of a second).
scan_time_from_key <- function(key) {
  b <- basename(key)
  m <- regmatches(b, regexec("_s(\\d{4})(\\d{3})(\\d{2})(\\d{2})(\\d{2})(\\d)", b))[[1]]
  if (length(m) < 7) return(as.POSIXct(NA, tz = "UTC"))
  yr <- as.integer(m[2])
  doy <- as.integer(m[3])
  hh <- as.integer(m[4])
  mm <- as.integer(m[5])
  ss <- as.integer(m[6])
  tenth <- as.integer(m[7])
  as.POSIXct(sprintf("%04d-01-01 00:00:00", yr), tz = "UTC") +
    (doy - 1L) * 86400 + hh * 3600 + mm * 60 + ss + tenth / 10
}

glm_window_from_key <- function(key) {
  b <- basename(key)
  s <- regmatches(b, regexec("_s(\\d{4})(\\d{3})(\\d{2})(\\d{2})(\\d{2})", b))[[1]]
  e <- regmatches(b, regexec("_e(\\d{4})(\\d{3})(\\d{2})(\\d{2})(\\d{2})", b))[[1]]
  mk <- function(m) {
    if (length(m) < 6) return(as.POSIXct(NA, tz = "UTC"))
    as.POSIXct(sprintf("%04d-01-01 00:00:00", as.integer(m[2])), tz = "UTC") +
      (as.integer(m[3]) - 1L) * 86400 + as.integer(m[4]) * 3600 +
      as.integer(m[5]) * 60 + as.integer(m[6])
  }
  list(start = mk(s), end = mk(e))
}

haversine_km <- function(lat1, lon1, lat2, lon2) {
  r <- 6371.0088
  p1 <- lat1 * pi / 180
  p2 <- lat2 * pi / 180
  dp <- (lat2 - lat1) * pi / 180
  dl <- (lon2 - lon1) * pi / 180
  a <- sin(dp / 2)^2 + cos(p1) * cos(p2) * sin(dl / 2)^2
  2 * r * asin(pmin(1, sqrt(pmax(0, a))))
}

# ---------------------------------------------------------------------------
# GOES-R PUG geometry (adapted from scripts/analyze_goes.R)
# ---------------------------------------------------------------------------

# ABI fixed grid (scan angles in radians) -> geodetic lon/lat, GRS80 ellipsoid.
goes_ll <- function(xv, yv, lon0 = GOES_LON0, hh = GOES_HEIGHT_M,
                    a = GRS80_A, b = GRS80_B) {
  H <- hh + a
  g <- expand.grid(ix = seq_along(xv), iy = seq_along(yv))
  x <- xv[g$ix]
  y <- yv[g$iy]
  cx <- cos(x); sx <- sin(x); cy <- cos(y); sy <- sin(y)
  A <- sx^2 + cx^2 * (cy^2 + (a^2 / b^2) * sy^2)
  B <- -2 * H * cx * cy
  C <- H^2 - a^2
  disc <- B^2 - 4 * A * C
  disc[disc < 0] <- NA
  rs <- (-B - sqrt(disc)) / (2 * A)
  X <- H - rs * cx * cy
  Y <- -rs * sx
  Z <- rs * cx * sy
  data.frame(
    ix = g$ix,
    iy = g$iy,
    lon = lon0 - atan2(Y, X) * 180 / pi,
    lat = atan((a^2 / b^2) * Z / sqrt(X^2 + Y^2)) * 180 / pi
  )
}

# Correct the apparent (surface-intersection) position of a cloud top for
# geostationary parallax. z_m is the assumed cloud-top height above the
# ellipsoid. Warm pixels must be passed with z_m = 0 and remain untouched.
parallax_correct <- function(lat_app, lon_app, z_m, lon0 = GOES_LON0,
                             hh = GOES_HEIGHT_M, a = GRS80_A, b = GRS80_B) {
  if (!is.finite(z_m) || z_m <= 0) return(c(lat = lat_app, lon = lon_app))
  H <- hh + a
  e2 <- 1 - b^2 / a^2
  lat <- lat_app * pi / 180
  dlon <- (lon_app - lon0) * pi / 180
  N <- a / sqrt(1 - e2 * sin(lat)^2)
  p0 <- c(N * cos(lat) * cos(dlon), N * cos(lat) * sin(dlon), N * (1 - e2) * sin(lat))
  s <- c(H, 0, 0)
  d <- p0 - s
  az <- a + z_m
  bz <- b + z_m
  qa <- sum(d^2 / c(az^2, az^2, bz^2))
  qb <- 2 * sum(s * d / c(az^2, az^2, bz^2))
  qc <- sum(s^2 / c(az^2, az^2, bz^2)) - 1
  disc <- qb^2 - 4 * qa * qc
  if (disc < 0) return(c(lat = lat_app, lon = lon_app))
  roots <- (-qb + c(-1, 1) * sqrt(disc)) / (2 * qa)
  t <- roots[roots > 0 & roots < 1]
  if (!length(t)) return(c(lat = lat_app, lon = lon_app))
  c3 <- s + t[1] * d
  p <- sqrt(c3[1]^2 + c3[2]^2)
  ep2 <- (a^2 - b^2) / b^2
  theta <- atan2(c3[3] * a, p * b)
  lat_c <- atan2(c3[3] + ep2 * b * sin(theta)^3, p - e2 * a * cos(theta)^3) * 180 / pi
  lon_c <- lon0 + atan2(c3[2], c3[1]) * 180 / pi
  c(lat = lat_c, lon = ((lon_c + 540) %% 360) - 180)
}

# ---------------------------------------------------------------------------
# Statistics, parallax re-gridding, cooling
# ---------------------------------------------------------------------------

stat_block <- function(v, unit, digits = 2, plausible = NULL) {
  v <- as.numeric(v)
  n_total <- length(v)
  finite <- is.finite(v)
  if (!is.null(plausible)) finite <- finite & v >= plausible[1] & v <= plausible[2]
  vv <- v[finite]
  if (!length(vv)) {
    return(list(
      min = NULL, mean = NULL, max = NULL, sd = NULL,
      n_valid = 0L, n_total = n_total, fraction_valid = 0,
      unit = unit, status = "no_valid_data"
    ))
  }
  list(
    min = round(min(vv), digits),
    mean = round(mean(vv), digits),
    max = round(max(vv), digits),
    sd = round(stats::sd(vv), digits),
    n_valid = length(vv),
    n_total = n_total,
    fraction_valid = round(length(vv) / n_total, 4),
    unit = unit,
    status = "ok"
  )
}

fraction_below <- function(v, threshold) {
  v <- as.numeric(v)
  v <- v[is.finite(v)]
  if (!length(v)) return(NULL)
  round(mean(v < threshold), 4)
}

parallax_adjust <- function(lon, lat, bt_c) {
  z <- ifelse(
    !is.finite(bt_c), 0,
    ifelse(bt_c < -52, 12000, ifelse(bt_c < -35, 8000, 0))
  )
  corr <- t(mapply(
    parallax_correct, lat, lon, z,
    MoreArgs = list(lon0 = GOES_LON0, hh = GOES_HEIGHT_M, a = GRS80_A, b = GRS80_B)
  ))
  colnames(corr) <- c("lat", "lon")
  list(
    lon = as.numeric(corr[, "lon"]),
    lat = as.numeric(corr[, "lat"]),
    z_m = z,
    disp_km = haversine_km(lat, lon, corr[, "lat"], corr[, "lon"])
  )
}

# Re-grid values carried by displaced (parallax-corrected) points onto the
# regular Paraguay template. Nearest-neighbour is intentional: it preserves
# the observed BT values instead of smoothing them across the domain.
shift_to_grid <- function(template, lon, lat, values, radius_deg = PARALLAX_RADIUS_DEG) {
  ok <- is.finite(lon) & is.finite(lat) & is.finite(values)
  if (sum(ok) < 3) return(NULL)
  vv <- tryCatch(
    terra::vect(
      data.frame(lon = lon[ok], lat = lat[ok], value = as.numeric(values[ok])),
      geom = c("lon", "lat"), crs = "EPSG:4326"
    ),
    error = function(e) NULL
  )
  if (is.null(vv)) return(NULL)
  tryCatch(
    terra::interpNear(template, vv, field = "value", radius = radius_deg),
    error = function(e) NULL
  )
}

cooling_stats <- function(cur, prev, dt_minutes, digits = 2) {
  if (is.null(cur) || is.null(prev) || !is.finite(dt_minutes) || dt_minutes <= 0) {
    return(list(
      min = NULL, mean = NULL, max = NULL, sd = NULL,
      n_valid = 0L, n_total = length(cur), fraction_valid = 0,
      unit = "K min-1", status = "no_valid_delta"
    ))
  }
  v <- (as.numeric(cur) - as.numeric(prev)) / dt_minutes
  stat_block(v, "K min-1", digits = digits)
}

values_vec <- function(r) {
  if (is.null(r)) return(NULL)
  as.numeric(terra::values(r, mat = FALSE))
}

# ---------------------------------------------------------------------------
# ABI ingestion
# ---------------------------------------------------------------------------

collect_abi_candidates <- function(max_hours) {
  now_utc <- as.POSIXct(Sys.time(), tz = "UTC")
  times <- now_utc - seq(0, max_hours) * 3600
  prefixes <- unique(vapply(times, function(t) {
    sprintf(
      "ABI-L2-CMIPF/%s/%s/%s/",
      format(t, "%Y", tz = "UTC"),
      sprintf("%03d", as.integer(format(t, "%j", tz = "UTC"))),
      format(t, "%H", tz = "UTC")
    )
  }, character(1)))
  keys <- unique(unlist(lapply(prefixes, list_s3_keys), use.names = FALSE))
  keys[grepl("^ABI-L2-CMIPF/.*OR_ABI-L2-CMIPF-M[0-9]+C(08|13|15)_G19.*\\.nc$", keys)]
}

# Bands from a single ABI full-disk scan start within seconds of each other.
# A 120 s tolerance prevents mixing a missing band from an older scan into a
# quantitative BTD; if the band is absent, the product is reported as partial.
select_frame_keys <- function(keys, tolerance_s = 120) {
  bands <- c(C08 = 8L, C13 = 13L, C15 = 15L)
  by_band <- lapply(bands, function(b) {
    k <- keys[grepl(sprintf("C%02d_G19", b), keys)]
    if (!length(k)) return(character(0))
    tt <- vapply(k, function(x) as.numeric(scan_time_from_key(x)), numeric(1))
    k <- k[is.finite(tt)]
    tt <- tt[is.finite(tt)]
    k[order(tt)]
  })
  names(by_band) <- names(bands)

  ref_band <- if (length(by_band$C13)) {
    "C13"
  } else if (length(by_band$C08)) {
    "C08"
  } else if (length(by_band$C15)) {
    "C15"
  } else {
    return(NULL)
  }

  ref_key <- tail(by_band[[ref_band]], 1)
  ref_time <- scan_time_from_key(ref_key)

  chosen <- lapply(names(by_band), function(nm) {
    k <- by_band[[nm]]
    if (!length(k)) return(NULL)
    tt <- vapply(k, function(x) as.numeric(scan_time_from_key(x)), numeric(1))
    dt <- abs(as.numeric(difftime(tt, ref_time, units = "secs")))
    if (!length(dt) || all(!is.finite(dt))) return(NULL)
    j <- which.min(dt)
    if (!is.finite(dt[j]) || dt[j] > tolerance_s) return(NULL)
    list(key = k[j], scan_utc = scan_time_from_key(k[j]), delta_s = dt[j])
  })
  names(chosen) <- names(by_band)

  list(
    reference_band = ref_band,
    reference_key = ref_key,
    reference_time = ref_time,
    bands = chosen
  )
}

abi_bbox_window <- function(r, bbox, margin_deg = 0.75, step = 16L, pad = 32L) {
  nr <- nrow(r)
  nc <- ncol(r)
  xyres <- terra::res(r)
  xv <- terra::xmin(r) + (seq_len(nc) - 0.5) * xyres[1]
  yv <- terra::ymax(r) - (seq_len(nr) - 0.5) * xyres[2]
  ix <- seq(1L, nc, by = step)
  iy <- seq(1L, nr, by = step)
  g <- goes_ll(xv[ix], yv[iy])
  inb <- !is.na(g$lon) & !is.na(g$lat) &
    g$lon >= bbox["xmin"] - margin_deg & g$lon <= bbox["xmax"] + margin_deg &
    g$lat >= bbox["ymin"] - margin_deg & g$lat <= bbox["ymax"] + margin_deg
  if (!any(inb, na.rm = TRUE)) return(NULL)
  r0 <- max(1L, min(iy[g$iy[inb]]) - pad)
  r1 <- min(nr, max(iy[g$iy[inb]]) + pad)
  c0 <- max(1L, min(ix[g$ix[inb]]) - pad)
  c1 <- min(nc, max(ix[g$ix[inb]]) + pad)
  list(r0 = r0, r1 = r1, c0 = c0, c1 = c1)
}

read_abi_band <- function(file, template, bbox, band_label) {
  r <- tryCatch(suppressWarnings(terra::rast(file)), error = function(e) NULL)
  if (is.null(r)) {
    add_warning(sprintf("%s: cannot open NetCDF", band_label))
    return(NULL)
  }
  nms <- names(r)
  ci <- grep("^CMI", nms)
  if (!length(ci)) {
    add_warning(sprintf("%s: no CMI variable", band_label))
    return(NULL)
  }
  cm <- r[[ci[1]]]
  di <- grep("^DQF", nms)

  win <- abi_bbox_window(cm, bbox)
  if (is.null(win)) {
    add_warning(sprintf("%s: Paraguay window not found in fixed grid", band_label))
    return(NULL)
  }

  s <- cm[win$r0:win$r1, win$c0:win$c1, drop = FALSE]
  ee <- as.vector(terra::ext(s)) * GOES_HEIGHT_M
  terra::ext(s) <- terra::ext(ee[1], ee[2], ee[3], ee[4])
  terra::crs(s) <- GEOS_CRS

  pr <- tryCatch(
    suppressWarnings(terra::project(s, template, method = "bilinear")),
    error = function(e) NULL
  )
  if (is.null(pr)) {
    add_warning(sprintf("%s: projection to Paraguay grid failed", band_label))
    return(NULL)
  }

  n_dqf_bad <- 0L
  n_dqf_conditional <- 0L
  if (length(di)) {
    d <- r[[di[1]]]
    d <- d[win$r0:win$r1, win$c0:win$c1, drop = FALSE]
    ee_d <- as.vector(terra::ext(d)) * GOES_HEIGHT_M
    terra::ext(d) <- terra::ext(ee_d[1], ee_d[2], ee_d[3], ee_d[4])
    terra::crs(d) <- GEOS_CRS
    pd <- tryCatch(
      suppressWarnings(terra::project(d, template, method = "near")),
      error = function(e) NULL
    )
    if (!is.null(pd)) {
      v <- values_vec(pr)
      dv <- values_vec(pd)
      bad <- !is.finite(dv) | dv < 0 | dv >= 2
      cond <- is.finite(dv) & dv == 1
      n_dqf_bad <- sum(bad, na.rm = TRUE)
      n_dqf_conditional <- sum(cond, na.rm = TRUE)
      v[bad] <- NA_real_
      terra::values(pr) <- v
      if (n_dqf_bad > 0) {
        add_warning(sprintf(
          "%s: %d pixels masked by ABI DQF >= 2 or missing", band_label, n_dqf_bad
        ))
      }
    }
  }

  list(
    raster = pr, window = win, n_total = terra::ncell(template),
    n_dqf_bad = n_dqf_bad, n_dqf_conditional = n_dqf_conditional
  )
}

download_abi_key <- function(key, cache_dir = NULL) {
  fn <- basename(key)
  if (!is.null(cache_dir)) {
    dir.create(cache_dir, recursive = TRUE, showWarnings = FALSE)
    dest <- file.path(cache_dir, fn)
    if (file.exists(dest) && isTRUE(file.info(dest)$size > 1e6)) {
      return(dest)
    }
  } else {
    dest <- tempfile(fileext = ".nc")
  }
  url <- paste0(S3_BASE, "/", key)
  if (!curl_fetch(url, dest, max_time = 300, min_bytes = 1e6)) return(NULL)
  dest
}

# ---------------------------------------------------------------------------
# GLM ingestion
# ---------------------------------------------------------------------------

collect_glm_keys <- function(max_hours, n_files) {
  now_utc <- as.POSIXct(Sys.time(), tz = "UTC")
  times <- now_utc - seq(0, max_hours) * 3600
  prefixes <- unique(vapply(times, function(t) {
    sprintf(
      "GLM-L2-LCFA/%s/%s/%s/",
      format(t, "%Y", tz = "UTC"),
      sprintf("%03d", as.integer(format(t, "%j", tz = "UTC"))),
      format(t, "%H", tz = "UTC")
    )
  }, character(1)))
  keys <- unique(unlist(lapply(prefixes, list_s3_keys), use.names = FALSE))
  keys <- keys[grepl("^GLM-L2-LCFA/.*OR_GLM-L2-LCFA_G19.*\\.nc$", keys)]
  if (!length(keys)) return(character(0))
  tt <- vapply(keys, function(x) as.numeric(scan_time_from_key(x)), numeric(1))
  keys <- keys[is.finite(tt)]
  tt <- tt[is.finite(tt)]
  tail(keys[order(tt)], as.integer(n_files))
}

download_glm_key <- function(key, cache_dir = NULL) {
  fn <- basename(key)
  if (!is.null(cache_dir)) {
    dir.create(cache_dir, recursive = TRUE, showWarnings = FALSE)
    dest <- file.path(cache_dir, fn)
    if (file.exists(dest) && isTRUE(file.info(dest)$size > 2e4)) return(dest)
  } else {
    dest <- tempfile(fileext = ".nc")
  }
  url <- paste0(S3_BASE, "/", key)
  if (!curl_fetch(url, dest, max_time = 120, min_bytes = 2e4)) return(NULL)
  dest
}

parse_nc_vec <- function(lines, varname) {
  if (is.null(lines) || !length(lines)) return(numeric(0))
  txt <- paste(lines, collapse = " ")
  pat <- paste0(varname, "[[:space:]]*=[[:space:]]*([^;]+);")
  m <- regexpr(pat, txt, perl = TRUE)
  if (m[1] < 0) return(numeric(0))
  sub_s <- sub(paste0(".*", pat, ".*"), "\\1", regmatches(txt, m))
  vals <- suppressWarnings(as.numeric(strsplit(sub_s, ",")[[1]]))
  vals[is.finite(vals)]
}

read_glm_var <- function(file, varname) {
  if (requireNamespace("ncdf4", quietly = TRUE)) {
    nc <- tryCatch(ncdf4::nc_open(file), error = function(e) NULL)
    if (!is.null(nc)) {
      on.exit(try(ncdf4::nc_close(nc), silent = TRUE), add = TRUE)
      v <- tryCatch(as.numeric(ncdf4::ncvar_get(nc, varname)), error = function(e) NULL)
      if (!is.null(v)) return(v)
    }
  }
  if (!nzchar(Sys.which("ncdump"))) return(NULL)
  lines <- tryCatch(
    system2("ncdump", c("-v", varname, shQuote(file)), stdout = TRUE, stderr = FALSE),
    error = function(e) NULL
  )
  if (is.null(lines)) return(NULL)
  st <- attr(lines, "status")
  if (!is.null(st) && !identical(as.integer(st), 0L)) return(NULL)
  parse_nc_vec(lines, varname)
}

parse_ncdump_header_vars <- function(hdr) {
  if (is.null(hdr) || !length(hdr)) return(NULL)
  cand <- grep("\\([^)]*\\)[[:space:]]*;", hdr, value = TRUE)
  if (!length(cand)) return(character(0))
  vars <- sub(
    "^[[:space:]]*[A-Za-z_][A-Za-z0-9_]*[[:space:]]+([A-Za-z_][A-Za-z0-9_]*)[[:space:]]*\\(.*$",
    "\\1", cand
  )
  unique(vars[vars != cand])
}

glm_header_vars <- function(file) {
  if (requireNamespace("ncdf4", quietly = TRUE)) {
    nc <- tryCatch(ncdf4::nc_open(file), error = function(e) NULL)
    if (!is.null(nc)) {
      on.exit(try(ncdf4::nc_close(nc), silent = TRUE), add = TRUE)
      return(names(nc$var))
    }
  }
  if (!nzchar(Sys.which("ncdump"))) return(NULL)
  hdr <- tryCatch(
    system2("ncdump", c("-h", shQuote(file)), stdout = TRUE, stderr = FALSE),
    error = function(e) NULL
  )
  if (is.null(hdr)) return(NULL)
  st <- attr(hdr, "status")
  if (!is.null(st) && !identical(as.integer(st), 0L)) return(NULL)
  parse_ncdump_header_vars(hdr)
}

# Read a gridded GLM field if (and only if) the product actually contains it.
# GLM-L2-LCFA does not, so this normally returns NULL.
read_glm_grid <- function(file, varname, template, bbox) {
  r <- tryCatch(suppressWarnings(terra::rast(file)), error = function(e) NULL)
  if (is.null(r)) return(NULL)
  idx <- grep(varname, names(r))
  if (!length(idx)) return(NULL)
  rr <- r[[idx[1]]]
  bb <- terra::ext(
    bbox["xmin"] - 1, bbox["xmax"] + 1,
    bbox["ymin"] - 1, bbox["ymax"] + 1
  )
  rr <- tryCatch(terra::crop(rr, bb), error = function(e) NULL)
  if (is.null(rr)) return(NULL)
  tryCatch(
    suppressWarnings(terra::resample(rr, template, method = "bilinear")),
    error = function(e) NULL
  )
}

# Count flash centroids per cell of the fixed Paraguay grid. The numeric-grid
# contract is row-major north -> south, west -> east, which is exactly the cell
# order produced here, so no raster round-trip is needed for a point count.
flash_cell_counts <- function(flash_lat, flash_lon, nx = PY_NCOL, ny = PY_NROW,
                              bbox = PY_BBOX) {
  counts <- numeric(nx * ny)
  if (!length(flash_lat) || !length(flash_lon)) return(counts)
  ok <- is.finite(flash_lat) & is.finite(flash_lon) &
    flash_lon >= bbox["xmin"] & flash_lon <= bbox["xmax"] &
    flash_lat >= bbox["ymin"] & flash_lat <= bbox["ymax"]
  if (!any(ok)) return(counts)
  dx <- (bbox["xmax"] - bbox["xmin"]) / nx
  dy <- (bbox["ymax"] - bbox["ymin"]) / ny
  col <- pmin(nx - 1L, pmax(0L, floor((flash_lon[ok] - bbox["xmin"]) / dx)))
  row <- pmin(ny - 1L, pmax(0L, floor((bbox["ymax"] - flash_lat[ok]) / dy)))
  idx <- as.integer(row) * nx + as.integer(col) + 1L
  as.numeric(tabulate(idx, nbins = nx * ny))
}

# Gridded flash-density proxy: flashes per 10 minutes per cell, from LCFA flash
# centroids. Returns NULL (JSON null) when the records could not be read, the
# observation window is unusable, or no flash centroid falls inside the domain;
# nothing is inferred. This is a point-count proxy, not FED/MFA/TOE.
glm_flash_density_grid <- function(flash_lat, flash_lon, window_minutes,
                                   per_minutes = 10, nx = PY_NCOL, ny = PY_NROW,
                                   bbox = PY_BBOX, flash_read_status = "ok") {
  if (!identical(flash_read_status, "ok")) return(NULL)
  if (!is.finite(window_minutes) || window_minutes <= 0) return(NULL)
  counts <- flash_cell_counts(flash_lat, flash_lon, nx, ny, bbox)
  if (sum(counts) < 1) return(NULL)
  round(counts * per_minutes / window_minutes, 3)
}

glm_summary <- function(cli, template, bbox, frame_time = NULL) {
  keys <- collect_glm_keys(cli$max_hours, cli$glm_files)
  prefix_check <- tryCatch(list_s3_prefixes("GLM"), error = function(e) character(0))

  if (!length(keys)) {
    add_warning("no GLM-L2-LCFA files found for the requested window")
    return(list(
      status = "unavailable",
      files = NULL,
      window_utc = NULL,
      time_alignment = NULL,
      flash_count_bbox = NULL,
      flash_count_total = NULL,
      flash_rate_per_min_bbox = NULL,
      fed = NULL,
      mfa = NULL,
      toe = NULL,
      availability = list(
        fed = list(available = FALSE, variable = "flash_extent_density",
                   reason = "no GLM-L2-LCFA files downloaded"),
        mfa = list(available = FALSE, variable = "minimum_flash_area",
                   reason = "no GLM-L2-LCFA files downloaded"),
        toe = list(available = FALSE, variable = "total_optical_energy",
                   reason = "no GLM-L2-LCFA files downloaded")
      ),
      glm_products_in_bucket = if (length(prefix_check)) as.list(prefix_check) else NULL
    ))
  }

  paths <- character(0)
  used_keys <- character(0)
  for (k in keys) {
    p <- download_glm_key(k, cli$cache_dir)
    if (!is.null(p)) {
      paths <- c(paths, p)
      used_keys <- c(used_keys, k)
    }
  }
  if (!length(paths)) {
    add_warning("GLM files were listed but none could be downloaded")
    return(list(
      status = "download_failed",
      files = NULL,
      window_utc = NULL,
      time_alignment = NULL,
      flash_count_bbox = NULL,
      flash_count_total = NULL,
      flash_rate_per_min_bbox = NULL,
      fed = NULL,
      mfa = NULL,
      toe = NULL,
      availability = list(
        fed = list(available = FALSE, variable = "flash_extent_density",
                   reason = "GLM download failed"),
        mfa = list(available = FALSE, variable = "minimum_flash_area",
                   reason = "GLM download failed"),
        toe = list(available = FALSE, variable = "total_optical_energy",
                   reason = "GLM download failed")
      ),
      glm_products_in_bucket = if (length(prefix_check)) as.list(prefix_check) else NULL
    ))
  }

  hdr_vars <- glm_header_vars(paths[1])
  wanted <- c(
    fed = "flash_extent_density",
    mfa = "minimum_flash_area",
    toe = "total_optical_energy"
  )
  availability <- lapply(wanted, function(v) {
    if (is.null(hdr_vars)) {
      return(list(
        available = FALSE, variable = v,
        reason = "header could not be inspected (neither ncdf4 nor ncdump available)"
      ))
    }
    present <- v %in% hdr_vars
    list(
      available = present, variable = v,
      reason = if (present) {
        "variable present in GLM-L2-LCFA header"
      } else {
        "variable absent from GLM-L2-LCFA header; NOAA publishes only event/group/flash records in this product"
      }
    )
  })

  # If a gridded field is genuinely present, read and summarise it. Otherwise
  # the corresponding JSON member stays null.
  gridded <- lapply(wanted, function(v) {
    if (is.null(hdr_vars) || !(v %in% hdr_vars)) return(NULL)
    read_glm_grid(paths[1], v, template, bbox)
  })
  names(gridded) <- names(wanted)
  gridded_ok <- vapply(gridded, function(x) !is.null(x), logical(1))
  stat_or_status <- function(nm, unit) {
    r <- gridded[[nm]]
    if (!is.null(r)) return(stat_block(values_vec(r), unit, digits = 3))
    if (isTRUE(availability[[nm]]$available)) {
      return(list(
        available = TRUE, variable = wanted[[nm]], unit = unit,
        status = "read_failed"
      ))
    }
    NULL
  }
  fed <- stat_or_status("fed", "flashes km-2 min-1")
  mfa <- stat_or_status("mfa", "km2")
  toe <- stat_or_status("toe", "J")
  glm_status <- if (any(gridded_ok)) {
    "ok"
  } else if (is.null(hdr_vars)) {
    "header_unavailable"
  } else if (any(vapply(availability, function(a) isTRUE(a$available), logical(1)))) {
    "available_but_unreadable"
  } else {
    "records_only"
  }

  flash_lat <- numeric(0)
  flash_lon <- numeric(0)
  flash_read_errors <- 0L
  for (p in paths) {
    la <- read_glm_var(p, "flash_lat")
    lo <- read_glm_var(p, "flash_lon")
    if (is.null(la) || is.null(lo)) {
      flash_read_errors <- flash_read_errors + 1L
      next
    }
    n <- min(length(la), length(lo))
    if (n < 1) next
    flash_lat <- c(flash_lat, la[seq_len(n)])
    flash_lon <- c(flash_lon, lo[seq_len(n)])
  }
  flash_read_status <- if (flash_read_errors == 0L) {
    "ok"
  } else if (flash_read_errors < length(paths)) {
    "partial"
  } else {
    "read_failed"
  }

  in_bbox <- is.finite(flash_lat) & is.finite(flash_lon) &
    flash_lon >= bbox["xmin"] & flash_lon <= bbox["xmax"] &
    flash_lat >= bbox["ymin"] & flash_lat <= bbox["ymax"]

  wins <- lapply(used_keys, glm_window_from_key)
  starts <- do.call(c, lapply(wins, `[[`, "start"))
  ends <- do.call(c, lapply(wins, `[[`, "end"))
  starts <- starts[is.finite(as.numeric(starts))]
  ends <- ends[is.finite(as.numeric(ends))]
  win_start <- if (length(starts)) min(starts) else NULL
  win_end <- if (length(ends)) max(ends) else NULL
  win_minutes <- if (!is.null(win_start) && !is.null(win_end)) {
    as.numeric(difftime(win_end, win_start, units = "mins"))
  } else {
    NA_real_
  }

  n_total <- length(flash_lat)
  n_bbox <- sum(in_bbox, na.rm = TRUE)
  rate <- if (is.finite(win_minutes) && win_minutes > 0) {
    round(n_bbox / win_minutes, 3)
  } else {
    NULL
  }
  # Per-cell density proxy for the numeric grid. This is metadata-light by
  # design: the array itself is only written to goes19_numeric_latest.json so
  # the summary stays schema-compatible (glm has additionalProperties: false).
  flash_density <- glm_flash_density_grid(
    flash_lat, flash_lon,
    window_minutes = win_minutes,
    flash_read_status = flash_read_status
  )
  flash_density_window_min <- if (is.finite(win_minutes) && win_minutes > 0) {
    round(win_minutes, 2)
  } else {
    NULL
  }
  win_mid <- if (!is.null(win_start) && !is.null(win_end)) {
    win_start + (win_end - win_start) / 2
  } else {
    NULL
  }
  offset_min <- if (!is.null(frame_time) && !is.null(win_mid)) {
    as.numeric(difftime(win_mid, frame_time, units = "mins"))
  } else {
    NULL
  }
  time_alignment <- list(
    abi_frame_utc = fmt_utc(frame_time),
    glm_window_mid_utc = fmt_utc(win_mid),
    offset_minutes = if (!is.null(offset_min)) round(offset_min, 2) else NULL,
    note = paste(
      "GLM-L2-LCFA is lower-latency than ABI L2 CMIPF; the latest GLM window",
      "is not guaranteed to coincide with the ABI reference scan."
    )
  )

  list(
    status = glm_status,
    files = as.list(basename(used_keys)),
    n_files = length(paths),
    window_utc = list(start = fmt_utc(win_start), end = fmt_utc(win_end)),
    window_minutes = if (is.finite(win_minutes)) round(win_minutes, 2) else NULL,
    time_alignment = time_alignment,
    bbox = unname(bbox[c("xmin", "ymin", "xmax", "ymax")]),
    flash_read_status = flash_read_status,
    flash_count_total = n_total,
    flash_count_bbox = n_bbox,
    flash_rate_per_min_bbox = rate,
    flash_density = flash_density,
    flash_density_window_min = flash_density_window_min,
    fed = fed,
    mfa = mfa,
    toe = toe,
    availability = availability,
    glm_products_in_bucket = if (length(prefix_check)) as.list(prefix_check) else NULL,
    header_variables = if (!is.null(hdr_vars)) as.list(sort(hdr_vars)) else NULL
  )
}

# ---------------------------------------------------------------------------
# Archive of the previous C13 frame and cooling rate
# ---------------------------------------------------------------------------

find_previous_grid <- function(out_dir, current_scan, max_minutes) {
  files <- list.files(
    out_dir, pattern = "^goes19_c13_bt_apparent_[0-9]{12,14}\\.tif$",
    full.names = TRUE
  )
  if (!length(files)) return(NULL)
  stamps <- sub(
    "^goes19_c13_bt_apparent_([0-9]{12,14})\\.tif$", "\\1", basename(files)
  )
  ts12 <- as.POSIXct(stamps, format = "%Y%m%d%H%M", tz = "UTC")
  ts14 <- as.POSIXct(stamps, format = "%Y%m%d%H%M%S", tz = "UTC")
  ts <- as.POSIXct(
    ifelse(nchar(stamps) == 14L, as.numeric(ts14), as.numeric(ts12)),
    origin = "1970-01-01", tz = "UTC"
  )
  dt <- as.numeric(difftime(current_scan, ts, units = "mins"))
  ok <- is.finite(dt) & dt > 0.5 & dt <= max_minutes
  if (!any(ok)) {
    if (any(is.finite(dt) & dt > 0)) {
      return(list(status = "stale_previous_frame"))
    }
    return(list(status = "no_previous_frame"))
  }
  j <- which(ok)[which.min(dt[ok])]
  list(
    status = "ok",
    path = files[j],
    time = ts[j],
    delta_minutes = dt[j]
  )
}

read_grid <- function(path, template) {
  r <- tryCatch(suppressWarnings(terra::rast(path)), error = function(e) NULL)
  if (is.null(r)) return(NULL)
  same <- tryCatch(terra::compareGeom(r, template, stopOnError = FALSE),
                   error = function(e) FALSE)
  if (!isTRUE(same)) {
    r <- tryCatch(
      suppressWarnings(terra::resample(r, template, method = "bilinear")),
      error = function(e) NULL
    )
  }
  r
}

archive_grid <- function(r, out_dir, scan) {
  stamp <- format(scan, "%Y%m%d%H%M%S", tz = "UTC")
  dest <- file.path(out_dir, sprintf("goes19_c13_bt_apparent_%s.tif", stamp))
  if (file.exists(dest)) return(dest)
  tmp <- paste0(dest, ".tmp.tif")
  ok <- tryCatch({
    terra::writeRaster(
      r, tmp, overwrite = TRUE, datatype = "FLT4S",
      gdal = c("COMPRESS=DEFLATE")
    )
    TRUE
  }, error = function(e) FALSE)
  if (!ok) return(NULL)
  file.rename(tmp, dest)
  dest
}

# ---------------------------------------------------------------------------
# Optional diagnostic products (PNG, CSV)
# ---------------------------------------------------------------------------

make_figure <- function(path, bt_c, btd1, btd2, cooling, frame_label) {
  ok <- tryCatch({
    grDevices::png(path, width = 1350, height = 420, res = 120)
    on.exit(grDevices::dev.off(), add = TRUE)
    graphics::par(mfrow = c(1, 3), mar = c(1.2, 1.2, 2.6, 1.2),
                  oma = c(0, 0, 2, 0))
    if (!is.null(bt_c)) {
      terra::plot(
        bt_c, col = grDevices::hcl.colors(50, "Blue-Red 3"),
        axes = FALSE, main = "BT C13 (degC)"
      )
    } else {
      graphics::plot.new(); graphics::title("BT C13: unavailable")
    }
    if (!is.null(btd1)) {
      terra::plot(
        btd1, col = grDevices::hcl.colors(50, "Blue-Red 3"),
        axes = FALSE, main = "BTD C08-C13 (K)"
      )
    } else {
      graphics::plot.new(); graphics::title("BTD C08-C13: unavailable")
    }
    if (!is.null(cooling)) {
      terra::plot(
        cooling, col = grDevices::hcl.colors(50, "Blue-Red 3"),
        axes = FALSE, main = "dBT/dt (K/min, apparent grid)"
      )
    } else if (!is.null(btd2)) {
      terra::plot(
        btd2, col = grDevices::hcl.colors(50, "Blue-Red 3"),
        axes = FALSE, main = "BTD C13-C15 (K)"
      )
    } else {
      graphics::plot.new(); graphics::title("dBT/dt: no previous frame")
    }
    graphics::mtext(frame_label, side = 3, line = 0.2, outer = TRUE,
                    cex = 0.9, font = 2)
    TRUE
  }, error = function(e) FALSE)
  ok
}

write_products_csv <- function(path, template, bt_c, btd1, btd2, cooling) {
  xy <- terra::crds(template)
  df <- data.frame(
    lon = round(xy[, 1], 5),
    lat = round(xy[, 2], 5),
    bt_c13_c = if (!is.null(bt_c)) round(values_vec(bt_c), 2) else NA_real_,
    btd_c08_c13_k = if (!is.null(btd1)) round(values_vec(btd1), 3) else NA_real_,
    btd_c13_c15_k = if (!is.null(btd2)) round(values_vec(btd2), 3) else NA_real_,
    cooling_rate_k_per_min = if (!is.null(cooling)) round(values_vec(cooling), 4) else NA_real_
  )
  utils::write.csv(df, path, row.names = FALSE, na = "", quote = FALSE, fileEncoding = "UTF-8")
  TRUE
}

# ---------------------------------------------------------------------------
# Compact numeric grid (machine consumption)
# ---------------------------------------------------------------------------

# Flatten a raster to a row-major vector (north -> south, then west -> east)
# rounded for the compact JSON. terra stores cells row by row starting at the
# north edge, which is exactly the required order, so no transpose is needed.
flat_values <- function(r, digits) {
  if (is.null(r)) return(NULL)
  v <- values_vec(r)
  if (is.null(v) || !length(v)) return(NULL)
  v <- round(v, digits)
  v[!is.na(v) & v == 0] <- 0  # normalise -0 so the JSON stays stable
  v
}

numeric_payload <- function(status, frame_time, bt_c, btd1, btd2, cooling,
                            cooling_info, glm_density = NULL,
                            glm_density_window_min = NULL) {
  bt_v <- flat_values(bt_c, 2)
  cooling_status <- if (!is.null(cooling_info$status)) cooling_info$status else "band_missing"
  density_ok <- !is.null(glm_density) && length(glm_density) == PY_NROW * PY_NCOL
  list(
    product = "goes19_numeric_grid",
    schema_version = NUMERIC_SCHEMA_VERSION,
    generated_utc = fmt_utc(Sys.time()),
    status = status,
    frame_utc = fmt_utc(frame_time),
    bbox = unname(PY_BBOX[c("xmin", "ymin", "xmax", "ymax")]),
    nx = PY_NCOL,
    ny = PY_NROW,
    n_cells = PY_NROW * PY_NCOL,
    crs = "EPSG:4326",
    order = "row-major: rows north to south, columns west to east",
    rounding = list(
      bt_c13_c = 2L, btd_c08_c13_k = 2L, btd_c13_c15_k = 2L,
      cooling_k_per_min = 3L, glm_flash_density = 3L
    ),
    units = list(
      bt_c13_c = "degC", btd_c08_c13_k = "K", btd_c13_c15_k = "K",
      cooling_k_per_min = "K min-1"
    ),
    null_representation = "JSON null marks an invalid, DQF-masked or missing cell",
    valid_definition = "1 when bt_c13_c is finite on the corrected grid, 0 otherwise",
    cooling_status = cooling_status,
    cooling_grid = if (!is.null(cooling_info$grid)) cooling_info$grid else NULL,
    previous_frame_utc = if (!is.null(cooling_info$previous_frame_utc)) {
      cooling_info$previous_frame_utc
    } else {
      NULL
    },
    bt_c13_c = bt_v,
    btd_c08_c13_k = flat_values(btd1, 2),
    btd_c13_c15_k = flat_values(btd2, 2),
    cooling_k_per_min = flat_values(cooling, 3),
    valid = if (is.null(bt_v)) NULL else as.integer(is.finite(bt_v)),
    fed = NULL,
    mfa = NULL,
    toe = NULL,
    glm_flash_density = if (!density_ok) NULL else as.numeric(glm_density),
    glm_flash_density_unit = "flashes per 10 min per cell",
    glm_flash_density_window_min = if (is.null(glm_density_window_min) ||
      !isTRUE(is.finite(glm_density_window_min))) {
      NULL
    } else {
      round(as.numeric(glm_density_window_min), 2)
    },
    glm_flash_density_note = "proxy from LCFA flash centroids; not FED/MFA/TOE",
    lightning_note = paste(
      "GLM-L2-LCFA carries event/group/flash records only; no gridded FED, MFA",
      "or TOE exists in this feed, so those fields are always null."
    )
  )
}

# Written atomically: the server may poll this file while R is still running.
write_numeric_grid <- function(out_dir, payload) {
  path <- file.path(out_dir, NUMERIC_FILENAME)
  tmp <- paste0(path, ".tmp")
  ok <- tryCatch({
    jsonlite::write_json(
      payload, tmp, auto_unbox = TRUE, pretty = FALSE,
      na = "null", null = "null", digits = NA
    )
    file.rename(tmp, path)
  }, error = function(e) {
    unlink(tmp)
    add_warning(sprintf(
      "numeric grid JSON could not be written: %s", conditionMessage(e)
    ))
    FALSE
  })
  if (!isTRUE(ok)) return(NULL)
  path
}

# ---------------------------------------------------------------------------
# Main ingestion
# ---------------------------------------------------------------------------

main <- function(cli) {
  out_dir <- cli$out_dir
  products_dir <- if (!is.null(cli$products_dir)) {
    cli$products_dir
  } else if (cli$out_dir_set) {
    file.path(out_dir, "products")
  } else {
    DEFAULT_PRODUCTS_DIR
  }
  dir.create(out_dir, recursive = TRUE, showWarnings = FALSE)
  dir.create(products_dir, recursive = TRUE, showWarnings = FALSE)

  template <- terra::rast(
    nrows = PY_NROW, ncols = PY_NCOL,
    ext = terra::ext(PY_BBOX["xmin"], PY_BBOX["xmax"], PY_BBOX["ymin"], PY_BBOX["ymax"]),
    crs = "EPSG:4326"
  )

  if (!cli$quiet) log_msg("GOES-19 products: scanning NOAA S3 (last %d h)...", cli$max_hours)

  keys <- collect_abi_candidates(cli$max_hours)
  if (!length(keys)) {
    add_warning("no ABI-L2-CMIPF C08/C13/C15 keys found")
    frame <- NULL
  } else {
    frame <- select_frame_keys(keys)
  }

  if (is.null(frame)) {
    payload <- list(
      product = "goes19_quantitative_products",
      schema_version = "1.0.0",
      generated_utc = fmt_utc(Sys.time()),
      status = "unavailable",
      frame_utc = NULL,
      bbox = unname(PY_BBOX[c("xmin", "ymin", "xmax", "ymax")]),
      warnings = as.list(unique(CTX$warnings))
    )
    json_path <- file.path(out_dir, "goes19_products_latest.json")
    jsonlite::write_json(
      payload, json_path, auto_unbox = TRUE, pretty = TRUE,
      na = "null", null = "null", digits = NA
    )
    # Keep the numeric contract fresh even when nothing usable was ingested:
    # arrays are null and status is "unavailable".
    num_path <- write_numeric_grid(out_dir, numeric_payload(
      status = "unavailable", frame_time = NULL,
      bt_c = NULL, btd1 = NULL, btd2 = NULL, cooling = NULL,
      cooling_info = list(
        status = "band_missing", grid = NULL, previous_frame_utc = NULL
      )
    ))
    log_msg("No usable ABI frame. Diagnostic JSON: %s", rel_path(json_path))
    if (!is.null(num_path)) {
      log_msg("Numeric grid JSON: %s", rel_path(num_path))
    }
    return(2L)
  }

  frame_time <- frame$reference_time
  frame_label <- format(frame_time, "%Y-%m-%d %H:%M:%SZ", tz = "UTC")
  if (!cli$quiet) log_msg("Reference frame: %s (%s)", frame_label, frame$reference_band)

  band_rasters <- list(C08 = NULL, C13 = NULL, C15 = NULL)
  band_info <- list()
  band_wavelength_um <- c(C08 = 6.2, C13 = 10.3, C15 = 12.3)
  for (nm in c("C08", "C13", "C15")) {
    info <- frame$bands[[nm]]
    if (is.null(info)) {
      add_warning(sprintf("%s unavailable for reference frame", nm))
      band_info[[nm]] <- list(
        status = "missing", key = NULL, scan_utc = NULL,
        wavelength_um = unname(band_wavelength_um[nm])
      )
      next
    }
    if (!cli$quiet) log_msg("Downloading %s: %s", nm, basename(info$key))
    path <- download_abi_key(info$key, cli$cache_dir)
    if (is.null(path)) {
      band_info[[nm]] <- list(
        status = "download_failed", key = basename(info$key),
        scan_utc = fmt_utc(info$scan_utc),
        wavelength_um = unname(band_wavelength_um[nm])
      )
      next
    }
    rd <- read_abi_band(path, template, PY_BBOX, nm)
    if (is.null(rd)) {
      band_info[[nm]] <- list(
        status = "read_failed", key = basename(info$key),
        scan_utc = fmt_utc(info$scan_utc),
        wavelength_um = unname(band_wavelength_um[nm])
      )
      next
    }
    band_rasters[[nm]] <- rd$raster
    band_info[[nm]] <- list(
      status = "ok",
      key = basename(info$key),
      scan_utc = fmt_utc(info$scan_utc),
      wavelength_um = unname(band_wavelength_um[nm]),
      delta_from_reference_s = round(info$delta_s, 1),
      bytes = unname(file.info(path)$size),
      n_total = rd$n_total,
      n_valid = sum(is.finite(values_vec(rd$raster))),
      dqf_masked_pixels = rd$n_dqf_bad,
      dqf_conditional_pixels = rd$n_dqf_conditional
    )
  }

  r13 <- band_rasters$C13
  r08 <- band_rasters$C08
  r15 <- band_rasters$C15

  bt13_c <- if (!is.null(r13)) r13 - 273.15 else NULL
  btd1 <- if (!is.null(r08) && !is.null(r13)) r08 - r13 else NULL
  btd2 <- if (!is.null(r13) && !is.null(r15)) r13 - r15 else NULL

  lonlat <- terra::crds(template)
  lon <- lonlat[, 1]
  lat <- lonlat[, 2]

  bt13_vals <- values_vec(bt13_c)
  par <- NULL
  bt13_corr <- NULL
  btd1_corr <- NULL
  btd2_corr <- NULL
  parallax_applied <- FALSE

  if (!is.null(bt13_vals) && any(is.finite(bt13_vals))) {
    par <- parallax_adjust(lon, lat, bt13_vals)
    bt13_corr <- shift_to_grid(template, par$lon, par$lat, bt13_vals)
    if (!is.null(btd1)) btd1_corr <- shift_to_grid(template, par$lon, par$lat, values_vec(btd1))
    if (!is.null(btd2)) btd2_corr <- shift_to_grid(template, par$lon, par$lat, values_vec(btd2))
    parallax_applied <- !is.null(bt13_corr)
  }
  if (!parallax_applied && !is.null(bt13_c)) {
    add_warning("parallax re-gridding failed; statistics fall back to apparent pixels")
    bt13_corr <- bt13_c
    btd1_corr <- btd1
    btd2_corr <- btd2
  }

  # Cooling rate: compare the current C13 grid with the most recent archived
  # frame from a previous scan. A stale archive is rejected rather than
  # reported as a multi-hour "cooling rate".
  cooling <- NULL
  cooling_info <- list(
    status = "band_missing",
    previous_frame_utc = NULL,
    previous_file = NULL,
    delta_t_minutes = NULL,
    source = NULL,
    grid = NULL
  )
  # dBT/dt is computed on the ABI fixed grid (apparent pixel coordinates).
  # Applying the parallax displacement before differencing would mix real
  # temperature change with horizontal advection of the cloud shield, so the
  # temporal derivative deliberately uses the stable apparent grid.
  current_grid <- bt13_c
  if (!is.null(current_grid)) {
    prev <- find_previous_grid(out_dir, frame_time, cli$max_cooling_minutes)
    if (is.null(prev)) {
      cooling_info$status <- "no_previous_frame"
    } else if (identical(prev$status, "stale_previous_frame")) {
      cooling_info$status <- "stale_previous_frame"
      add_warning(sprintf(
        "previous C13 grid is older than %.0f min; cooling rate set to null",
        cli$max_cooling_minutes
      ))
    } else if (identical(prev$status, "ok")) {
      prev_r <- read_grid(prev$path, template)
      if (is.null(prev_r)) {
        cooling_info$status <- "previous_grid_unreadable"
      } else {
        dt <- prev$delta_minutes
        cur_v <- values_vec(current_grid)
        prev_v <- values_vec(prev_r)
        cooling <- terra::rast(current_grid)
        terra::values(cooling) <- (cur_v - prev_v) / dt
        cooling_info <- list(
          status = "ok",
          previous_frame_utc = fmt_utc(prev$time),
          previous_file = basename(prev$path),
          delta_t_minutes = round(dt, 2),
          source = rel_path(prev$path)
        )
      }
    }
    # Archive the current frame only after the previous-frame comparison.
    grid_path <- archive_grid(current_grid, out_dir, frame_time)
    if (is.null(grid_path)) add_warning("could not archive current C13 grid")
  } else {
    grid_path <- NULL
  }
  cooling_info$grid <- if (is.null(current_grid)) {
    NULL
  } else {
    "apparent_fixed_grid"
  }
  cooling_info$note <- paste(
    "dBT/dt is computed on the ABI fixed grid before any parallax displacement,",
    "so the derivative is not contaminated by horizontal advection of cloud",
    "features between the two scans."
  )

  # Statistics: corrected and apparent, so the effect of parallax is auditable.
  bt_corr_vals <- values_vec(bt13_corr)
  btd1_corr_vals <- values_vec(btd1_corr)
  btd2_corr_vals <- values_vec(btd2_corr)
  cooling_vals <- values_vec(cooling)

  cooling_block <- if (!is.null(cooling_vals)) {
    stat_block(cooling_vals, "K min-1")
  } else {
    list(
      min = NULL, mean = NULL, max = NULL, sd = NULL,
      n_valid = 0L, n_total = terra::ncell(template), fraction_valid = 0,
      unit = "K min-1", status = if (identical(cooling_info$status, "ok")) {
        "no_valid_delta"
      } else {
        cooling_info$status
      }
    )
  }
  stats_corrected <- list(
    bt_c13_c = stat_block(bt_corr_vals, "degC", plausible = c(-110, 60)),
    btd_c08_c13_k = stat_block(btd1_corr_vals, "K"),
    btd_c13_c15_k = stat_block(btd2_corr_vals, "K"),
    cooling_rate_k_per_min = cooling_block
  )

  stats_apparent <- list(
    bt_c13_c = stat_block(values_vec(bt13_c), "degC", plausible = c(-110, 60)),
    btd_c08_c13_k = stat_block(values_vec(btd1), "K"),
    btd_c13_c15_k = stat_block(values_vec(btd2), "K")
  )

  frac_lt_m35 <- fraction_below(bt_corr_vals, -35)
  frac_lt_m52 <- fraction_below(bt_corr_vals, -52)
  frac_lt_m60 <- fraction_below(bt_corr_vals, -60)
  frac_lt_m70 <- fraction_below(bt_corr_vals, -70)

  disp <- if (!is.null(par)) par$disp_km[is.finite(bt13_vals)] else numeric(0)
  disp <- disp[is.finite(disp)]
  disp_shifted <- if (!is.null(par)) {
    par$disp_km[is.finite(bt13_vals) & par$z_m > 0]
  } else {
    numeric(0)
  }
  disp_shifted <- disp_shifted[is.finite(disp_shifted)]
  z_counts <- if (!is.null(par)) {
    list(
      z_0_km = sum(par$z_m == 0 & is.finite(bt13_vals)),
      z_8_km = sum(par$z_m == 8000 & is.finite(bt13_vals)),
      z_12_km = sum(par$z_m == 12000 & is.finite(bt13_vals))
    )
  } else {
    NULL
  }

  # GLM: the last ~2 minutes of LCFA records plus an explicit availability
  # record for FED/MFA/TOE. A GLM failure must not discard the ABI products.
  glm <- tryCatch(
    glm_summary(cli, template, PY_BBOX, frame_time),
    error = function(e) {
      add_warning(sprintf("GLM summary failed: %s", conditionMessage(e)))
      list(
        status = "error",
        files = NULL,
        window_utc = NULL,
        time_alignment = NULL,
        flash_count_bbox = NULL,
        flash_count_total = NULL,
        flash_rate_per_min_bbox = NULL,
        fed = NULL, mfa = NULL, toe = NULL,
        availability = list(
          fed = list(available = FALSE, variable = "flash_extent_density",
                     reason = "GLM summary failed"),
          mfa = list(available = FALSE, variable = "minimum_flash_area",
                     reason = "GLM summary failed"),
          toe = list(available = FALSE, variable = "total_optical_energy",
                     reason = "GLM summary failed")
        )
      )
    }
  )
  # The density array belongs to the numeric grid only; the summary schema
  # forbids extra members inside `glm`, so it is detached before serialisation.
  glm_density <- glm$flash_density
  glm_density_window_min <- glm$flash_density_window_min
  glm$flash_density <- NULL
  glm$flash_density_window_min <- NULL

  # Optional diagnostic outputs.
  png_path <- NULL
  csv_path <- NULL
  if (cli$figure) {
    png_path <- file.path(products_dir, "goes19_products_latest.png")
    if (!make_figure(png_path, bt13_corr, btd1_corr, btd2_corr, cooling, frame_label)) {
      add_warning("diagnostic PNG could not be written")
      png_path <- NULL
    }
  }
  if (cli$csv) {
    csv_path <- file.path(products_dir, "goes19_products_latest.csv")
    if (!tryCatch(
      write_products_csv(csv_path, template, bt13_corr, btd1_corr, btd2_corr, cooling),
      error = function(e) FALSE
    )) {
      add_warning("gridded CSV could not be written")
      csv_path <- NULL
    }
  }

  all_bands <- all(vapply(band_rasters, function(x) !is.null(x), logical(1)))
  status <- if (is.null(r13)) {
    "unavailable"
  } else if (!all_bands) {
    "partial"
  } else {
    "ok"
  }

  json_path <- file.path(out_dir, "goes19_products_latest.json")
  payload <- list(
    product = "goes19_quantitative_products",
    schema_version = "1.0.0",
    generated_utc = fmt_utc(Sys.time()),
    status = status,
    frame_utc = fmt_utc(frame_time),
    frame_label = frame_label,
    reference_band = frame$reference_band,
    bbox = unname(PY_BBOX[c("xmin", "ymin", "xmax", "ymax")]),
    grid = list(
      nrow = PY_NROW, ncol = PY_NCOL, crs = "EPSG:4326",
      resolution_deg = round(c(
        (PY_BBOX["xmax"] - PY_BBOX["xmin"]) / PY_NCOL,
        (PY_BBOX["ymax"] - PY_BBOX["ymin"]) / PY_NROW
      ), 5),
      resolution_km_approx = round(c(
        (PY_BBOX["xmax"] - PY_BBOX["xmin"]) / PY_NCOL * 111.32 *
          cos(mean(PY_BBOX[c("ymin", "ymax")]) * pi / 180),
        (PY_BBOX["ymax"] - PY_BBOX["ymin"]) / PY_NROW * 110.57
      ), 2)
    ),
    source = list(
      bucket = "s3://noaa-goes19",
      abi_product = "ABI-L2-CMIPF",
      glm_product = "GLM-L2-LCFA",
      licence = "public domain (NOAA)"
    ),
    bands = band_info,
    paths = list(
      json = rel_path(json_path),
      archive_grid = if (!is.null(grid_path)) rel_path(grid_path) else NULL,
      csv = if (!is.null(csv_path)) rel_path(csv_path) else NULL,
      png = if (!is.null(png_path)) rel_path(png_path) else NULL
    ),
    stats = stats_corrected,
    stats_apparent = stats_apparent,
    cloud_fractions = list(
      bt_lt_m35 = frac_lt_m35,
      bt_lt_m52 = frac_lt_m52,
      bt_lt_m60 = frac_lt_m60,
      bt_lt_m70 = frac_lt_m70
    ),
    parallax = list(
      applied = parallax_applied,
      method = "GOES-R PUG geostationary ellipsoid-ray intersection (goes_ll + parallax_correct)",
      lon_0_deg = GOES_LON0,
      satellite_height_m = GOES_HEIGHT_M,
      orbital_radius_m = GOES_HEIGHT_M + GRS80_A,
      height_approximation = list(
        bt_lt_m52_c = "12 km",
        bt_m52_to_m35_c = "8 km",
        bt_ge_m35_c = "0 km (no displacement)"
      ),
      mean_displacement_km = if (length(disp)) round(mean(disp), 2) else NULL,
      mean_displacement_shifted_km = if (length(disp_shifted)) round(mean(disp_shifted), 2) else NULL,
      p95_displacement_km = if (length(disp)) round(as.numeric(stats::quantile(disp, 0.95)), 2) else NULL,
      max_displacement_km = if (length(disp)) round(max(disp), 2) else NULL,
      n_shifted_gt_1km = sum(disp > 1, na.rm = TRUE),
      height_class_counts = z_counts,
      caveat = paste(
        "Cloud-top height is approximated from BT, not retrieved. The correction",
        "is valid only as an operational first guess and must not be used for",
        "quantitative cloud-height studies."
      )
    ),
    cooling = c(
      cooling_info,
      list(stats = stats_corrected$cooling_rate_k_per_min)
    ),
    glm = glm,
    warnings = as.list(unique(CTX$warnings))
  )

  jsonlite::write_json(
    payload, json_path, auto_unbox = TRUE, pretty = TRUE,
    na = "null", null = "null", digits = NA
  )

  # Compact flat numeric grid in a sibling file. Arrays are not repeated in the
  # summary, so the two files stay consistent by construction (same run, same
  # rasters).
  num_path <- write_numeric_grid(out_dir, numeric_payload(
    status = status, frame_time = frame_time,
    bt_c = bt13_corr, btd1 = btd1_corr, btd2 = btd2_corr,
    cooling = cooling, cooling_info = cooling_info,
    glm_density = glm_density,
    glm_density_window_min = glm_density_window_min
  ))

  if (!cli$quiet) {
    bt <- stats_corrected$bt_c13_c
    b1 <- stats_corrected$btd_c08_c13_k
    log_msg(
      "GOES-19 %s | BT C13 %s..%s degC | BTD C08-C13 %s..%s K | GLM flashes %s | status %s",
      frame_label,
      if (is.null(bt$min)) "NA" else bt$min,
      if (is.null(bt$max)) "NA" else bt$max,
      if (is.null(b1$min)) "NA" else b1$min,
      if (is.null(b1$max)) "NA" else b1$max,
      if (is.null(glm$flash_count_bbox)) "NA" else glm$flash_count_bbox,
      status
    )
    log_msg("JSON: %s", rel_path(json_path))
    if (!is.null(num_path)) log_msg("Numeric grid JSON: %s", rel_path(num_path))
  }

  if (status == "unavailable") 2L else 0L
}

# ---------------------------------------------------------------------------
# Offline self-test
# ---------------------------------------------------------------------------

run_selftest <- function() {
  checks <- 0L
  check <- function(name, cond) {
    if (!isTRUE(cond)) stop(sprintf("selftest FAILED: %s", name), call. = FALSE)
    checks <<- checks + 1L
    cat(sprintf("  ok  %s\n", name))
  }
  nearly <- function(a, b, tol = 1e-6) isTRUE(all.equal(as.numeric(a), as.numeric(b), tolerance = tol))

  cat("fetch_goes_products.R selftest\n")

  # S3 XML parsing.
  xml <- paste0(
    "<ListBucketResult><Contents><Key>ABI-L2-CMIPF/2026/346/01/",
    "OR_ABI-L2-CMIPF-M6C13_G19_s20263460150207_e20263460159521_c20263460159597.nc",
    "</Key></Contents><Contents><Key>GLM-L2-LCFA/2026/346/02/",
    "OR_GLM-L2-LCFA_G19_s20263460208400_e20263460209000_c20263460209016.nc",
    "</Key></Contents></ListBucketResult>"
  )
  k <- parse_s3_keys(xml)
  check("parse_s3_keys returns both keys", length(k) == 2L && grepl("M6C13", k[1]))
  px <- paste0(
    "<ListBucketResult><CommonPrefixes><Prefix>GLM-L2-LCFA/</Prefix>",
    "</CommonPrefixes></ListBucketResult>"
  )
  check("parse_s3_prefixes extracts CommonPrefixes", identical(parse_s3_prefixes(px), "GLM-L2-LCFA/"))

  # NetCDF header parsing: variable declarations, not dimensions/attributes.
  hdr <- c(
    "netcdf x {", "dimensions:",
    "\tnumber_of_flashes = UNLIMITED ;",
    "variables:",
    "\tfloat flash_lat(number_of_flashes) ;",
    "\t\tflash_lat:units = \"degrees_north\" ;",
    "\tshort event_lat(number_of_events) ;"
  )
  hv <- parse_ncdump_header_vars(hdr)
  check("parse_ncdump_header_vars extracts declared variables",
        all(c("flash_lat", "event_lat") %in% hv) &&
          !("number_of_flashes" %in% hv))

  # Scan-time decoding: 2026 day 345 23:00:20.7 UTC.
  key <- "ABI-L2-CMIPF/2026/345/23/OR_ABI-L2-CMIPF-M6C13_G19_s20263452300207_e20263452309515_c20263452309563.nc"
  ts <- scan_time_from_key(key)
  expected <- as.POSIXct("2026-12-11 23:00:20.7", tz = "UTC")
  check("scan_time_from_key decodes tenths of a second", nearly(as.numeric(ts), as.numeric(expected), 1e-6))

  # Geostationary geometry: nadir maps to the sub-satellite point.
  g0 <- goes_ll(0, 0)
  check("goes_ll(0,0) is the sub-satellite point",
        nearly(g0$lon[1], GOES_LON0, 1e-9) && nearly(g0$lat[1], 0, 1e-9))

  # A point east of nadir must have a positive scan angle and a longitude
  # east of the sub-satellite point.
  g1 <- goes_ll(0.05, -0.06)
  check("goes_ll maps positive x east and negative y south",
        g1$lon[1] > GOES_LON0 && g1$lat[1] < 0)

  # Parallax: zero height is a no-op; a 12 km top over Asuncion moves NW by
  # roughly 5-15 km.
  p0 <- parallax_correct(-25.3, -57.6, 0)
  check("parallax_correct is a no-op at z=0",
        nearly(p0["lat"], -25.3) && nearly(p0["lon"], -57.6))
  p1 <- parallax_correct(-25.3, -57.6, 12000)
  d1 <- haversine_km(-25.3, -57.6, p1["lat"], p1["lon"])
  check("parallax_correct moves a 12 km top northwest",
        p1["lat"] > -25.3 && p1["lon"] < -57.6 && d1 > 3 && d1 < 20)

  # Statistics.
  s <- stat_block(c(1, 2, 3, NA), "K")
  check("stat_block ignores NA and reports min/mean/max",
        s$min == 1 && s$mean == 2 && s$max == 3 && s$n_valid == 3L && s$n_total == 4L)
  s0 <- stat_block(c(NA_real_, NA_real_), "K")
  check("stat_block returns nulls when no valid data", is.null(s0$min) && s0$n_valid == 0L)
  check("fraction_below ignores NA", nearly(fraction_below(c(-60, -50, NA), -52), 0.5))
  check("fraction_below returns NULL for all-NA",
        is.null(fraction_below(c(NA_real_, NA_real_), -52)))

  # Cooling: a 2 K min-1 cooling over 10 min.
  cur <- c(250, 260, NA, 270)
  prev <- c(270, 280, 280, 290)
  cs <- cooling_stats(cur, prev, 10)
  check("cooling_stats computes (cur-prev)/dt",
        cs$mean == -2 && cs$n_valid == 3L && cs$unit == "K min-1")
  check("cooling_stats returns null for invalid dt",
        is.null(cooling_stats(cur, prev, 0)$mean))

  # Frame selection: three bands at the same scan plus an older frame.
  synth_keys <- c(
    "ABI-L2-CMIPF/2026/346/01/OR_ABI-L2-CMIPF-M6C13_G19_s20263460140207_e20263460149521_c20263460149573.nc",
    "ABI-L2-CMIPF/2026/346/01/OR_ABI-L2-CMIPF-M6C13_G19_s20263460150207_e20263460159521_c20263460159597.nc",
    "ABI-L2-CMIPF/2026/346/01/OR_ABI-L2-CMIPF-M6C08_G19_s20263460150207_e20263460159521_c20263460159597.nc",
    "ABI-L2-CMIPF/2026/346/01/OR_ABI-L2-CMIPF-M6C15_G19_s20263460150207_e20263460159521_c20263460159597.nc"
  )
  fr <- select_frame_keys(synth_keys)
  check("select_frame_keys chooses one frame across bands",
        !is.null(fr) && grepl("C13", fr$reference_key) &&
          grepl("C08", fr$bands$C08$key) && grepl("C15", fr$bands$C15$key) &&
          fr$bands$C08$delta_s == 0 && fr$bands$C15$delta_s == 0)

  # Parallax re-gridding: synthetic shifted points must fill a regular grid.
  tmpl <- terra::rast(
    nrows = 20, ncols = 20,
    ext = terra::ext(-60, -58, -26, -24), crs = "EPSG:4326"
  )
  xy <- terra::crds(tmpl)
  val <- xy[, 1] + xy[, 2]
  shifted <- shift_to_grid(tmpl, xy[, 1] - 0.05, xy[, 2] + 0.05, val, radius_deg = 0.2)
  check("shift_to_grid produces a populated raster",
        !is.null(shifted) && sum(is.finite(values_vec(shifted))) > 300)

  # Compact numeric grid: flat 165 x 165 arrays, row-major, null for missing.
  ord <- terra::rast(
    nrows = 2, ncols = 3,
    ext = terra::ext(PY_BBOX["xmin"], PY_BBOX["xmax"], PY_BBOX["ymin"], PY_BBOX["ymax"]),
    crs = "EPSG:4326"
  )
  terra::values(ord) <- c(1, 2, 3, 4, 5, 6)
  check("flat_values is row-major north to south",
        identical(as.numeric(flat_values(ord, 2)), c(1, 2, 3, 4, 5, 6)))

  full <- terra::rast(
    nrows = PY_NROW, ncols = PY_NCOL,
    ext = terra::ext(PY_BBOX["xmin"], PY_BBOX["xmax"], PY_BBOX["ymin"], PY_BBOX["ymax"]),
    crs = "EPSG:4326"
  )
  terra::values(full) <- ifelse(
    seq_len(terra::ncell(full)) %% 10L == 0L, NA_real_, -50
  )
  check("flat_values returns one value per cell",
        length(flat_values(full, 2)) == PY_NROW * PY_NCOL)

  np <- numeric_payload(
    "ok", as.POSIXct("2026-12-12 02:00:20", tz = "UTC"),
    full, full, full, NULL,
    list(status = "no_previous_frame", grid = "apparent_fixed_grid",
         previous_frame_utc = NULL)
  )
  check("numeric_payload arrays have nx*ny entries",
        length(np$bt_c13_c) == PY_NROW * PY_NCOL &&
          length(np$btd_c08_c13_k) == PY_NROW * PY_NCOL &&
          length(np$btd_c13_c15_k) == PY_NROW * PY_NCOL &&
          length(np$valid) == PY_NROW * PY_NCOL)
  check("numeric_payload cooling is null without a previous frame",
        is.null(np$cooling_k_per_min) &&
          identical(np$cooling_status, "no_previous_frame"))
  check("numeric_payload valid is a 0/1 mask matching the BT array",
        all(np$valid %in% c(0L, 1L)) &&
          sum(np$valid) == sum(is.finite(np$bt_c13_c)))
  check("numeric_payload keeps FED/MFA/TOE null",
        is.null(np$fed) && is.null(np$mfa) && is.null(np$toe))
  js <- jsonlite::toJSON(np, auto_unbox = TRUE, na = "null", null = "null", digits = NA)
  check("numeric_payload serialises with nulls instead of NA/NaN",
        !grepl("NaN|Inf|NA", js) && grepl('"valid":\\[', js))
  check("numeric_payload keeps the flash-density proxy null by default",
        is.null(np$glm_flash_density) &&
          identical(np$glm_flash_density_unit, "flashes per 10 min per cell") &&
          identical(np$glm_flash_density_note,
                    "proxy from LCFA flash centroids; not FED/MFA/TOE") &&
          grepl('"glm_flash_density":null', js))

  # Flash-density proxy: point counts on the same 165 x 165 row-major grid.
  empty_density <- glm_flash_density_grid(numeric(0), numeric(0), 10)
  check("glm_flash_density_grid is null when no flash was recorded",
        is.null(empty_density))
  check("glm_flash_density_grid is null for an unusable window",
        is.null(glm_flash_density_grid(-25, -57, NA_real_)) &&
          is.null(glm_flash_density_grid(-25, -57, 0)))
  check("glm_flash_density_grid is null when the records are incomplete",
        is.null(glm_flash_density_grid(-25, -57, 10, flash_read_status = "partial")))

  one_lat <- PY_BBOX["ymin"] + 0.25 * (PY_BBOX["ymax"] - PY_BBOX["ymin"])
  one_lon <- PY_BBOX["xmin"] + 0.25 * (PY_BBOX["xmax"] - PY_BBOX["xmin"])
  d1 <- glm_flash_density_grid(one_lat, one_lon, 10)
  # lat is at 75% of the way down the domain -> 1-based row 124; lon at 25%
  # across -> 1-based column 42; index = (124 - 1) * 165 + 42.
  one_idx <- (124L - 1L) * PY_NCOL + 42L
  check("glm_flash_density_grid keeps exactly nx*ny cells",
        length(d1) == PY_NROW * PY_NCOL)
  check("glm_flash_density_grid places one flash in its cell",
        nearly(sum(d1), 1) && nearly(d1[one_idx], 1) &&
          sum(d1 != 0) == 1L)
  check("glm_flash_density_grid normalises to 10-minute windows",
        nearly(sum(glm_flash_density_grid(one_lat, one_lon, 20)), 0.5) &&
          nearly(sum(glm_flash_density_grid(one_lat, one_lon, 5)), 2))
  d2 <- glm_flash_density_grid(c(one_lat, one_lat), c(one_lon, one_lon), 5)
  check("glm_flash_density_grid counts repeated cells before normalising",
        nearly(sum(d2), 4) && nearly(d2[one_idx], 4))
  check("glm_flash_density_grid drops centroids outside the bbox",
        is.null(glm_flash_density_grid(PY_BBOX["ymin"] - 1, one_lon, 10)))

  np2 <- numeric_payload(
    "ok", as.POSIXct("2026-12-12 02:00:20", tz = "UTC"),
    full, full, full, NULL,
    list(status = "no_previous_frame", grid = "apparent_fixed_grid",
         previous_frame_utc = NULL),
    glm_density = d1, glm_density_window_min = 10
  )
  check("numeric_payload carries a 165 x 165 flash-density array",
        length(np2$glm_flash_density) == PY_NROW * PY_NCOL &&
          nearly(sum(np2$glm_flash_density), 1) &&
          nearly(np2$glm_flash_density_window_min, 10))
  js2 <- jsonlite::toJSON(np2, auto_unbox = TRUE, na = "null", null = "null", digits = NA)
  check("numeric_payload serialises the flash-density array",
        grepl('"glm_flash_density":\\[', js2) &&
          !grepl("NaN|Inf", js2))

  # Previous-frame discovery accepts both the new 14-digit (seconds) and the
  # legacy 12-digit (minutes) archive names.
  td <- tempfile("goes_selftest_")
  dir.create(td)
  file.create(file.path(td, "goes19_c13_bt_apparent_20261212015020.tif"))
  pv <- find_previous_grid(
    td, as.POSIXct("2026-12-12 02:00:20", tz = "UTC"), 30
  )
  check("find_previous_grid parses second-resolution archive names",
        !is.null(pv) && identical(pv$status, "ok") &&
          abs(pv$delta_minutes - 10) < 0.05)
  unlink(td, recursive = TRUE)

  cat(sprintf("selftest: %d checks passed\n", checks))
  invisible(TRUE)
}

# ---------------------------------------------------------------------------
# Entry point
# ---------------------------------------------------------------------------

cli <- tryCatch(parse_args(commandArgs(trailingOnly = TRUE)),
                error = function(e) {
                  cat("ERROR:", conditionMessage(e), "\n", file = stderr())
                  usage()
                  quit(save = "no", status = 1L)
                })

if (cli$help) {
  usage()
  quit(save = "no", status = 0L)
}

if (cli$selftest) {
  ok <- tryCatch({
    run_selftest()
    TRUE
  }, error = function(e) {
    cat("selftest error:", conditionMessage(e), "\n", file = stderr())
    FALSE
  })
  quit(save = "no", status = if (isTRUE(ok)) 0L else 1L)
}

status <- tryCatch(main(cli), error = function(e) {
  cat("ERROR:", conditionMessage(e), "\n", file = stderr())
  1L
})
quit(save = "no", status = as.integer(status))
