#!/usr/bin/env Rscript
# Build a static raudal susceptibility grid for the Asunción metro from:
#   * SRTM 30 m (public domain): slope and low-lying terrain.
#   * ESA WorldCover 10 m 2021 (CC BY 4.0): built-up fraction (class 50).
#
# The output is a 165x165 JSON grid on the national display grid. Cells outside
# the metro window are null; the server falls back to `urban_basin_weight` and
# takes the maximum of the static grid and the fallback, so the static layer can
# only add susceptibility, never remove a known hotspot.
#
# Usage
#   Rscript scripts/build_raudal_susceptibility.R --selftest
#   Rscript scripts/build_raudal_susceptibility.R --fetch
#   Rscript scripts/build_raudal_susceptibility.R --fetch --out /tmp/susc.json
#
# Exit codes
#   0  artifact written
#   2  bad command line
#   1  unexpected error

suppressPackageStartupMessages({
  library(jsonlite)
})

OUT_DEFAULT <- "datos/static/raudal_susceptibility.json"
PY_BBOX <- c(xmin = -63.5, ymin = -28.5, xmax = -53.5, ymax = -19.0)
PY_NROW <- 165L
PY_NCOL <- 165L
WC_BASE <- paste0(
  "https://esa-worldcover.s3.eu-central-1.amazonaws.com/v200/2021/map/",
  "ESA_WorldCover_10m_2021_v200_"
)
PBF_URL <- "https://download.geofabrik.de/south-america/paraguay-latest.osm.pbf"
WINDOWS <- list(
  asuncion = list(
    bbox = c(xmin = -57.9, ymin = -25.6, xmax = -57.2, ymax = -25.0),
    srtm = c("S25W058", "S25W057"),
    wc_tile = "S27W060"
  ),
  cde = list(
    bbox = c(xmin = -55.0, ymin = -25.8, xmax = -54.2, ymax = -25.2),
    srtm = c("S25W055"),
    wc_tile = "S27W057"
  )
)

cli <- list(selftest = FALSE, fetch = FALSE, out = OUT_DEFAULT, pbf = NULL)

parse_args <- function(args) {
  i <- 1L
  while (i <= length(args)) {
    a <- args[[i]]
    if (a == "--selftest") {
      cli$selftest <<- TRUE
    } else if (a == "--fetch") {
      cli$fetch <<- TRUE
    } else if (a == "--out") {
      if (i == length(args)) stop("Missing value for --out", call. = FALSE)
      i <- i + 1L
      cli$out <<- args[[i]]
    } else if (a == "--pbf") {
      if (i == length(args)) stop("Missing value for --pbf", call. = FALSE)
      i <- i + 1L
      cli$pbf <<- args[[i]]
    } else if (a %in% c("-h", "--help")) {
      cat("Usage: Rscript scripts/build_raudal_susceptibility.R [--selftest|--fetch] [--out FILE] [--pbf FILE]\n")
      quit(status = 0)
    } else {
      stop(sprintf("Unknown argument: %s", a), call. = FALSE)
    }
    i <- i + 1L
  }
  if (cli$selftest && cli$fetch) {
    stop("--selftest cannot be combined with --fetch", call. = FALSE)
  }
  cli
}

fmt_utc <- function(t) {
  if (is.null(t) || !length(t) || !is.finite(as.numeric(t))) return(NULL)
  format(as.POSIXct(t, origin = "1970-01-01", tz = "UTC"),
         "%Y-%m-%dT%H:%M:%SZ", tz = "UTC")
}

clamp01 <- function(x) pmin(1, pmax(0, x))

flatness <- function(slope_deg) clamp01(1 - slope_deg / 5)

low_lying <- function(elev_m) clamp01(1 - (elev_m - 40) / 80)

