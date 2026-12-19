#!/usr/bin/env Rscript
# Build a 250 m local raudal susceptibility grid for Asunción + Gran Asunción.
#
# Inputs (same public sources as the national 165x165 grid):
#   * SRTM 30 m (public domain): slope and low-lying elevation
#   * ESA WorldCover 10 m 2021 (CC BY 4.0): built-up fraction (class 50)
#   * OpenStreetMap Paraguay extract (ODbL): waterway proximity
#
# Output: datos/static/raudal_susceptibility_gran_asuncion.json
#   product = raudal_susceptibility_local, ~250 m cells, flat row-major weight
#   (north -> south, west -> east), null outside built-up cells.
#
# Usage:
#   Rscript scripts/build_raudal_susceptibility_local.R --selftest
#   Rscript scripts/build_raudal_susceptibility_local.R --fetch
#   Rscript scripts/build_raudal_susceptibility_local.R --fetch --out /tmp/local.json

suppressPackageStartupMessages({
  library(jsonlite)
})

OUT_DEFAULT <- "datos/static/raudal_susceptibility_gran_asuncion.json"
BBOX <- c(xmin = -57.75, ymin = -25.52, xmax = -57.30, ymax = -25.14)
RES_DEG <- 0.0025 # ~250 m north-south; ~226 m east-west at -25.3
WC_TILE <- "S27W060"
SRTM_TILES <- c("S25W058")
PBF_URL <- "https://download.geofabrik.de/south-america/paraguay-latest.osm.pbf"
WC_BASE <- paste0(
  "https://esa-worldcover.s3.eu-central-1.amazonaws.com/v200/2021/map/",
  "ESA_WorldCover_10m_2021_v200_"
)

cli <- list(selftest = FALSE, fetch = FALSE, out = OUT_DEFAULT, pbf = NULL)
i <- 1L
args <- commandArgs(trailingOnly = TRUE)
while (i <= length(args)) {
  a <- args[[i]]
  if (a == "--selftest") {
    cli$selftest <- TRUE
  } else if (a == "--fetch") {
    cli$fetch <- TRUE
  } else if (a == "--out") {
    if (i == length(args)) stop("Missing value for --out", call. = FALSE)
    i <- i + 1L
    cli$out <- args[[i]]
  } else if (a == "--pbf") {
    if (i == length(args)) stop("Missing value for --pbf", call. = FALSE)
    i <- i + 1L
    cli$pbf <- args[[i]]
  } else if (a %in% c("-h", "--help")) {
    cat("Usage: Rscript scripts/build_raudal_susceptibility_local.R [--selftest|--fetch] [--out FILE] [--pbf FILE]\n")
    quit(status = 0)
  } else {
    stop(sprintf("Unknown argument: %s", a), call. = FALSE)
  }
  i <- i + 1L
}
if (cli$selftest && cli$fetch) {
  stop("--selftest cannot be combined with --fetch", call. = FALSE)
}

clamp01 <- function(x) pmin(1, pmax(0, x))
flatness <- function(slope_deg) clamp01(1 - slope_deg / 5)
low_lying <- function(elev_m) clamp01(1 - (elev_m - 40) / 80)
combine_susceptibility <- function(builtup, slope_deg, elev_m, water_proximity = 0) {
  (0.45 * clamp01(builtup) + 0.20 * flatness(slope_deg) +
     0.15 * low_lying(elev_m) + 0.20 * clamp01(water_proximity)) |> clamp01()
}

grid_nx <- function() as.integer(round((BBOX["xmax"] - BBOX["xmin"]) / RES_DEG))
grid_ny <- function() as.integer(round((BBOX["ymax"] - BBOX["ymin"]) / RES_DEG))

local_template <- function() {
  terra::rast(
    nrows = grid_ny(), ncols = grid_nx(),
    xmin = unname(BBOX["xmin"]), xmax = unname(BBOX["xmax"]),
    ymin = unname(BBOX["ymin"]), ymax = unname(BBOX["ymax"]),
    crs = "EPSG:4326"
  )
}

fetch_srtm_tile <- function(td, tile) {
  folder <- substr(tile, 1, 3)
  url <- sprintf("https://s3.amazonaws.com/elevation-tiles-prod/skadi/%s/%s.hgt.gz",
                 folder, tile)
  gz <- file.path(td, paste0(tile, ".hgt.gz"))
  hgt <- file.path(td, paste0(tile, ".hgt"))
  status <- system2("curl", c("-sS", "-L", "--fail", "--max-time", "180",
                              "-o", gz, url))
  if (!identical(status, 0L) || !file.exists(gz)) {
    stop(sprintf("SRTM download failed for %s", tile), call. = FALSE)
  }
  if (file.exists(hgt)) unlink(hgt)
  status <- system2("gunzip", c("-f", gz))
  if (!identical(status, 0L) || !file.exists(hgt)) {
    stop(sprintf("SRTM gunzip failed for %s", tile), call. = FALSE)
  }
  hgt
}

