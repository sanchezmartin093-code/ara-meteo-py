#!/usr/bin/env Rscript
# Build local hydrological diagnostic layers for Asunción + Gran Asunción:
#   * HAND (height above nearest drainage, m)
#   * TWI (topographic wetness index)
#   * D8 upstream contributing area (ha)
#
# Inputs: SRTM 30 m (public domain); WhiteboxTools (MIT) hydro-conditioning:
# BreachDepressions -> D8Pointer -> D8FlowAccumulation -> ExtractStreams ->
# ElevationAboveStream + Slope/SCA/TWI. This is a terrain diagnostic, not a
# LiDAR survey or calibrated hydraulic model.
#
# Output: datos/static/raudal_hydro_gran_asuncion.json
#   product = raudal_hydro_local, 180x152 (~250 m) flat arrays
#
# Usage:
#   Rscript scripts/build_raudal_hydro_local.R --selftest
#   Rscript scripts/build_raudal_hydro_local.R --fetch [--out FILE]

suppressPackageStartupMessages({
  library(terra)
  library(jsonlite)
})

ROOT <- if (file.exists("config.yml")) "." else ".."
old_wd <- setwd(ROOT)
on.exit(setwd(old_wd), add = TRUE)

OUT_DEFAULT <- "datos/static/raudal_hydro_gran_asuncion.json"
BBOX <- c(xmin = -57.75, ymin = -25.52, xmax = -57.30, ymax = -25.14)
HYDRO_PAD <- 0.05
HYDRO_BBOX <- c(
  xmin = unname(BBOX["xmin"]) - HYDRO_PAD,
  ymin = unname(BBOX["ymin"]) - HYDRO_PAD,
  xmax = unname(BBOX["xmax"]) + HYDRO_PAD,
  ymax = unname(BBOX["ymax"]) + HYDRO_PAD
)
RES_DEG <- 0.0025
NX <- as.integer(round((BBOX["xmax"] - BBOX["xmin"]) / RES_DEG))
NY <- as.integer(round((BBOX["ymax"] - BBOX["ymin"]) / RES_DEG))
SRTM_TILE <- "S25W058"
SRTM_URL <- "https://s3.amazonaws.com/elevation-tiles-prod/skadi/S25/S25W058.hgt.gz"

args <- commandArgs(trailingOnly = TRUE)
cli <- list(selftest = "--selftest" %in% args, fetch = "--fetch" %in% args,
            out = OUT_DEFAULT)
value_of <- function(flag) {
  hit <- which(args == flag)
  if (!length(hit)) return(NULL)
  if (hit[1] == length(args)) stop("Missing value for ", flag, call. = FALSE)
  args[hit[1] + 1]
}
out_arg <- value_of("--out"); if (!is.null(out_arg)) cli$out <- out_arg
if (cli$selftest && cli$fetch) stop("--selftest cannot be combined with --fetch", call. = FALSE)

find_whitebox <- function() {
  candidates <- c(
    Sys.getenv("WHITEBOX_TOOLS", ""),
    "../../01_manuscritos/Raudales_AMA_PY/.tools/whitebox/whitebox_tools",
    ".tools/whitebox/whitebox_tools",
    path.expand("~/.local/bin/whitebox_tools"),
    Sys.which("whitebox_tools")
  )
  candidates <- candidates[nzchar(candidates) & file.exists(candidates)]
  if (!length(candidates)) {
    stop("WhiteboxTools not found; set WHITEBOX_TOOLS or run Raudales_AMA_PY setup_whitebox.sh",
         call. = FALSE)
  }
  candidates[[1]]
}

run_wbt <- function(wbt, wd, tool, wbt_args) {
  command <- c(paste0("-r=", tool), "-v", paste0("--wd=", wd), wbt_args)
  output <- system2(wbt, command, stdout = TRUE, stderr = TRUE)
  status <- attr(output, "status")
  if (!is.null(status) && status != 0) {
    stop(tool, " failed:\n", paste(output, collapse = "\n"), call. = FALSE)
  }
  invisible(output)
}

template_grid <- function() {
  terra::rast(
    nrows = NY, ncols = NX,
    xmin = unname(BBOX["xmin"]), xmax = unname(BBOX["xmax"]),
    ymin = unname(BBOX["ymin"]), ymax = unname(BBOX["ymax"]),
    crs = "EPSG:4326"
  )
}

fetch_srtm <- function(td) {
  gz <- file.path(td, paste0(SRTM_TILE, ".hgt.gz"))
  hgt <- file.path(td, paste0(SRTM_TILE, ".hgt"))
  status <- system2("curl", c("-sS", "-L", "--fail", "--max-time", "180",
                              "-o", gz, SRTM_URL))
  if (!identical(status, 0L) || !file.exists(gz)) stop("SRTM download failed", call. = FALSE)
  status <- system2("gunzip", c("-f", gz))
  if (!identical(status, 0L) || !file.exists(hgt)) stop("SRTM gunzip failed", call. = FALSE)
  hgt
}

raster_to_flat <- function(r, tpl) {
  out <- terra::project(r, tpl, method = "bilinear")
  v <- as.numeric(terra::values(out, mat = FALSE))
  v[!is.finite(v)] <- NA_real_
  v
}

stats_of <- function(v) {
  x <- v[is.finite(v)]
  if (!length(x)) return(list(n = 0L, min = NA_real_, median = NA_real_,
                              p95 = NA_real_, max = NA_real_))
  list(
    n = length(x),
    min = unname(round(min(x), 3)),
    median = unname(round(stats::median(x), 3)),
    p95 = unname(round(unname(stats::quantile(x, 0.95)), 3)),
    max = unname(round(max(x), 3))
  )
}

