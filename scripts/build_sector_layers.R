#!/usr/bin/env Rscript
# Build static sector-exposure layers from OpenStreetMap (ODbL):
#   * power_grid: proximity to power lines;
#   * road_mobility: proximity to the road network;
#   * outdoor_safety: fraction of open/recreational land.
#
# The output is a 165 x 165 JSON grid on the national display grid, with two
# windows (Asunción and Ciudad del Este). Cells outside the windows are null.
# These are exposure proxies, not calibrated vulnerability models and not a
# substitute for ANDE feeder data, traffic data or a municipal event registry.
#
# Usage
#   Rscript scripts/build_sector_layers.R --selftest
#   Rscript scripts/build_sector_layers.R --fetch
#   Rscript scripts/build_sector_layers.R --fetch --pbf /path/paraguay.osm.pbf
#
# Exit codes: 0 ok, 1 error, 2 bad CLI.

suppressPackageStartupMessages({
  library(jsonlite)
})

OUT_DEFAULT <- "datos/static/sector_layers.json"
PY_BBOX <- c(xmin = -63.5, ymin = -28.5, xmax = -53.5, ymax = -19.0)
PY_NROW <- 165L
PY_NCOL <- 165L
PBF_URL <- "https://download.geofabrik.de/south-america/paraguay-latest.osm.pbf"
WINDOWS <- list(
  asuncion = c(xmin = -57.9, ymin = -25.6, xmax = -57.2, ymax = -25.0),
  cde = c(xmin = -55.0, ymin = -25.8, xmax = -54.2, ymax = -25.2)
)

LAYERS <- list(
  power_grid = list(
    where = "other_tags LIKE '%power%'",
    layer = "lines",
    filter_regex = '"power"=>"(line|minor_line|cable)"',
    radius_m = 1000,
    label = "power-line proximity"
  ),
  road_mobility = list(
    where = "highway IS NOT NULL",
    layer = "lines",
    radius_m = 750,
    label = "road-network proximity"
  ),
  outdoor_safety = list(
    where = "leisure IS NOT NULL OR landuse IN ('grass','recreation_ground','village_green')",
    layer = "multipolygons",
    radius_m = 0,
    label = "open/recreational land fraction"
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
      cat("Usage: Rscript scripts/build_sector_layers.R [--selftest|--fetch] [--out FILE] [--pbf FILE]\n")
      quit(status = 0)
    } else {
      stop(sprintf("Unknown argument: %s", a), call. = FALSE)
    }
    i <- i + 1L
  }
  if (cli$selftest && cli$fetch) stop("--selftest cannot be combined with --fetch", call. = FALSE)
  cli
}

fmt_utc <- function(t) {
  format(as.POSIXct(t, origin = "1970-01-01", tz = "UTC"),
         "%Y-%m-%dT%H:%M:%SZ", tz = "UTC")
}

clamp01 <- function(x) pmin(1, pmax(0, x))

proximity_weight <- function(distance_m, radius_m) {
  if (!is.finite(radius_m) || radius_m <= 0) return(0)
  clamp01(exp(-distance_m / radius_m))
}

template_grid <- function() {
  terra::rast(
    nrows = PY_NROW, ncols = PY_NCOL,
    ext = terra::ext(PY_BBOX["xmin"], PY_BBOX["xmax"], PY_BBOX["ymin"], PY_BBOX["ymax"]),
    crs = "EPSG:4326"
  )
}

ensure_pbf <- function(td) {
  if (!is.null(cli$pbf)) {
    if (!file.exists(cli$pbf)) stop("--pbf file does not exist", call. = FALSE)
    return(cli$pbf)
  }
  dest <- file.path(td, "paraguay.osm.pbf")
  status <- system2("curl", c(
    "-sS", "-L", "--fail", "--max-time", "900", "-o", dest, PBF_URL
  ))
  if (!identical(status, 0L) || !file.exists(dest) || file.info(dest)$size < 1e7) {
    stop("OSM PBF download failed; pass --pbf FILE to reuse a local extract", call. = FALSE)
  }
  dest
}

extract_layer <- function(pbf, bbox, where, layer, name, td) {
  if (!nzchar(Sys.which("ogr2ogr"))) {
    stop("ogr2ogr is required for the OSM layers", call. = FALSE)
  }
  out <- file.path(td, paste0(name, "_", gsub("[^a-z0-9]+", "_", tolower(layer)), ".geojson"))
  status <- system2("ogr2ogr", c(
    "-f", "GeoJSON",
    "-spat", bbox["xmin"], bbox["ymin"], bbox["xmax"], bbox["ymax"],
    "-where", shQuote(where),
    out, pbf, layer
  ))
  if (!identical(status, 0L) || !file.exists(out)) {
    stop(sprintf("OSM extraction failed for %s/%s", name, layer), call. = FALSE)
  }
  out
}

