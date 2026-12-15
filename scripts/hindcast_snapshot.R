#!/usr/bin/env Rscript
# Build an mvp_*.json snapshot from historical GFS GRIB files downloaded by
# scripts/hindcast_fetch.py. This reuses extract_frame() from fetch_nwp_gfs.R so
# the hindcast and the live pipeline share the same hazard definitions.
#
# Usage:
#   Rscript scripts/hindcast_snapshot.R \
#     --grib-dir datos/hindcast/raw/<event>/gfs \
#     --cycle-utc 2026-12-09T00:00:00Z \
#     --out datos/hindcast/snapshots/mvp_20261209T00_<event>.json \
#     --leads 0,1,2,3,6,12,18
#
# The snapshot contract is the one consumed by build_verification_dataset.R:
#   meta.generated_utc, meta.grid, meta.py_grid, frames, py_frames
#
# No value is invented: a missing lead or a decode failure is skipped and
# reported on stderr.

suppressPackageStartupMessages({
  library(terra)
  library(jsonlite)
})

script_path <- local({
  hit <- grep("^--file=", commandArgs(FALSE), value = TRUE)
  if (length(hit)) sub("^--file=", "", hit[1]) else "scripts/hindcast_snapshot.R"
})
source(file.path(dirname(script_path), "fetch_nwp_gfs.R"))

arg_value <- function(name, default = NULL) {
  args <- commandArgs(trailingOnly = TRUE)
  hit <- which(args == name)
  if (!length(hit)) return(default)
  if (hit[1] == length(args)) stop("Missing value for ", name, call. = FALSE)
  args[hit[1] + 1]
}

main <- function() {
  grib_dir <- arg_value("--grib-dir")
  cycle_utc <- arg_value("--cycle-utc")
  out_path <- arg_value("--out")
  leads_arg <- arg_value("--leads", "0,1,2,3,6,12,18")
  fields_arg <- arg_value("--fields", "")
  source_label <- arg_value(
    "--source",
    "NOAA GFS 0.25 AWS Open Data (hindcast; public domain)"
  )
  if (is.null(grib_dir) || is.null(cycle_utc) || is.null(out_path)) {
    stop("--grib-dir, --cycle-utc and --out are required", call. = FALSE)
  }
  if (!dir.exists(grib_dir)) stop("GRIB directory not found: ", grib_dir, call. = FALSE)

  leads <- suppressWarnings(as.integer(strsplit(leads_arg, ",", fixed = TRUE)[[1]]))
  leads <- sort(unique(leads[is.finite(leads) & leads >= 0]))
  if (!length(leads)) stop("No valid leads", call. = FALSE)

  sa_ext <- ext(-82, -34, -56, 13)
  py_ext <- ext(-63.5, -53.5, -28.5, -19.0)
  tmpl_sa <- rast(nrows = 138, ncols = 96, ext = sa_ext, crs = "EPSG:4326")
  tmpl_py <- rast(nrows = 165, ncols = 165, ext = py_ext, crs = "EPSG:4326")

  frames_sa <- list()
  frames_py <- list()
  skipped <- list()

  for (h in leads) {
    path <- file.path(grib_dir, sprintf("gfs_f%03d_selected.grib2", h))
    if (!file.exists(path)) {
      skipped[[length(skipped) + 1]] <- list(lead = h, reason = "grib_missing")
      next
    }
    r <- tryCatch(rast(path), error = function(e) NULL)
    if (is.null(r) || nlyr(r) == 0) {
      skipped[[length(skipped) + 1]] <- list(lead = h, reason = "grib_decode_failed")
      next
    }
    f_sa <- tryCatch(extract_frame(r, tmpl_sa), error = function(e) {
      skipped[[length(skipped) + 1]] <<- list(lead = h, reason = paste("extract_sa:", conditionMessage(e)))
      NULL
    })
    f_py <- tryCatch(extract_frame(r, tmpl_py), error = function(e) {
      skipped[[length(skipped) + 1]] <<- list(lead = h, reason = paste("extract_py:", conditionMessage(e)))
      NULL
    })
    if (!is.null(f_sa) && !is.null(f_py)) {
      if (nzchar(trimws(fields_arg))) {
        keep <- trimws(strsplit(fields_arg, ",", fixed = TRUE)[[1]])
        keep <- keep[nzchar(keep)]
        f_sa <- f_sa[intersect(names(f_sa), keep)]
        f_py <- f_py[intersect(names(f_py), keep)]
      }
      if (!length(f_sa) || !length(f_py)) {
        skipped[[length(skipped) + 1]] <- list(lead = h, reason = "requested_fields_absent")
        next
      }
      frames_sa[[as.character(h)]] <- f_sa
      frames_py[[as.character(h)]] <- f_py
    }
  }

  if (!length(frames_sa)) {
    stop("No lead could be decoded from ", grib_dir, call. = FALSE)
  }

  snapshot <- list(
    meta = list(
      product = "Ára Alert hindcast snapshot",
      generated_utc = cycle_utc,
      data_mode = "hindcast_gfs_aws",
      source = source_label,
      shadow_mode = TRUE,
      disclaimer = "NO OFICIAL — la autoridad competente es la DMH-DINAC.",
      forecast_hours = as.integer(names(frames_sa)),
      grid = list(bbox = c(-82, -56, -34, 13), nx = 96L, ny = 138L),
      py_grid = list(bbox = c(-63.5, -28.5, -53.5, -19.0), nx = 165L, ny = 165L),
      skipped_leads = skipped
    ),
    frames = frames_sa,
    py_frames = frames_py
  )

  dir.create(dirname(out_path), recursive = TRUE, showWarnings = FALSE)
  tmp <- paste0(out_path, ".tmp")
  write_json(snapshot, tmp, auto_unbox = TRUE, digits = 4, na = "null")
  file.rename(tmp, out_path)
  cat(sprintf(
    "hindcast snapshot: %s (%d leads: %s)\n",
    out_path, length(frames_sa), paste(names(frames_sa), collapse = ",")
  ))
  if (length(skipped)) {
    cat(sprintf("skipped leads: %d (see meta.skipped_leads)\n", length(skipped)))
  }
}

main()