combine_susceptibility <- function(builtup, slope_deg, elev_m, water_proximity = 0) {
  b <- clamp01(builtup)
  f <- flatness(slope_deg)
  l <- low_lying(elev_m)
  w <- clamp01(water_proximity)
  (0.45 * b + 0.20 * f + 0.15 * l + 0.20 * w) |> clamp01()
}

template_grid <- function() {
  terra::rast(
    nrows = PY_NROW, ncols = PY_NCOL,
    ext = terra::ext(PY_BBOX["xmin"], PY_BBOX["xmax"], PY_BBOX["ymin"], PY_BBOX["ymax"]),
    crs = "EPSG:4326"
  )
}

wc_url <- function(tile) paste0(WC_BASE, tile, "_Map.tif")

fetch_worldcover <- function(bbox, tile, dest) {
  if (!nzchar(Sys.which("gdal_translate"))) {
    stop("gdal_translate is required to subset the WorldCover COG", call. = FALSE)
  }
  args <- c(
    "-q",
    "-projwin", bbox["xmin"], bbox["ymax"], bbox["xmax"], bbox["ymin"],
    "-tr", "0.001", "0.001", "-r", "mode",
    paste0("/vsicurl/", wc_url(tile)), dest
  )
  status <- system2("gdal_translate", args)
  identical(status, 0L) && file.exists(dest) && file.info(dest)$size > 1e5
}

hgt_extent <- function(path) {
  base <- toupper(sub("\\.hgt$", "", basename(path)))
  m <- regmatches(base, regexec("^([NS])([0-9]{2})([EW])([0-9]{3})$", base))[[1]]
  if (length(m) != 5) stop(sprintf("Unrecognised SRTM tile name: %s", base), call. = FALSE)
  lat <- as.integer(m[3]) * if (m[2] == "S") -1 else 1
  lon <- as.integer(m[5]) * if (m[4] == "W") -1 else 1
  terra::ext(lon, lon + 1, lat - 1, lat)
}

fetch_srtm <- function(dir, tiles) {
  paths <- character(0)
  for (tile in tiles) {
    folder <- substr(tile, 1, 3)
    url <- sprintf("https://s3.amazonaws.com/elevation-tiles-prod/skadi/%s/%s.hgt.gz",
                   folder, tile)
    gz <- file.path(dir, paste0(tile, ".hgt.gz"))
    hgt <- file.path(dir, paste0(tile, ".hgt"))
    status <- system2("curl", c("-sS", "-L", "--fail", "--max-time", "120",
                                "-o", gz, url))
    if (identical(status, 0L) && file.exists(gz)) {
      if (file.exists(hgt)) unlink(hgt)
      status <- system2("gunzip", c("-f", gz))
      if (identical(status, 0L) && file.exists(hgt)) paths <- c(paths, hgt)
    }
  }
  paths
}

load_dem <- function(hgt_paths) {
  out <- NULL
  for (p in hgt_paths) {
    r <- terra::rast(p)
    terra::ext(r) <- hgt_extent(p)
    terra::crs(r) <- "EPSG:4326"
    out <- if (is.null(out)) r else terra::merge(out, r)
  }
  out
}

ensure_pbf <- function(td) {
  if (!is.null(cli$pbf)) {
    if (!file.exists(cli$pbf)) stop("--pbf file does not exist", call. = FALSE)
    return(cli$pbf)
  }
  dest <- file.path(td, "paraguay.osm.pbf")
  if (!nzchar(Sys.which("curl"))) stop("curl is required for the OSM extract", call. = FALSE)
  status <- system2("curl", c(
    "-sS", "-L", "--fail", "--max-time", "900", "-o", dest, PBF_URL
  ))
  if (!identical(status, 0L) || !file.exists(dest) || file.info(dest)$size < 1e7) {
    stop("OSM PBF download failed; pass --pbf FILE to reuse a local extract", call. = FALSE)
  }
  dest
}