rasterize_window <- function(pbf, bbox, spec, name, td, tpl) {
  geojson <- extract_layer(pbf, bbox, spec$where, spec$layer, name, td)
  features <- terra::vect(geojson)
  if (!is.null(spec$filter_regex) && terra::nrow(features) > 0) {
    tags <- as.character(terra::values(features)[["other_tags"]])
    keep <- grepl(spec$filter_regex, tags)
    features <- features[keep]
  }
  grid100 <- terra::rast(
    nrows = round((bbox["ymax"] - bbox["ymin"]) / 0.001),
    ncols = round((bbox["xmax"] - bbox["xmin"]) / 0.001),
    ext = terra::ext(bbox["xmin"], bbox["xmax"], bbox["ymin"], bbox["ymax"]),
    crs = "EPSG:4326"
  )
  if (terra::nrow(features) == 0) {
    return(rep(0, terra::ncell(tpl)))
  }
  if (spec$layer == "multipolygons") {
    mask <- terra::rasterize(features, grid100, field = 1, touches = TRUE)
    # Fraction of open land in ~1 km cells, then resample to the display grid.
    frac <- terra::aggregate(mask, fact = 10, fun = mean, na.rm = TRUE)
    out <- terra::resample(frac, tpl, method = "bilinear")
    v <- terra::values(out, mat = FALSE)
    v[!is.finite(v)] <- 0
    return(clamp01(v))
  }
  mask <- terra::rasterize(features, grid100, field = 1, touches = TRUE)
  dist <- terra::distance(mask)
  prox <- terra::ifel(is.finite(dist), exp(-dist / spec$radius_m), 0)
  out <- terra::resample(prox, tpl, method = "bilinear")
  v <- terra::values(out, mat = FALSE)
  v[!is.finite(v)] <- 0
  clamp01(v)
}

write_grid <- function(path, layers, stats) {
  payload <- list(
    product = "sector_layers",
    schema_version = "1.0.0",
    generated_utc = fmt_utc(Sys.time()),
    bbox = unname(PY_BBOX[c("xmin", "ymin", "xmax", "ymax")]),
    nx = PY_NCOL,
    ny = PY_NROW,
    order = "row-major: rows north to south, columns west to east",
    layers = lapply(layers, function(v) round(as.numeric(v), 3)),
    source = "OpenStreetMap (ODbL), Geofabrik Paraguay extract",
    method = paste(
      "power = exp(-distance/1000 m) to power lines;",
      "road = exp(-distance/750 m) to highways;",
      "outdoor = fraction of leisure/recreational land"
    ),
    windows = lapply(WINDOWS, unname),
    window_stats = stats,
    caveat = paste(
      "Static exposure proxies, not calibrated vulnerability;",
      "no ANDE feeder map, traffic data or municipal event registry."
    )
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
  check("proximity is 1 at zero distance", proximity_weight(0, 1000) == 1)
  check("proximity decays with distance", proximity_weight(1000, 1000) < proximity_weight(0, 1000))
  check("proximity is bounded", proximity_weight(1e9, 1000) >= 0 && proximity_weight(1e9, 1000) <= 1)
  check("zero radius returns zero", proximity_weight(0, 0) == 0)
  tpl <- template_grid()
  check("template is 165x165", terra::ncell(tpl) == PY_NROW * PY_NCOL)
  check("three sector layers are defined", length(LAYERS) == 3)
  check("power layer uses line proximity", LAYERS$power_grid$radius_m == 1000)
  check("power layer reads other_tags", grepl("other_tags", LAYERS$power_grid$where))
  check("road layer uses highways", grepl("highway", LAYERS$road_mobility$where))
  check("outdoor layer uses leisure", grepl("leisure", LAYERS$outdoor_safety$where))
  cat(sprintf("selftest: %d checks passed\n", checks))
  invisible(TRUE)
}

main <- function() {
  if (!requireNamespace("terra", quietly = TRUE)) stop("terra is required", call. = FALSE)
  td <- tempfile("sector_layers_")
  dir.create(td)
  on.exit(unlink(td, recursive = TRUE), add = TRUE)
  tpl <- template_grid()
  pbf <- ensure_pbf(td)

  layers <- setNames(lapply(names(LAYERS), function(layer_name) {
    best <- rep(NA_real_, terra::ncell(tpl))
    for (window_name in names(WINDOWS)) {
      w_bbox <- WINDOWS[[window_name]]
      v <- rasterize_window(pbf, w_bbox, LAYERS[[layer_name]], window_name, td, tpl)
      best <- ifelse(is.na(best), v, ifelse(is.na(v), best, pmax(best, v)))
    }
    # Mask to the windows; outside them the layer is null.
    in_window <- rep(FALSE, terra::ncell(tpl))
    coords <- terra::crds(tpl)
    for (window_name in names(WINDOWS)) {
      b <- WINDOWS[[window_name]]
      in_window <- in_window | (
        coords[, 1] >= b["xmin"] & coords[, 1] <= b["xmax"] &
          coords[, 2] >= b["ymin"] & coords[, 2] <= b["ymax"]
      )
    }
    best[!in_window] <- NA_real_
    best
  }), names(LAYERS))

  stats <- lapply(layers, function(v) {
    list(
      finite_cells = sum(is.finite(v)),
      min = if (any(is.finite(v))) min(v, na.rm = TRUE) else NA_real_,
      max = if (any(is.finite(v))) max(v, na.rm = TRUE) else NA_real_
    )
  })
  write_grid(cli$out, layers, stats)
  cat(sprintf("Sector layers: %d finite power cells, %d road cells, %d outdoor cells\n",
              sum(is.finite(layers$power_grid)),
              sum(is.finite(layers$road_mobility)),
              sum(is.finite(layers$outdoor_safety))))
  cat(sprintf("JSON: %s\n", cli$out))
  0L
}

cli <- parse_args(commandArgs(trailingOnly = TRUE))
if (sys.nframe() == 0) {
  if (cli$selftest) {
    run_selftest()
  } else {
    status <- tryCatch(main(), error = function(e) {
      cat("error:", conditionMessage(e), "\n", file = stderr())
      1L
    })
    quit(status = status)
  }
}