write_hydro <- function(path, flow_ha, hand, twi, meta) {
  payload <- c(
    list(
      product = "raudal_hydro_local",
      schema_version = "1.0.0",
      generated_utc = format(Sys.time(), "%Y-%m-%dT%H:%M:%SZ", tz = "UTC"),
      bbox = unname(BBOX[c("xmin", "ymin", "xmax", "ymax")]),
      nx = NX,
      ny = NY,
      res_deg = RES_DEG,
      approx_res_m = 250L,
      order = "row-major: rows north to south, columns west to east",
      flow_accum_ha = round(flow_ha, 2),
      hand_m = round(hand, 2),
      twi = round(twi, 2),
      source = paste(
        "SRTM 30 m (public domain);",
        "WhiteboxTools BreachDepressions/D8/HAND/TWI"
      ),
      method = paste(
        "D8 contributing area sampled at ~250 m; HAND and TWI from",
        "breached 30 m DEM with extracted streams at 100-cell threshold"
      ),
      caveat = paste(
        "Diagnostic terrain/hydrology layers, not a LiDAR survey, drainage",
        "cadastre or calibrated hydraulic model. Local SRTM coverage",
        "includes a 0.05 degree pad around the Gran Asunción output window."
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

selftest <- function() {
  tpl <- template_grid()
  stopifnot(terra::ncell(tpl) == NX * NY, NX == 180L, NY == 152L)
  stopifnot(all(is.finite(stats_of(c(1, 2, 3))$p95)))
  cat("raudal hydro local selftest: OK\n")
  invisible(NULL)
}

main <- function() {
  wbt <- find_whitebox()
  td <- tempfile("raudal_hydro_")
  dir.create(td)
  on.exit(unlink(td, recursive = TRUE), add = TRUE)

  cat("==> Local hydrology: Asunción + Gran Asunción\n")
  hgt <- fetch_srtm(td)
  dem <- terra::rast(hgt)
  terra::ext(dem) <- terra::ext(-58, -57, -26, -25)
  terra::crs(dem) <- "EPSG:4326"
  dem <- terra::crop(dem, terra::ext(
    unname(HYDRO_BBOX["xmin"]), unname(HYDRO_BBOX["xmax"]),
    unname(HYDRO_BBOX["ymin"]), unname(HYDRO_BBOX["ymax"])
  ))
  dem_utm <- terra::project(dem, "EPSG:32721", method = "bilinear")
  dem_path <- file.path(td, "dem_utm.tif")
  terra::writeRaster(dem_utm, dem_path, overwrite = TRUE)

  # Direct breach on the SRTM tile avoids FillBurn boundary artifacts seen on
  # a large UTM window; extracted D8 streams define HAND.
  run_wbt(wbt, td, "BreachDepressions",
          c("--dem=dem_utm.tif", "-o=dem_breached.tif", "--flat_increment=0.001"))
  run_wbt(wbt, td, "D8Pointer",
          c("--dem=dem_breached.tif", "-o=flow_pointer.tif", "--esri_pntr"))
  run_wbt(wbt, td, "D8FlowAccumulation",
          c("--input=flow_pointer.tif", "--pntr", "--esri_pntr",
            "--out_type=cells", "-o=flow_accum.tif"))
  run_wbt(wbt, td, "D8FlowAccumulation",
          c("--input=flow_pointer.tif", "--pntr", "--esri_pntr",
            "--out_type=specific catchment area", "-o=sca.tif"))
  run_wbt(wbt, td, "ExtractStreams",
          c("--flow_accum=flow_accum.tif", "-o=streams_raster.tif",
            "--threshold=100", "--zero_background"))
  run_wbt(wbt, td, "ElevationAboveStream",
          c("--dem=dem_breached.tif", "--streams=streams_raster.tif", "-o=hand.tif"))
  run_wbt(wbt, td, "Slope",
          c("--dem=dem_breached.tif", "-o=slope_rad.tif", "--units=radians"))
  run_wbt(wbt, td, "WetnessIndex",
          c("--sca=sca.tif", "--slope=slope_rad.tif", "-o=twi.tif"))

  tpl <- template_grid()
  fa <- terra::rast(file.path(td, "flow_accum.tif"))
  cell_area_ha <- prod(terra::res(dem_utm)) / 10000
  fa_ha <- fa * cell_area_ha
  hand <- terra::rast(file.path(td, "hand.tif"))
  twi <- terra::rast(file.path(td, "twi.tif"))

  flow_flat <- raster_to_flat(fa_ha, tpl)
  hand_flat <- raster_to_flat(hand, tpl)
  twi_flat <- raster_to_flat(twi, tpl)
  meta <- list(
    whitebox_tools = system2(wbt, "--version", stdout = TRUE)[1],
    stream_threshold_cells = 100L,
    cell_area_ha_30m = round(cell_area_ha, 5),
    window_stats = list(
      flow_accum_ha = stats_of(flow_flat),
      hand_m = stats_of(hand_flat),
      twi = stats_of(twi_flat)
    )
  )
  write_hydro(cli$out, flow_flat, hand_flat, twi_flat, meta)
  cat(sprintf("  ✓ %s (%d x %d)\n", cli$out, NX, NY))
  cat(sprintf("  flow accum ha p95 %.2f max %.2f; HAND p95 %.2f m; TWI p95 %.2f\n",
              meta$window_stats$flow_accum_ha$p95,
              meta$window_stats$flow_accum_ha$max,
              meta$window_stats$hand_m$p95,
              meta$window_stats$twi$p95))
  invisible(NULL)
}

if (cli$selftest) {
  selftest()
} else if (cli$fetch) {
  main()
} else {
  stop("Pass --selftest or --fetch", call. = FALSE)
}
