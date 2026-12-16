#!/usr/bin/env Rscript
# Extract GLM-L2-LCFA lightning features for each W1 hindcast event.
# Uses ncdf4 when available, otherwise the ncdump CLI fallback.

suppressPackageStartupMessages({ library(jsonlite) })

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

read_glm_vars <- function(file, varnames) {
  out <- setNames(vector("list", length(varnames)), varnames)
  if (requireNamespace("ncdf4", quietly = TRUE)) {
    nc <- tryCatch(ncdf4::nc_open(file), error = function(e) NULL)
    if (!is.null(nc)) {
      on.exit(try(ncdf4::nc_close(nc), silent = TRUE), add = TRUE)
      for (v in varnames) {
        out[[v]] <- tryCatch(
          as.numeric(ncdf4::ncvar_get(nc, v)),
          error = function(e) numeric(0)
        )
      }
      return(out)
    }
  }
  if (!nzchar(Sys.which("ncdump"))) return(NULL)
  lines <- tryCatch(
    system2("ncdump", c("-v", paste(varnames, collapse = ","), shQuote(file)),
            stdout = TRUE, stderr = FALSE),
    error = function(e) NULL
  )
  if (is.null(lines)) return(NULL)
  st <- attr(lines, "status")
  if (!is.null(st) && !identical(as.integer(st), 0L)) return(NULL)
  for (v in varnames) out[[v]] <- parse_nc_vec(lines, v)
  out
}

haversine_km <- function(lat1, lon1, lat2, lon2) {
  r <- 6371.0
  dlat <- (lat2 - lat1) * pi / 180
  dlon <- (lon2 - lon1) * pi / 180
  a <- sin(dlat / 2)^2 + cos(lat1 * pi / 180) * cos(lat2 * pi / 180) * sin(dlon / 2)^2
  2 * r * asin(pmin(1, sqrt(a)))
}

selftest <- function() {
  stopifnot(abs(haversine_km(0, 0, 0, 1) - 111.195) < 0.1)
  stopifnot(haversine_km(-25.24, -57.52, -25.24, -57.52) == 0)
  vals <- parse_nc_vec(c("flash_lat = 1, 2, _;"), "flash_lat")
  stopifnot(identical(vals, c(1, 2)))
  cat("goes glm features selftest: OK\n")
  invisible(NULL)
}

main <- function() {
  args <- commandArgs(trailingOnly = TRUE)
  get_opt <- function(flag, default = NULL) {
    i <- match(flag, args)
    if (is.na(i)) return(default)
    if (i == length(args)) stop("missing value for ", flag, call. = FALSE)
    args[[i + 1]]
  }
  if ("--selftest" %in% args) {
    selftest()
    return(invisible(NULL))
  }
  raw_dir <- get_opt("--glm-raw-dir")
  out_path <- get_opt("--out")
  if (is.null(raw_dir) || is.null(out_path)) stop("--glm-raw-dir and --out are required", call. = FALSE)
  manifests <- sort(list.files(raw_dir, pattern = "^manifest\\.json$", recursive = TRUE, full.names = TRUE))
  if (!length(manifests)) stop("no manifests under ", raw_dir, call. = FALSE)
  rows <- vector("list", length(manifests))
  for (i in seq_along(manifests)) {
    path <- manifests[[i]]
    event_dir <- dirname(path)
    event_id <- basename(event_dir)
    m <- fromJSON(path, simplifyVector = TRUE)
    lat <- as.numeric(m$lat); lon <- as.numeric(m$lon)
    n_files <- 0L; total <- 0; c25 <- 0; c100 <- 0; energy <- 0; ok <- TRUE
    if (!identical(as.character(m$status), "ok")) ok <- FALSE
    if (ok && length(m$files)) {
      for (j in seq_len(nrow(m$files))) {
        fp <- file.path(event_dir, as.character(m$files$path[j]))
        if (!file.exists(fp)) { ok <- FALSE; break }
        vars <- read_glm_vars(fp, c("flash_lat", "flash_lon", "flash_energy"))
        if (is.null(vars)) { ok <- FALSE; break }
        n_files <- n_files + 1L
        la <- vars$flash_lat; lo <- vars$flash_lon; en <- vars$flash_energy
        if (!length(la) || !length(lo)) next
        nn <- min(length(la), length(lo))
        la <- la[seq_len(nn)]; lo <- lo[seq_len(nn)]
        if (length(en) < nn) en <- c(en, rep(NA_real_, nn - length(en))) else en <- en[seq_len(nn)]
        valid <- is.finite(la) & is.finite(lo) & la >= -90 & la <= 90 & lo >= -180 & lo <= 180
        if (!any(valid)) next
        la <- la[valid]; lo <- lo[valid]; en <- en[valid]
        d <- haversine_km(lat, lon, la, lo)
        total <- total + length(d)
        c25 <- c25 + sum(d <= 25)
        c100 <- c100 + sum(d <= 100)
        ein <- en[d <= 100 & is.finite(en)]
        energy <- energy + sum(ein)
      }
    }
    rows[[i]] <- data.frame(
      event_id = event_id,
      station_id = if (is.null(m$station_id)) NA_character_ else as.character(m$station_id),
      satellite = if (is.null(m$satellite)) NA_character_ else as.character(m$satellite),
      glm_status = if (ok) "ok" else "error",
      glm_n_files = n_files,
      glm_flash_count_total = if (ok) as.integer(total) else NA_integer_,
      glm_flash_count_25km = if (ok) as.integer(c25) else NA_integer_,
      glm_flash_count_100km = if (ok) as.integer(c100) else NA_integer_,
      glm_flash_energy_100km = if (ok) round(energy, 3) else NA_real_,
      glm_any_100km = if (ok) as.integer(c100 > 0) else NA_integer_,
      stringsAsFactors = FALSE
    )
  }
  out <- do.call(rbind, rows)
  dir.create(dirname(out_path), recursive = TRUE, showWarnings = FALSE)
  write.csv(out, out_path, row.names = FALSE, quote = TRUE, na = "")
  cat(sprintf("goes glm features: %d events (%d ok), %d flashes total -> %s\n",
              nrow(out), sum(out$glm_status == "ok"),
              sum(out$glm_flash_count_total, na.rm = TRUE), out_path))
}

main()