water_proximity <- function(pbf, bbox, name, td, tpl) {
  if (!nzchar(Sys.which("ogr2ogr"))) {
    stop("ogr2ogr is required for the OSM waterways", call. = FALSE)
  }
  geojson <- file.path(td, paste0("waterways_", name, ".geojson"))
  status <- system2("ogr2ogr", c(
    "-f", "GeoJSON",
    "-spat", bbox["xmin"], bbox["ymin"], bbox["xmax"], bbox["ymax"],
    "-where", shQuote("waterway IS NOT NULL"),
    geojson, pbf, "lines"
  ))
  if (!identical(status, 0L) || !file.exists(geojson)) {
    stop(sprintf("OSM waterway extraction failed for %s", name), call. = FALSE)
  }
  water <- terra::vect(geojson)
  if (terra::nrow(water) == 0) return(rep(0, terra::ncell(tpl)))
  grid100 <- terra::rast(
    nrows = round((bbox["ymax"] - bbox["ymin"]) / 0.001),
    ncols = round((bbox["xmax"] - bbox["xmin"]) / 0.001),
    ext = terra::ext(bbox["xmin"], bbox["xmax"], bbox["ymin"], bbox["ymax"]),
    crs = "EPSG:4326"
  )
  mask <- terra::rasterize(water, grid100, field = 1, touches = TRUE)
  dist <- terra::distance(mask)
  prox <- terra::ifel(is.finite(dist), exp(-dist / 1000), 0)
  out <- terra::resample(prox, tpl, method = "bilinear")
  v <- terra::values(out, mat = FALSE)
  v[!is.finite(v)] <- 0
  v
}

write_grid <- function(path, weight, meta) {
  payload <- c(
    list(
      product = "raudal_susceptibility",
      schema_version = "1.0.0",
      generated_utc = fmt_utc(Sys.time()),
      bbox = unname(PY_BBOX[c("xmin", "ymin", "xmax", "ymax")]),
      nx = PY_NCOL,
      ny = PY_NROW,
      order = "row-major: rows north to south, columns west to east",
      weight = round(as.numeric(weight), 3),
      source = paste(
        "SRTM 30 m (public domain) + ESA WorldCover 10 m 2021 (CC BY 4.0)",
        "+ OpenStreetMap waterways (ODbL)"
      ),
      method = "0.45 built-up + 0.20 flatness + 0.15 low-lying + 0.20 water proximity",
      windows = lapply(WINDOWS, function(w) unname(w$bbox[c("xmin", "ymin", "xmax", "ymax")])),
      caveat = paste(
        "Static susceptibility, not a drainage model. Cells outside the static",
        "windows are null and the server falls back to urban_basin_weight."
      )
    ),
    meta
  )
  dir.create(dirname(path), recursive = TRUE, showWarnings = FALSE)
  tmp <- paste0(path, ".tmp")
  jsonlite::write_json(payload, tmp, auto_unbox = TRUE, pretty = FALSE,
                       na = "null", null = "null", digits = NA)
  file.rename(tmp, path)
}

run_selftest <- function() {
  checks <- 0L
  check <- function(name, cond) {
    if (!isTRUE(cond)) stop(sprintf("selftest FAILED: %s", name), call. = FALSE)
    checks <<- checks + 1L
    cat(sprintf("  ok  %s\n", name))
  }
  check("flatness is 1 on flat terrain", flatness(0) == 1)
  check("flatness is 0 at 5 degrees", flatness(5) == 0)
  check("flatness is clamped above 5 degrees", flatness(10) == 0)
  check("low-lying is 1 at 40 m", low_lying(40) == 1)
  check("low-lying is 0 at 120 m", low_lying(120) == 0)
  check("susceptibility combines the four terms",
        abs(combine_susceptibility(0.5, 2, 60, 0) - 0.4575) < 1e-9)
  check("water proximity raises susceptibility",
        combine_susceptibility(0.5, 2, 60, 1) > combine_susceptibility(0.5, 2, 60, 0))
  check("susceptibility is bounded", combine_susceptibility(1, 0, 40, 1) == 1)
  tpl <- template_grid()
  check("template is 165x165", terra::ncell(tpl) == PY_NROW * PY_NCOL)
  e <- hgt_extent("/tmp/S25W058.hgt")
  check("hgt_extent decodes S25W058",
        all(as.vector(e) == c(-58, -57, -26, -25)))
  check("wc_url builds the WorldCover tile URL",
        grepl("S27W060_Map.tif$", wc_url("S27W060")))
  cat(sprintf("selftest: %d checks passed\n", checks))
  invisible(TRUE)
}