hgt_extent <- function(path) {
  base <- toupper(sub("\\.hgt$", "", basename(path)))
  m <- regmatches(base, regexec("^([NS])([0-9]{2})([EW])([0-9]{3})$", base))[[1]]
  if (length(m) != 5) stop(sprintf("Unrecognised SRTM tile name: %s", base), call. = FALSE)
  lat <- as.integer(m[3]) * if (m[2] == "S") -1 else 1
  lon <- as.integer(m[5]) * if (m[4] == "W") -1 else 1
  terra::ext(lon, lon + 1, lat - 1, lat)
}

load_dem <- function(paths) {
  out <- NULL
  for (p in paths) {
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
  status <- system2("curl", c("-sS", "-L", "--fail", "--max-time", "900",
                              "-o", dest, PBF_URL))
  if (!identical(status, 0L) || !file.exists(dest) || file.info(dest)$size < 1e7) {
    stop("OSM PBF download failed; pass --pbf FILE to reuse a local extract", call. = FALSE)
  }
  dest
}

water_proximity <- function(pbf, bbox, td, tpl) {
  if (!nzchar(Sys.which("ogr2ogr"))) {
    stop("ogr2ogr is required for the OSM waterways", call. = FALSE)
  }
  geojson <- file.path(td, "waterways_local.geojson")
  status <- system2("ogr2ogr", c(
    "-f", "GeoJSON",
    "-spat", unname(bbox["xmin"]), unname(bbox["ymin"]),
    unname(bbox["xmax"]), unname(bbox["ymax"]),
    "-where", shQuote("waterway IS NOT NULL"),
    geojson, pbf, "lines"
  ))
  if (!identical(status, 0L) || !file.exists(geojson)) {
    stop("OSM waterway extraction failed for local grid", call. = FALSE)
  }
  water <- terra::vect(geojson)
  if (terra::nrow(water) == 0) return(rep(0, terra::ncell(tpl)))
  grid100 <- terra::rast(
    nrows = as.integer(round((bbox["ymax"] - bbox["ymin"]) / 0.001)),
    ncols = as.integer(round((bbox["xmax"] - bbox["xmin"]) / 0.001)),
    ext = terra::ext(unname(bbox["xmin"]), unname(bbox["xmax"]),
                     unname(bbox["ymin"]), unname(bbox["ymax"])),
    crs = "EPSG:4326"
  )
  mask <- terra::rasterize(water, grid100, field = 1, touches = TRUE)
  dist <- terra::distance(mask)
  prox <- terra::ifel(is.finite(dist), exp(-dist / 1000), 0)
  out <- terra::resample(prox, tpl, method = "bilinear")
  v <- as.numeric(terra::values(out, mat = FALSE))
  v[!is.finite(v)] <- 0
  v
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
  check("low-lying is 1 at 40 m", low_lying(40) == 1)
  check("low-lying is 0 at 120 m", low_lying(120) == 0)
  check("susceptibility combines the four terms",
        abs(combine_susceptibility(0.5, 2, 60, 0) - 0.4575) < 1e-9)
  check("water proximity raises susceptibility",
        combine_susceptibility(0.5, 2, 60, 1) > combine_susceptibility(0.5, 2, 60, 0))
  check("susceptibility is bounded", combine_susceptibility(1, 0, 40, 1) == 1)
  tpl <- local_template()
  check("local template is 180x152 at 250 m",
        terra::ncell(tpl) == grid_nx() * grid_ny() && grid_nx() == 180L && grid_ny() == 152L)
  e <- hgt_extent("/tmp/S25W058.hgt")
  check("hgt_extent decodes S25W058", all(as.vector(e) == c(-58, -57, -26, -25)))
  cat(sprintf("selftest: %d checks passed\n", checks))
  invisible(TRUE)
}

write_local_grid <- function(path, weight, meta) {
  payload <- c(
    list(
      product = "raudal_susceptibility_local",
      schema_version = "1.0.0",
      generated_utc = format(Sys.time(), "%Y-%m-%dT%H:%M:%SZ", tz = "UTC"),
      bbox = unname(BBOX[c("xmin", "ymin", "xmax", "ymax")]),
      nx = grid_nx(),
      ny = grid_ny(),
      res_deg = RES_DEG,
      approx_res_m = 250L,
      order = "row-major: rows north to south, columns west to east",
      weight = round(as.numeric(weight), 3),
      source = paste(
        "SRTM 30 m (public domain) + ESA WorldCover 10 m 2021 (CC BY 4.0)",
        "+ OpenStreetMap waterways (ODbL)"
      ),
      method = "0.45 built-up + 0.20 flatness + 0.15 low-lying + 0.20 water proximity",
      caveat = paste(
        "Local 250 m static susceptibility for Asunción and Gran Asunción.",
        "Not a drainage/hydraulic model and not calibrated to observed raudales.",
        "Null cells fall back to the national 165x165 static grid and then the legacy Gaussian."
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

main <- function() {
  if (!requireNamespace("terra", quietly = TRUE)) {
    stop("terra is required for --fetch", call. = FALSE)
  }
  td <- tempfile("raudal_local_")
  dir.create(td)
  on.exit(unlink(td, recursive = TRUE), add = TRUE)

  tpl <- local_template()
  # WorldCover subset at ~100 m then aggregate to ~200 m and resample to 250 m.
  wc_path <- file.path(td, "worldcover_local.tif")
  # Use a slightly padded window to avoid edge nodata when resampling.
  pad <- 0.01
  wc_bbox <- c(
    xmin = unname(BBOX["xmin"]) - pad,
    ymin = unname(BBOX["ymin"]) - pad,
    xmax = unname(BBOX["xmax"]) + pad,
    ymax = unname(BBOX["ymax"]) + pad
  )
  wc_url <- paste0(WC_BASE, WC_TILE, "_Map.tif")
  status <- system2("gdal_translate", c(
    "-q",
    "-projwin", unname(wc_bbox["xmin"]), unname(wc_bbox["ymax"]),
    unname(wc_bbox["xmax"]), unname(wc_bbox["ymin"]),
    "-tr", "0.001", "0.001", "-r", "mode",
    paste0("/vsicurl/", wc_url), wc_path
  ))
  if (!identical(status, 0L) || !file.exists(wc_path) || file.info(wc_path)$size < 1e5) {
    stop("WorldCover local subset failed", call. = FALSE)
  }
  wc <- terra::rast(wc_path)
  built <- terra::ifel(wc == 50, 1, 0)
  built_200 <- terra::aggregate(built, fact = 2, fun = mean, na.rm = TRUE)

  pbf <- ensure_pbf(td)
  hgt <- fetch_srtm_tile(td, SRTM_TILES[1])
  dem <- load_dem(hgt)
  dem <- terra::crop(dem, terra::ext(
    unname(BBOX["xmin"] - pad), unname(BBOX["xmax"] + pad),
    unname(BBOX["ymin"] - pad), unname(BBOX["ymax"] + pad)
  ))
  slope <- terra::terrain(dem, v = "slope", unit = "degrees")
  slope_250 <- terra::aggregate(slope, fact = 8, fun = mean, na.rm = TRUE)
  elev_250 <- terra::aggregate(dem, fact = 8, fun = mean, na.rm = TRUE)

  b <- terra::resample(built_200, tpl, method = "bilinear")
  s <- terra::resample(slope_250, tpl, method = "bilinear")
  e <- terra::resample(elev_250, tpl, method = "bilinear")
  bv <- as.numeric(terra::values(b, mat = FALSE))
  sv <- as.numeric(terra::values(s, mat = FALSE))
  ev <- as.numeric(terra::values(e, mat = FALSE))
  bv[!is.finite(bv)] <- 0
  sv[!is.finite(sv)] <- 0
  ev[!is.finite(ev)] <- 0
  wv <- water_proximity(pbf, wc_bbox, td, tpl)
  susc <- combine_susceptibility(bv, sv, ev, wv)
  susc[!is.finite(bv) | bv < 0.02] <- NA_real_
  susc[!is.finite(susc)] <- NA_real_

  finite <- susc[is.finite(susc)]
  meta <- list(
    window_stats = list(
      built_up_cells = sum(is.finite(susc)),
      total_cells = terra::ncell(tpl),
      min = if (length(finite)) round(min(finite), 3) else NA_real_,
      max = if (length(finite)) round(max(finite), 3) else NA_real_,
      mean = if (length(finite)) round(mean(finite), 3) else NA_real_
    )
  )
  write_local_grid(cli$out, susc, meta)
  if (identical(cli$out, OUT_DEFAULT)) {
    web_dir <- file.path("web", "public", "data")
    dir.create(web_dir, recursive = TRUE, showWarnings = FALSE)
    file.copy(cli$out, file.path(web_dir, "raudal_susceptibility_gran_asuncion.json"),
              overwrite = TRUE)
  }
  cat(sprintf("Local susceptibility: %d built-up cells of %d, max %.3f\n",
              sum(is.finite(susc)), terra::ncell(tpl), max(susc, na.rm = TRUE)))
  cat(sprintf("JSON: %s\n", cli$out))
  0L
}

if (cli$selftest) {
  run_selftest()
} else if (cli$fetch) {
  status <- tryCatch(main(), error = function(e) {
    cat("error:", conditionMessage(e), "\n", file = stderr())
    1L
  })
  quit(status = status)
} else {
  stop("Pass --selftest or --fetch", call. = FALSE)
}