main <- function() {
  if (!requireNamespace("terra", quietly = TRUE)) {
    stop("terra is required for --fetch", call. = FALSE)
  }
  td <- tempfile("raudal_static_")
  dir.create(td)
  on.exit(unlink(td, recursive = TRUE), add = TRUE)

  tpl <- template_grid()
  pbf <- ensure_pbf(td)
  best <- rep(NA_real_, terra::ncell(tpl))
  meta <- list()
  for (name in names(WINDOWS)) {
    w <- WINDOWS[[name]]
    wc_path <- file.path(td, paste0("worldcover_", name, ".tif"))
    if (!fetch_worldcover(w$bbox, w$wc_tile, wc_path)) {
      stop(sprintf("WorldCover subset failed for %s", name), call. = FALSE)
    }
    wc <- terra::rast(wc_path)
    built <- terra::ifel(wc == 50, 1, 0)
    built_1km <- terra::aggregate(built, fact = 10, fun = mean, na.rm = TRUE)

    hgt <- fetch_srtm(td, w$srtm)
    if (!length(hgt)) stop(sprintf("SRTM download failed for %s", name), call. = FALSE)
    dem <- load_dem(hgt)
    dem <- terra::crop(dem, terra::ext(w$bbox["xmin"], w$bbox["xmax"],
                                       w$bbox["ymin"], w$bbox["ymax"]))
    slope <- terra::terrain(dem, v = "slope", unit = "degrees")
    slope_1km <- terra::aggregate(slope, fact = 33, fun = mean, na.rm = TRUE)
    elev_1km <- terra::aggregate(dem, fact = 33, fun = mean, na.rm = TRUE)

    b <- terra::resample(built_1km, tpl, method = "bilinear")
    s <- terra::resample(slope_1km, tpl, method = "bilinear")
    e <- terra::resample(elev_1km, tpl, method = "bilinear")
    bv <- terra::values(b, mat = FALSE)
    sv <- terra::values(s, mat = FALSE)
    ev <- terra::values(e, mat = FALSE)
    wv <- water_proximity(pbf, w$bbox, name, td, tpl)
    susc <- combine_susceptibility(bv, sv, ev, wv)
    # Only built-up cells receive a static value; rural cells fall back to the
    # core urban weight instead of inheriting a flat-and-low score.
    susc[!is.finite(bv) | bv < 0.02] <- NA_real_
    susc[!is.finite(susc)] <- NA_real_
    best <- ifelse(is.na(best), susc, ifelse(is.na(susc), best, pmax(best, susc)))
    meta[[name]] <- list(
      builtup_fraction = round(bv, 3),
      slope_deg = round(sv, 2),
      elevation_m = round(ev, 1),
      water_proximity = round(wv, 3)
    )
  }

  write_grid(cli$out, best, list(window_stats = meta))
  cat(sprintf("Static susceptibility: %d finite cells, max %.3f\n",
              sum(is.finite(best)), max(best, na.rm = TRUE)))
  cat(sprintf("JSON: %s\n", cli$out))
  0L
}

cli <- parse_args(commandArgs(trailingOnly = TRUE))
if (cli$selftest) {
  run_selftest()
} else {
  status <- tryCatch(main(), error = function(e) {
    cat("error:", conditionMessage(e), "\n", file = stderr())
    1L
  })
  quit(status = status)
}
