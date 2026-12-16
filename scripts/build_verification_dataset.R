#!/usr/bin/env Rscript
# Build a verification dataset for Ára Alert.
#
# Converts archived forecast snapshots (datos/archive/snapshots/mvp_*.json)
# plus station observations into the event-level CSV consumed by
# scripts/verify_forecasts.R:
#
#   event_id, regime, lead_window, forecast_prob, observed
#
# The script never invents truth. If no snapshot, no frame, no grid cell or no
# valid probability is available, the observation (or that lead window) is
# skipped and the reason is written to the audit JSON.
#
# Usage:
#   Rscript scripts/build_verification_dataset.R \
#     --snapshots-dir datos/archive/snapshots \
#     --observations datos/processed/station_observations.csv \
#     --out datos/outputs/verification_dataset.csv \
#     --audit-out datos/outputs/verification_dataset_audit.json
#
#   Rscript scripts/build_verification_dataset.R --selftest
#
# See docs/VERIFICATION_DATASET.md for the full contract and limitations.

suppressPackageStartupMessages({
  library(jsonlite)
})

LEAD_WINDOWS <- c("0-30min", "30-120min", "2-6h", "6-18h")
HAZARD_FIELDS <- c("storm", "wind_gust", "rain", "hail_proxy", "flash_flood")
SCHEMA_ID <- "ara-alert/verification-dataset/v1"
CATALOG_DEFAULT <- "datos/static/verification_catalog/verification_cells.csv"
SPLIT_LEVELS <- c("train", "validation", "test")

# ---------------------------------------------------------------------------
# CLI helpers
# ---------------------------------------------------------------------------

arg_value <- function(name, default = NULL) {
  args <- commandArgs(trailingOnly = TRUE)
  hit <- which(args == name)
  if (length(hit) == 0) return(default)
  if (hit[1] == length(args)) stop("Missing value for ", name, call. = FALSE)
  args[hit[1] + 1]
}

has_flag <- function(name) name %in% commandArgs(trailingOnly = TRUE)

# ---------------------------------------------------------------------------
# Time helpers (everything is UTC)
# ---------------------------------------------------------------------------

parse_utc <- function(x) {
  n <- length(x)
  out <- as.POSIXct(rep(NA_real_, n), origin = "1970-01-01", tz = "UTC")
  if (n == 0) return(out)

  y <- trimws(as.character(x))
  y[is.na(x)] <- NA_character_
  y <- sub("Z$", "+0000", y)
  y <- sub("([+-][0-9]{2}):([0-9]{2})$", "\\1\\2", y)

  formats <- c(
    "%Y-%m-%dT%H:%M:%OS%z", "%Y-%m-%d %H:%M:%OS%z",
    "%Y-%m-%dT%H:%M:%OS", "%Y-%m-%d %H:%M:%OS"
  )
  for (fmt in formats) {
    idx <- is.na(out) & !is.na(y) & nzchar(y)
    if (!any(idx)) break
    parsed <- suppressWarnings(as.POSIXct(y[idx], format = fmt, tz = "UTC"))
    out[idx] <- parsed
  }
  out
}

format_utc <- function(t) {
  if (length(t) == 0 || is.na(t[1])) return(NA_character_)
  format(t[1], "%Y-%m-%dT%H:%M:%SZ", tz = "UTC")
}

round_down_utc <- function(t, minutes) {
  step <- as.numeric(minutes) * 60
  as.POSIXct(floor(as.numeric(t) / step) * step,
             origin = "1970-01-01", tz = "UTC")
}

snapshot_time_from_name <- function(path) {
  b <- basename(path)
  m <- regmatches(b, regexec("^mvp_([0-9]{8})_([0-9]{6})Z\\.json(\\.gz)?$", b))[[1]]
  if (length(m) < 3) return(as.POSIXct(NA))
  parse_utc(sprintf("%s-%s-%sT%s:%s:%sZ",
                    substr(m[2], 1, 4), substr(m[2], 5, 6), substr(m[2], 7, 8),
                    substr(m[3], 1, 2), substr(m[3], 3, 4), substr(m[3], 5, 6)))
}

lead_window_for_hour <- function(h) {
  if (length(h) == 0 || is.na(h) || !is.finite(h) || h < 0 || h > 18) {
    return(NA_character_)
  }
  if (h < 0.5) return("0-30min")
  if (h < 2) return("30-120min")
  if (h < 6) return("2-6h")
  "6-18h"
}

sanitize_id <- function(x) {
  x <- tolower(iconv(as.character(x), to = "ASCII//TRANSLIT"))
  x[is.na(x)] <- "unknown"
  x <- gsub("[^a-z0-9]+", "_", x)
  x <- gsub("^_+|_+$", "", x)
  ifelse(nzchar(x), x, "unknown")
}

# ---------------------------------------------------------------------------
# Hashing (SHA-256, with graceful fallbacks)
# ---------------------------------------------------------------------------

sha256_file <- function(path) {
  if (requireNamespace("digest", quietly = TRUE)) {
    return(digest::digest(path, algo = "sha256", file = TRUE))
  }
  if (nzchar(Sys.which("shasum"))) {
    out <- suppressWarnings(system2("shasum", c("-a", "256", shQuote(path)),
                                    stdout = TRUE, stderr = FALSE))
    if (length(out) && nzchar(out[1])) return(strsplit(out[1], " ")[[1]][1])
  }
  if (nzchar(Sys.which("openssl"))) {
    out <- suppressWarnings(system2("openssl", c("dgst", "-sha256", shQuote(path)),
                                    stdout = TRUE, stderr = FALSE))
    if (length(out) && nzchar(out[1])) {
      return(sub("^.*= ", "", out[1]))
    }
  }
  NA_character_
}

sha256_text <- function(text) {
  if (requireNamespace("digest", quietly = TRUE)) {
    return(digest::digest(text, algo = "sha256", serialize = FALSE))
  }
  if (requireNamespace("openssl", quietly = TRUE)) {
    return(as.character(openssl::sha256(charToRaw(text))))
  }
  NA_character_
}

# ---------------------------------------------------------------------------
# Snapshot reading
# ---------------------------------------------------------------------------

grid_from_meta <- function(meta, key) {
  g <- meta[[key]]
  if (is.null(g)) return(NULL)
  bbox <- suppressWarnings(as.numeric(g$bbox))
  nx <- suppressWarnings(as.integer(g$nx))
  ny <- suppressWarnings(as.integer(g$ny))
  if (length(bbox) != 4 || anyNA(bbox) || anyNA(c(nx, ny))) return(NULL)
  if (nx < 2 || ny < 2) return(NULL)
  if (!(bbox[3] > bbox[1] && bbox[4] > bbox[2])) return(NULL)
  list(
    bbox = bbox,
    nx = nx,
    ny = ny,
    dlon = (bbox[3] - bbox[1]) / (nx - 1),
    dlat = (bbox[4] - bbox[2]) / (ny - 1)
  )
}

frame_has_grid_shape <- function(frames, grid) {
  if (is.null(frames) || !is.list(frames) || !length(frames)) return(FALSE)
  any(vapply(frames, function(fr) {
    if (!is.list(fr)) return(FALSE)
    any(vapply(fr, function(v) {
      is.numeric(v) && length(v) == grid$nx * grid$ny
    }, logical(1)))
  }, logical(1)))
}

extract_frames <- function(frames, field, grid) {
  out <- list()
  if (is.null(frames) || !is.list(frames)) return(out)
  for (nm in names(frames)) {
    h <- suppressWarnings(as.numeric(nm))
    if (!is.finite(h) || h < 0) next
    fr <- frames[[nm]]
    if (is.null(fr) || !is.list(fr)) next
    v <- fr[[field]]
    out[[as.character(h)]] <- list(
      values = if (is.null(v)) NULL else suppressWarnings(as.numeric(v))
    )
  }
  out
}

read_snapshot_json <- function(path) {
  if (grepl("\\.gz$", path)) {
    fromJSON(gzfile(path), simplifyVector = TRUE)
  } else {
    fromJSON(path, simplifyVector = TRUE)
  }
}

prepare_snapshot <- function(path, field) {
  js <- tryCatch(
    read_snapshot_json(path),
    error = function(e) NULL
  )
  if (is.null(js) || is.null(js$meta) || is.null(js$frames)) {
    return(list(ok = FALSE, path = path, reason = "unreadable_or_missing_frames"))
  }

  meta <- js$meta
  issue <- if (!is.null(meta$generated_utc)) {
    parse_utc(meta$generated_utc[1])
  } else {
    as.POSIXct(NA)
  }
  if (length(issue) == 0 || is.na(issue)) {
    issue <- snapshot_time_from_name(path)
  }
  if (length(issue) == 0 || is.na(issue)) {
    return(list(ok = FALSE, path = path, reason = "missing_issue_time"))
  }

  grid_sa <- grid_from_meta(meta, "grid")
  grid_py <- grid_from_meta(meta, "py_grid")

  use_py <- !is.null(js$py_frames) && length(js$py_frames) > 0 &&
    !is.null(grid_py) && frame_has_grid_shape(js$py_frames, grid_py)

  if (use_py) {
    grid <- grid_py
    frames_raw <- js$py_frames
    grid_source <- "py_frames"
  } else {
    grid <- grid_sa
    frames_raw <- js$frames
    grid_source <- "frames"
  }

  if (is.null(grid)) {
    return(list(ok = FALSE, path = path, reason = "missing_grid_metadata"))
  }

  frames <- extract_frames(frames_raw, field, grid)
  if (!length(frames)) {
    return(list(ok = FALSE, path = path, reason = "no_usable_frames"))
  }

  list(
    ok = TRUE,
    path = path,
    issue = issue,
    grid = grid,
    grid_source = grid_source,
    frames = frames
  )
}

load_snapshots <- function(dir, field) {
  if (!dir.exists(dir)) {
    return(list(ok = list(), failed = list(), files = character(0)))
  }
  files <- list.files(dir, pattern = "^mvp_.*\\.json(\\.gz)?$", full.names = TRUE)
  if (!length(files)) {
    # Be permissive with a directory that uses another prefix.
    files <- list.files(dir, pattern = "\\.json(\\.gz)?$", full.names = TRUE)
  }
  files <- sort(files)

  ok <- list()
  failed <- list()
  audit <- list()

  for (p in files) {
    snap <- prepare_snapshot(p, field)
    entry <- list(
      file = basename(p),
      sha256 = sha256_file(p),
      bytes = unname(file.size(p))
    )
    if (isTRUE(snap$ok)) {
      entry$status <- "ok"
      entry$issue_utc <- format_utc(snap$issue)
      entry$grid_source <- snap$grid_source
      entry$frames <- sort(as.numeric(names(snap$frames)))
      ok[[length(ok) + 1]] <- snap
    } else {
      entry$status <- "failed"
      entry$reason <- snap$reason
      failed[[length(failed) + 1]] <- snap
    }
    audit[[length(audit) + 1]] <- entry
  }

  list(ok = ok, failed = failed, files = files, audit = audit)
}

# ---------------------------------------------------------------------------
# Observations
# ---------------------------------------------------------------------------

read_observations <- function(path) {
  if (!file.exists(path)) {
    stop("Observations file not found: ", path, call. = FALSE)
  }
  df <- tryCatch(
    read.csv(path, stringsAsFactors = FALSE, check.names = FALSE,
             fileEncoding = "UTF-8"),
    error = function(e) stop("Cannot read observations CSV: ", conditionMessage(e),
                             call. = FALSE)
  )
  if (ncol(df) > 0) names(df)[1] <- sub("^\ufeff", "", names(df)[1])

  required <- c("station_id", "observed_at_utc", "lat", "lon", "observed")
  missing <- setdiff(required, names(df))
  if (length(missing)) {
    stop("Missing observation columns: ", paste(missing, collapse = ", "),
         call. = FALSE)
  }

  n <- nrow(df)
  out <- data.frame(
    station_id = trimws(as.character(df$station_id)),
    observed_at_utc = trimws(as.character(df$observed_at_utc)),
    lat = suppressWarnings(as.numeric(df$lat)),
    lon = suppressWarnings(as.numeric(df$lon)),
    observed = suppressWarnings(as.numeric(df$observed)),
    regime = if ("regime" %in% names(df)) {
      trimws(as.character(df$regime))
    } else {
      rep(NA_character_, n)
    },
    quality_flag = if ("quality_flag" %in% names(df)) {
      tolower(trimws(as.character(df$quality_flag)))
    } else {
      rep(NA_character_, n)
    },
    impact_level = if ("impact_level" %in% names(df)) {
      tolower(trimws(as.character(df$impact_level)))
    } else {
      rep(NA_character_, n)
    },
    stringsAsFactors = FALSE
  )
  out$row <- seq_len(n)
  out$time <- parse_utc(out$observed_at_utc)

  allowed_impact <- c("low", "moderate", "high", "extreme")
  bad_impact <- !is.na(out$impact_level) & out$impact_level != "" &
    !out$impact_level %in% allowed_impact
  if (any(bad_impact)) {
    stop("impact_level must be low/moderate/high/extreme; invalid rows: ",
         paste(utils::head(out$row[bad_impact], 10), collapse = ", "),
         call. = FALSE)
  }

  bad_observed <- is.na(out$observed) | !(out$observed %in% c(0, 1))
  if (any(bad_observed)) {
    stop("observed must be 0/1; invalid observation rows: ",
         paste(utils::head(out$row[bad_observed], 10), collapse = ", "),
         call. = FALSE)
  }
  out$observed <- as.integer(out$observed)
  out
}

# ---------------------------------------------------------------------------
# Verification catalog join and event-level split
# ---------------------------------------------------------------------------

read_catalog <- function(path) {
  if (is.null(path) || !nzchar(path) || !file.exists(path)) return(NULL)
  df <- tryCatch(
    read.csv(path, stringsAsFactors = FALSE, check.names = FALSE,
             fileEncoding = "UTF-8"),
    error = function(e) stop("Cannot read verification catalog: ",
                             conditionMessage(e), call. = FALSE)
  )
  if (ncol(df) > 0) names(df)[1] <- sub("^\ufeff", "", names(df)[1])
  required <- c(
    "verification_cell_id", "target_ids", "box_west", "box_south",
    "box_east", "box_north", "lat", "lon"
  )
  missing <- setdiff(required, names(df))
  if (length(missing)) {
    stop("Verification catalog is missing columns: ",
         paste(missing, collapse = ", "), call. = FALSE)
  }
  for (col in c("box_west", "box_south", "box_east", "box_north", "lat", "lon")) {
    df[[col]] <- suppressWarnings(as.numeric(df[[col]]))
  }
  df
}

catalog_cell_for <- function(station_id, lat, lon, catalog) {
  if (is.null(catalog) || !nrow(catalog)) return(NA_character_)
  if (!is.finite(lat) || !is.finite(lon)) return(NA_character_)

  # Prefer an exact station target. This is stable even when several 10 km
  # boxes overlap around a city.
  if (!is.na(station_id) && nzchar(station_id)) {
    wanted <- paste0("station:", station_id)
    hit <- vapply(
      strsplit(as.character(catalog$target_ids), ";", fixed = TRUE),
      function(parts) wanted %in% parts,
      logical(1)
    )
    if (any(hit)) {
      return(as.character(catalog$verification_cell_id[which(hit)[1]]))
    }
  }

  # Fallback for a station that is not in the target list: the containing box
  # with the closest centre. No invented cell is returned outside all boxes.
  inside <- which(
    lon >= catalog$box_west & lon <= catalog$box_east &
      lat >= catalog$box_south & lat <= catalog$box_north
  )
  if (length(inside)) {
    d <- (catalog$lon[inside] - lon)^2 + (catalog$lat[inside] - lat)^2
    return(as.character(catalog$verification_cell_id[inside[which.min(d)]]))
  }
  NA_character_
}

assign_catalog <- function(obs, catalog) {
  obs$verification_cell_id <- NA_character_
  if (is.null(catalog) || !nrow(catalog)) return(obs)
  obs$verification_cell_id <- vapply(
    seq_len(nrow(obs)),
    function(i) catalog_cell_for(obs$station_id[i], obs$lat[i], obs$lon[i], catalog),
    character(1)
  )
  obs
}

assign_event_splits <- function(times, train_fraction = 0.6,
                                validation_fraction = 0.2) {
  keys <- ifelse(
    is.na(times), NA_character_,
    format(times, "%Y-%m-%dT%H:%M:%SZ", tz = "UTC")
  )
  unique_keys <- sort(unique(keys[!is.na(keys)]))
  n <- length(unique_keys)

  if (n == 0) {
    return(list(
      split = rep(NA_character_, length(times)),
      unique_event_times = 0L,
      rule = "no valid event times"
    ))
  }

  if (n < 3) {
    # Not enough distinct event times to form three chronological blocks.
    # Keep everything in train and let the audit say why.
    splits <- rep("train", n)
    rule <- "fewer than three distinct event times; all rows assigned to train"
  } else {
    n_train <- max(1L, floor(train_fraction * n))
    n_validation <- max(
      1L,
      floor((train_fraction + validation_fraction) * n) - n_train
    )
    if (n_train + n_validation >= n) {
      n_validation <- max(1L, n - n_train - 1L)
    }
    if (n_train + n_validation >= n) {
      n_train <- max(1L, n - n_validation - 1L)
    }
    splits <- c(
      rep("train", n_train),
      rep("validation", n_validation),
      rep("test", n - n_train - n_validation)
    )
    rule <- sprintf(
      "chronological event-time blocks: %.0f%% train, %.0f%% validation, %.0f%% test; tied timestamps share a split",
      100 * train_fraction,
      100 * validation_fraction,
      100 * (1 - train_fraction - validation_fraction)
    )
  }

  map <- setNames(splits, unique_keys)
  list(
    split = unname(map[keys]),
    unique_event_times = n,
    rule = rule
  )
}

split_audit <- function(rows, split_info, train_fraction, validation_fraction) {
  if (!nrow(rows)) {
    return(list(
      rule = split_info$rule,
      unique_event_times = split_info$unique_event_times,
      train_fraction = train_fraction,
      validation_fraction = validation_fraction,
      status = "empty",
      by_split = setNames(lapply(SPLIT_LEVELS, function(s) {
          list(rows = 0L, events = 0L, first_utc = NA_character_,
               last_utc = NA_character_)
        }), SPLIT_LEVELS),
      leakage = list(
        event_in_multiple_splits = FALSE,
        timestamp_in_multiple_splits = FALSE,
        train_strictly_before_validation = NA,
        validation_strictly_before_test = NA
      )
    ))
  }

  by_split <- setNames(lapply(SPLIT_LEVELS, function(s) {
    idx <- !is.na(rows$split) & rows$split == s
    if (!any(idx)) {
      return(list(rows = 0L, events = 0L, first_utc = NA_character_,
                  last_utc = NA_character_))
    }
    times <- rows$.event_time[idx]
    list(
      rows = as.integer(sum(idx)),
      events = as.integer(length(unique(rows$event_id[idx]))),
      first_utc = format(
        as.POSIXct(min(times), origin = "1970-01-01", tz = "UTC"),
        "%Y-%m-%dT%H:%M:%SZ", tz = "UTC"
      ),
      last_utc = format(
        as.POSIXct(max(times), origin = "1970-01-01", tz = "UTC"),
        "%Y-%m-%dT%H:%M:%SZ", tz = "UTC"
      )
    )
  }), SPLIT_LEVELS)

  event_split <- unique(rows[!is.na(rows$split), c("event_id", "split")])
  timestamp_split <- unique(rows[!is.na(rows$split), c(".event_time", "split")])
  event_in_multiple <- any(duplicated(event_split$event_id))
  timestamp_in_multiple <- any(duplicated(timestamp_split$.event_time))

  train_times <- rows$.event_time[!is.na(rows$split) & rows$split == "train"]
  validation_times <- rows$.event_time[
    !is.na(rows$split) & rows$split == "validation"
  ]
  test_times <- rows$.event_time[!is.na(rows$split) & rows$split == "test"]

  train_before_validation <- if (length(train_times) && length(validation_times)) {
    max(train_times) < min(validation_times)
  } else {
    NA
  }
  validation_before_test <- if (length(validation_times) && length(test_times)) {
    max(validation_times) < min(test_times)
  } else {
    NA
  }

  list(
    rule = split_info$rule,
    unique_event_times = split_info$unique_event_times,
    train_fraction = train_fraction,
    validation_fraction = validation_fraction,
    status = if (!event_in_multiple && !timestamp_in_multiple &&
                 isTRUE(train_before_validation) &&
                 isTRUE(validation_before_test)) {
      "ok"
    } else if (split_info$unique_event_times < 3 ||
               any(vapply(by_split, function(x) x$rows == 0L, logical(1)))) {
      "insufficient_data"
    } else {
      "failed"
    },
    by_split = by_split,
    leakage = list(
      event_in_multiple_splits = event_in_multiple,
      timestamp_in_multiple_splits = timestamp_in_multiple,
      train_strictly_before_validation = train_before_validation,
      validation_strictly_before_test = validation_before_test
    )
  )
}

# ---------------------------------------------------------------------------
# Sampling and dataset construction
# ---------------------------------------------------------------------------

sample_cell <- function(snap, h, lat, lon, value_mode = "probability_index",
                        event_threshold = 90) {
  if (!is.finite(lat) || !is.finite(lon)) {
    return(list(ok = FALSE, reason = "missing_coordinates"))
  }
  if (lat < -90 || lat > 90 || lon < -180 || lon > 180) {
    return(list(ok = FALSE, reason = "invalid_coordinates"))
  }

  g <- snap$grid
  ix_raw <- (lon - g$bbox[1]) / g$dlon
  iy_raw <- (g$bbox[4] - lat) / g$dlat
  if (!is.finite(ix_raw) || !is.finite(iy_raw)) {
    return(list(ok = FALSE, reason = "invalid_coordinates"))
  }
  # Nearest cell, half-cell tolerance at the edges. No interpolation.
  if (ix_raw < -0.5 || ix_raw > g$nx - 0.5 ||
      iy_raw < -0.5 || iy_raw > g$ny - 0.5) {
    return(list(ok = FALSE, reason = "station_outside_grid"))
  }
  ix <- max(0L, min(g$nx - 1L, as.integer(floor(ix_raw + 0.5))))
  iy <- max(0L, min(g$ny - 1L, as.integer(floor(iy_raw + 0.5))))

  fr <- snap$frames[[as.character(h)]]
  if (is.null(fr)) {
    return(list(ok = FALSE, reason = "frame_missing"))
  }
  v <- fr$values
  if (is.null(v)) {
    return(list(ok = FALSE, reason = "field_missing"))
  }
  if (length(v) != g$nx * g$ny) {
    return(list(ok = FALSE, reason = "grid_length_mismatch"))
  }

  val <- v[iy * g$nx + ix + 1L]
  if (length(val) != 1 || is.na(val) || !is.finite(val)) {
    return(list(ok = FALSE, reason = "cell_missing"))
  }
  if (identical(value_mode, "deterministic_exceedance")) {
    if (val < 0) {
      return(list(ok = FALSE, reason = "invalid_gust_kmh"))
    }
    return(list(ok = TRUE, prob = if (val >= event_threshold) 1 else 0))
  }
  if (identical(value_mode, "probability")) {
    if (val < 0 || val > 1) {
      return(list(ok = FALSE, reason = "invalid_probability"))
    }
    return(list(ok = TRUE, prob = val))
  }
  if (val < 0 || val > 100) {
    return(list(ok = FALSE, reason = "invalid_probability"))
  }
  list(ok = TRUE, prob = val / 100)
}

bump <- function(x, key) {
  if (!nzchar(key)) return(x)
  if (is.null(x[[key]])) x[[key]] <- 0
  x[[key]] <- x[[key]] + 1
  x
}

bump_window <- function(x, window, reason) {
  if (is.null(x[[window]])) x[[window]] <- list()
  x[[window]] <- bump(x[[window]], reason)
  x
}

build_rows <- function(obs, snaps, field, max_gap_min, event_round_min,
                       default_regime, value_mode = "probability_index",
                       event_threshold = 90) {
  rows <- list()
  skips <- list()
  skip_reasons <- list()
  window_failures <- list()
  future_dropped <- 0L

  # One truth record per station and timestamp. A duplicated row is a data
  # error; keeping it would double-count the same observation in the metrics.
  key <- rep(NA_character_, nrow(obs))
  key_ok <- !is.na(obs$time) & !is.na(obs$station_id) & nzchar(obs$station_id)
  key[key_ok] <- paste(
    obs$station_id[key_ok],
    format(obs$time[key_ok], "%Y-%m-%dT%H:%M:%SZ", tz = "UTC"),
    sep = "|"
  )
  duplicate <- duplicated(key) & key_ok

  for (i in seq_len(nrow(obs))) {
    row <- obs[i, , drop = FALSE]
    base_reason <- NULL
    t_obs <- row$time

    if (isTRUE(duplicate[i])) {
      base_reason <- "duplicate_observation"
    } else if (is.na(t_obs)) {
      base_reason <- "invalid_timestamp"
    } else if (is.na(row$station_id) || !nzchar(row$station_id)) {
      base_reason <- "missing_station_id"
    } else if (is.na(row$lat) || is.na(row$lon) ||
               row$lat < -90 || row$lat > 90 ||
               row$lon < -180 || row$lon > 180) {
      base_reason <- "missing_or_invalid_coordinates"
    } else if (!is.na(row$quality_flag) && nzchar(row$quality_flag) &&
               row$quality_flag != "ok") {
      base_reason <- "quality_flag_rejected"
    }

    if (!is.null(base_reason)) {
      skips[[length(skips) + 1]] <- list(
        row = row$row,
        station_id = row$station_id,
        observed_at_utc = row$observed_at_utc,
        reasons = base_reason
      )
      skip_reasons <- bump(skip_reasons, base_reason)
      next
    }

    regime <- row$regime
    if (is.na(regime) || !nzchar(regime)) regime <- default_regime
    event_time <- round_down_utc(t_obs, event_round_min)
    event_id <- paste0(
      "evt_", format(event_time, "%Y%m%dT%H%MZ", tz = "UTC"),
      "_", sanitize_id(regime)
    )

    # Every snapshot/frame whose valid time is within the tolerance and whose
    # forecast was issued at or before the observation.
    cand <- list()
    outside_scope <- FALSE
    for (s_idx in seq_along(snaps)) {
      snap <- snaps[[s_idx]]
      for (hname in names(snap$frames)) {
        h <- suppressWarnings(as.numeric(hname))
        if (!is.finite(h) || h < 0) next
        valid <- snap$issue + h * 3600
        gap <- as.numeric(difftime(valid, t_obs, units = "mins"))
        if (!is.finite(gap) || abs(gap) > max_gap_min) next

        window <- lead_window_for_hour(h)
        if (is.na(window)) {
          outside_scope <- TRUE
          next
        }
        cand[[length(cand) + 1]] <- data.frame(
          snap_idx = s_idx,
          h = h,
          window = window,
          gap_abs = abs(gap),
          issue_num = as.numeric(snap$issue),
          stringsAsFactors = FALSE
        )
      }
    }

    if (!length(cand)) {
      reason <- if (outside_scope) "frame_outside_lead_scope" else "no_snapshot_within_gap"
      skips[[length(skips) + 1]] <- list(
        row = row$row,
        station_id = row$station_id,
        observed_at_utc = row$observed_at_utc,
        reasons = reason
      )
      skip_reasons <- bump(skip_reasons, reason)
      next
    }

    cand <- do.call(rbind, cand)
    future <- cand$issue_num > as.numeric(t_obs)
    future_dropped <- future_dropped + sum(future)
    cand <- cand[!future, , drop = FALSE]

    if (!nrow(cand)) {
      skips[[length(skips) + 1]] <- list(
        row = row$row,
        station_id = row$station_id,
        observed_at_utc = row$observed_at_utc,
        reasons = "snapshot_after_observation"
      )
      skip_reasons <- bump(skip_reasons, "snapshot_after_observation")
      next
    }

    cand$window_order <- match(cand$window, LEAD_WINDOWS)
    cand <- cand[order(cand$window_order, cand$gap_abs, cand$h,
                       cand$issue_num), , drop = FALSE]

    obs_rows_before <- length(rows)
    failed_reasons <- character(0)

    for (window in LEAD_WINDOWS) {
      cc <- cand[cand$window == window, , drop = FALSE]
      if (!nrow(cc)) next

      got <- FALSE
      window_reasons <- character(0)
      for (j in seq_len(nrow(cc))) {
        snap <- snaps[[cc$snap_idx[j]]]
        sampled <- sample_cell(snap, cc$h[j], row$lat, row$lon,
                               value_mode = value_mode,
                               event_threshold = event_threshold)
        if (isTRUE(sampled$ok)) {
          rows[[length(rows) + 1]] <- data.frame(
            event_id = event_id,
            regime = regime,
            lead_window = window,
            forecast_prob = sampled$prob,
            observed = row$observed,
            impact_level = if ("impact_level" %in% names(row)) {
              row$impact_level
            } else {
              NA_character_
            },
            verification_cell_id = if ("verification_cell_id" %in% names(row)) {
              row$verification_cell_id
            } else {
              NA_character_
            },
            split = if ("split" %in% names(row)) {
              row$split
            } else {
              NA_character_
            },
            .time = as.numeric(t_obs),
            .event_time = as.numeric(event_time),
            .station = row$station_id,
            .window_order = match(window, LEAD_WINDOWS),
            .obs_row = row$row,
            stringsAsFactors = FALSE
          )
          got <- TRUE
          break
        }
        window_reasons <- c(window_reasons, sampled$reason)
        window_failures <- bump_window(window_failures, window, sampled$reason)
      }
      if (!got && length(window_reasons)) {
        failed_reasons <- c(failed_reasons, window_reasons)
      }
    }

    if (length(rows) == obs_rows_before) {
      reasons <- unique(failed_reasons)
      if (!length(reasons)) reasons <- "no_valid_window"
      skips[[length(skips) + 1]] <- list(
        row = row$row,
        station_id = row$station_id,
        observed_at_utc = row$observed_at_utc,
        reasons = reasons
      )
      for (r in reasons) skip_reasons <- bump(skip_reasons, r)
    }
  }

  if (length(rows)) {
    out <- do.call(rbind, rows)
    out <- out[order(out$.time, out$.station, out$.window_order), , drop = FALSE]
    rownames(out) <- NULL
  } else {
    out <- data.frame(
      event_id = character(0), regime = character(0),
      lead_window = character(0), forecast_prob = numeric(0),
      observed = integer(0), impact_level = character(0),
      verification_cell_id = character(0), split = character(0),
      .time = numeric(0), .event_time = numeric(0),
      .station = character(0), .window_order = integer(0),
      .obs_row = integer(0), stringsAsFactors = FALSE
    )
  }

  list(
    rows = out,
    skips = skips,
    skip_reasons = skip_reasons,
    window_failures = window_failures,
    future_dropped = future_dropped
  )
}

# ---------------------------------------------------------------------------
# Output
# ---------------------------------------------------------------------------

write_dataset_csv <- function(rows, path) {
  dir.create(dirname(path), recursive = TRUE, showWarnings = FALSE)
  n <- nrow(rows)
  out <- data.frame(
    event_id = rows$event_id,
    regime = rows$regime,
    lead_window = rows$lead_window,
    forecast_prob = rows$forecast_prob,
    observed = as.integer(rows$observed),
    impact_level = rows$impact_level,
    verification_cell_id = if ("verification_cell_id" %in% names(rows)) {
      rows$verification_cell_id
    } else {
      rep(NA_character_, n)
    },
    split = if ("split" %in% names(rows)) {
      rows$split
    } else {
      rep(NA_character_, n)
    },
    stringsAsFactors = FALSE
  )
  # Write the header unquoted and the fields RFC 4180-style: comma separator,
  # dot decimal, UTF-8 without BOM. Character values are quoted so a regime
  # label containing a comma cannot break the record.
  con <- file(path, open = "wb")
  on.exit(close(con), add = TRUE)
  writeLines(
    "event_id,regime,lead_window,forecast_prob,observed,impact_level,verification_cell_id,split",
    con
  )
  if (nrow(out) > 0) {
    write.table(
      out, file = con, sep = ",", dec = ".", quote = TRUE,
      qmethod = "double", row.names = FALSE, col.names = FALSE,
      na = "", eol = "\n"
    )
  }
  close(con)
  on.exit(NULL, add = FALSE)
  invisible(path)
}

table_to_list <- function(x) {
  if (!length(x)) return(list())
  as.list(unclass(table(x)))
}

build_dataset <- function(snapshots_dir, observations_path, field,
                          max_gap_min, event_round_min, default_regime,
                          catalog_path = CATALOG_DEFAULT,
                          train_fraction = 0.6, validation_fraction = 0.2,
                          out_csv, out_audit, generated_utc, mock = FALSE,
                          value_mode = "probability_index",
                          event_threshold = 90) {
  obs <- read_observations(observations_path)
  catalog <- read_catalog(catalog_path)
  if (is.null(catalog)) {
    warning("Verification catalog not found at ", catalog_path,
            "; verification_cell_id will be NA", call. = FALSE)
  }
  obs <- assign_catalog(obs, catalog)
  obs$event_time <- round_down_utc(obs$time, event_round_min)
  split_info <- assign_event_splits(
    obs$event_time, train_fraction = train_fraction,
    validation_fraction = validation_fraction
  )
  obs$split <- split_info$split
  snapshots <- load_snapshots(snapshots_dir, field)
  if (!value_mode %in% c("probability_index", "deterministic_exceedance", "probability")) {
    stop("value_mode must be probability_index, deterministic_exceedance or probability",
         call. = FALSE)
  }
  built <- build_rows(obs, snapshots$ok, field, max_gap_min, event_round_min,
                      default_regime, value_mode = value_mode,
                      event_threshold = event_threshold)

  rows <- built$rows
  write_dataset_csv(rows, out_csv)

  n_rows <- nrow(rows)
  n_events <- if (n_rows) length(unique(rows$event_id)) else 0L
  n_positive_rows <- if (n_rows) sum(rows$observed == 1) else 0L
  n_negative_rows <- if (n_rows) sum(rows$observed == 0) else 0L
  n_events_positive <- if (n_rows) {
    length(unique(rows$event_id[rows$observed == 1]))
  } else {
    0L
  }
  n_obs_with_rows <- if (n_rows) length(unique(rows$.obs_row)) else 0L

  snap_hashes <- vapply(snapshots$audit, function(x) {
    if (is.null(x$sha256)) NA_character_ else x$sha256
  }, character(1))
  combined_hash <- if (length(snap_hashes) && !anyNA(snap_hashes)) {
    sha256_text(paste(snap_hashes, collapse = "\n"))
  } else {
    NA_character_
  }

  by_window <- setNames(
    lapply(LEAD_WINDOWS, function(w) {
      if (!n_rows) return(0L)
      as.integer(sum(rows$lead_window == w))
    }),
    LEAD_WINDOWS
  )

  by_impact <- if (n_rows && "impact_level" %in% names(rows)) {
    table_to_list(rows$impact_level)
  } else {
    list()
  }

  rows_with_cell <- if (n_rows && "verification_cell_id" %in% names(rows)) {
    as.integer(sum(!is.na(rows$verification_cell_id)))
  } else {
    0L
  }
  rows_without_cell <- as.integer(n_rows - rows_with_cell)
  obs_with_cell <- as.integer(sum(!is.na(obs$verification_cell_id)))
  obs_without_cell <- as.integer(nrow(obs) - obs_with_cell)
  split_stats <- split_audit(
    rows, split_info, train_fraction, validation_fraction
  )

  status <- if (n_rows > 0) "ok" else "empty"
  sufficiency <- if (n_rows > 0 && n_events >= 30 &&
                     n_positive_rows > 0 && n_negative_rows > 0) {
    "ok"
  } else {
    "insufficient_data"
  }

  script_args <- commandArgs(FALSE)
  file_arg <- grep("^--file=", script_args, value = TRUE)
  script_path <- if (length(file_arg)) {
    sub("^--file=", "", file_arg[1])
  } else {
    NA_character_
  }

  audit <- list(
    schema = SCHEMA_ID,
    generated_utc = generated_utc,
    status = status,
    sufficiency = sufficiency,
    is_verification_result = FALSE,
    mock = isTRUE(mock),
    note = paste(
      "This file describes the construction of the verification input only.",
      "It is not a skill assessment. Run scripts/verify_forecasts.R on the CSV",
      "to obtain metrics; fewer than 30 events are descriptive only (SAP §9)."
    ),
    inputs = list(
      snapshots_dir = snapshots_dir,
      snapshots = list(
        n_files = length(snapshots$audit),
        n_loaded = length(snapshots$ok),
        n_failed = length(snapshots$failed),
        combined_sha256 = combined_hash,
        files = snapshots$audit
      ),
      observations = list(
        path = observations_path,
        sha256 = sha256_file(observations_path),
        bytes = unname(file.size(observations_path)),
        n_rows = nrow(obs),
        columns = names(obs)[!names(obs) %in% c("row", "time", "event_time", "split")]
      ),
      catalog = list(
        path = catalog_path,
        sha256 = if (is.null(catalog)) NA_character_ else sha256_file(catalog_path),
        n_rows = if (is.null(catalog)) 0L else nrow(catalog),
        status = if (is.null(catalog)) "not_available" else "loaded"
      )
    ),
    parameters = list(
      field = field,
      value_mode = value_mode,
      event_threshold = event_threshold,
      max_gap_min = max_gap_min,
      event_round_min = event_round_min,
      default_regime = default_regime,
      lead_windows = LEAD_WINDOWS,
      pairing = "frame_valid_time_within_gap; snapshot issued at or before observation",
      grid_sampling = "nearest cell, no interpolation, py_frames preferred when valid",
      catalog_join = "station target first, then nearest containing 10 km box; no invented cell",
      split = split_info$rule
    ),
    counts = list(
      n_observations = nrow(obs),
      n_observations_with_rows = n_obs_with_rows,
      n_skipped_observations = length(built$skips),
      n_rows = n_rows,
      n_events = n_events,
      n_positive_rows = n_positive_rows,
      n_negative_rows = n_negative_rows,
      n_events_with_observed_event = n_events_positive,
      future_candidates_dropped = built$future_dropped,
      rows_with_verification_cell_id = rows_with_cell,
      rows_without_verification_cell_id = rows_without_cell,
      observations_with_verification_cell_id = obs_with_cell,
      observations_without_verification_cell_id = obs_without_cell,
      rows_by_lead_window = by_window,
      rows_by_regime = table_to_list(rows$regime),
      rows_by_impact_level = by_impact,
      rows_by_split = table_to_list(rows$split),
      skips_by_reason = built$skip_reasons,
      window_failures_by_reason = built$window_failures
    ),
    splits = split_stats,
    skips = built$skips,
    outputs = list(
      csv = list(
        path = out_csv,
        sha256 = sha256_file(out_csv),
        bytes = unname(file.size(out_csv)),
        n_rows = n_rows
      ),
      audit = list(
        path = out_audit
      )
    ),
    provenance = list(
      script = if (is.na(script_path)) NA_character_ else basename(script_path),
      script_sha256 = if (is.na(script_path)) NA_character_ else sha256_file(script_path),
      r_version = R.version.string,
      platform = R.version$platform
    ),
    limitations = c(
      "Absence of archived snapshots or station observations yields an empty table, not a negative result.",
      if (identical(value_mode, "deterministic_exceedance")) {
        "forecast_prob is a deterministic 0/1 exceedance of the sampled field at event_threshold; it is not a calibrated probability."
      } else if (identical(value_mode, "probability")) {
        "forecast_prob is the sampled model probability field (0-1); it is not calibrated unless a calibration artifact says so."
      } else {
        "The probability is a quantised MVP field sampled at the station cell; it is not a calibrated product."
      },
      "Snapshots are matched by frame valid time, not by an independent forecast issue log; the tolerance is declared.",
      "A station observation is used as binary truth only when observed is exactly 0 or 1.",
      "The chronological split is a reproducibility aid, not a substitute for the frozen SAP or a prospective shadow season.",
      "A missing catalog cell leaves verification_cell_id empty; it is never filled with a guessed identifier.",
      "This dataset is an input to verification, not a verification result."
    )
  )

  # A CSV hash is computed after writing; the audit JSON itself is written last.
  dir.create(dirname(out_audit), recursive = TRUE, showWarnings = FALSE)
  write_json(audit, out_audit, pretty = TRUE, auto_unbox = TRUE,
             na = "null", null = "null", digits = NA)

  list(rows = rows, audit = audit, csv = out_csv, audit_path = out_audit)
}

# ---------------------------------------------------------------------------
# Self-test
# ---------------------------------------------------------------------------

write_test_snapshot <- function(path, issue, h, frame_center, use_py = TRUE) {
  vals <- rep(0, 9)
  vals[5] <- frame_center
  fr <- list(
    storm = vals, rain = vals, wind_gust = vals,
    hail_proxy = vals, flash_flood = vals, polygons = list()
  )
  payload <- list(
    meta = list(
      product = "selftest",
      generated_utc = format(issue, "%Y-%m-%dT%H:%M:%SZ", tz = "UTC"),
      grid = list(bbox = c(-60, -30, -50, -20), nx = 3, ny = 3)
    ),
    stations = list(),
    frames = setNames(list(fr), as.character(h))
  )
  if (use_py) {
    payload$meta$py_grid <- list(bbox = c(-60, -30, -50, -20), nx = 3, ny = 3)
    payload$py_frames <- setNames(list(fr), as.character(h))
  }
  write_json(payload, path, auto_unbox = TRUE, na = "null", digits = NA)
  invisible(path)
}

selftest <- function() {
  root <- file.path(tempdir(), paste0("ara-verification-selftest-", Sys.getpid()))
  unlink(root, recursive = TRUE, force = TRUE)
  dir.create(file.path(root, "snapshots"), recursive = TRUE)
  dir.create(file.path(root, "output"), recursive = TRUE)
  on.exit(unlink(root, recursive = TRUE, force = TRUE), add = TRUE)

  sdir <- file.path(root, "snapshots")

  # One observation at 00:10Z verified at four lead windows. Each snapshot has
  # a single frame whose valid time is exactly the observation time; the
  # py_frames values differ from frames so the preference is observable.
  write_test_snapshot(file.path(sdir, "mvp_20260101_000000Z.json"),
                      parse_utc("2026-01-01T00:00:00Z"), 0, 50)
  write_test_snapshot(file.path(sdir, "mvp_20251231_231000Z.json"),
                      parse_utc("2025-12-31T23:10:00Z"), 1, 51)
  write_test_snapshot(file.path(sdir, "mvp_20251231_221000Z.json"),
                      parse_utc("2025-12-31T22:10:00Z"), 2, 52)
  write_test_snapshot(file.path(sdir, "mvp_20251231_181000Z.json"),
                      parse_utc("2025-12-31T18:10:00Z"), 6, 56)

  # Fallback to frames when py_frames is absent.
  write_test_snapshot(file.path(sdir, "mvp_20260101_040000Z.json"),
                      parse_utc("2026-01-01T04:00:00Z"), 1, 77, use_py = FALSE)

  # Snapshot issued after the observation: must never be used.
  write_test_snapshot(file.path(sdir, "mvp_20260101_062000Z.json"),
                      parse_utc("2026-01-01T06:20:00Z"), 0, 60)

  # Missing cell and out-of-range probability.
  write_test_snapshot(file.path(sdir, "mvp_20260101_070000Z.json"),
                      parse_utc("2026-01-01T07:00:00Z"), 0, NA_real_)
  write_test_snapshot(file.path(sdir, "mvp_20260101_080000Z.json"),
                      parse_utc("2026-01-01T08:00:00Z"), 0, 150)

  obs <- data.frame(
    station_id = c("ST01", "ST02", "ST03", "ST04", "ST05", "ST06", "ST07", "ST01"),
    observed_at_utc = c(
      "2026-01-01T00:10:00Z", "2026-01-01T05:00:00Z", "2026-01-01T12:00:00Z",
      "2026-01-01T05:00:00Z", "2026-01-01T06:00:00Z", "2026-01-01T07:00:00Z",
      "2026-01-01T08:00:00Z", "2026-01-01T00:10:00Z"
    ),
    lat = c(-25, -25, -25, -10, -25, -25, -25, -25),
    lon = c(-55, -55, -55, -55, -55, -55, -55, -55),
    observed = c(1, 0, 0, 0, 0, 0, 0, 1),
    regime = c("MCS", "isolated", "MCS", "MCS", "MCS", "MCS", "MCS", "MCS"),
    stringsAsFactors = FALSE
  )
  obs_path <- file.path(root, "observations.csv")
  write.csv(obs, obs_path, row.names = FALSE, quote = TRUE)

  catalog <- data.frame(
    verification_cell_id = "vc10km_S25.000_W55.000",
    target_ids = paste(
      "station:ST01", "station:ST02", "station:ST05",
      "station:ST06", "station:ST07", sep = ";"
    ),
    box_west = -55.05, box_south = -25.05,
    box_east = -54.95, box_north = -24.95,
    lat = -25, lon = -55,
    stringsAsFactors = FALSE
  )
  catalog_path <- file.path(root, "catalog.csv")
  write.csv(catalog, catalog_path, row.names = FALSE, quote = TRUE)

  csv_path <- file.path(root, "output", "verification_dataset.csv")
  audit_path <- file.path(root, "output", "verification_dataset_audit.json")

  res <- build_dataset(
    snapshots_dir = sdir,
    observations_path = obs_path,
    field = "storm",
    max_gap_min = 30,
    event_round_min = 60,
    default_regime = "unknown",
    catalog_path = catalog_path,
    out_csv = csv_path,
    out_audit = audit_path,
    generated_utc = "2026-01-01T00:00:00Z",
    mock = TRUE
  )

  rows <- res$rows
  stopifnot(nrow(rows) == 5)
  stopifnot(identical(names(rows)[1:5],
                      c("event_id", "regime", "lead_window",
                        "forecast_prob", "observed")))
  stopifnot("impact_level" %in% names(rows))
  stopifnot(all(rows$lead_window %in% LEAD_WINDOWS))
  stopifnot(all(rows$forecast_prob >= 0 & rows$forecast_prob <= 1))
  stopifnot(all(rows$observed %in% c(0L, 1L)))
  stopifnot(all(rows$verification_cell_id == "vc10km_S25.000_W55.000"))
  stopifnot(all(rows$split == "train"))

  first_obs <- rows[rows$.station == "ST01", , drop = FALSE]
  stopifnot(nrow(first_obs) == 4)
  stopifnot(setequal(first_obs$lead_window, LEAD_WINDOWS))
  stopifnot(length(unique(first_obs$event_id)) == 1)
  stopifnot(all(abs(first_obs$forecast_prob -
                    c(0.50, 0.51, 0.52, 0.56)) < 1e-9))
  stopifnot(all(first_obs$observed == 1L))

  fallback <- rows[rows$.station == "ST02", , drop = FALSE]
  stopifnot(nrow(fallback) == 1)
  stopifnot(fallback$lead_window == "30-120min")
  stopifnot(abs(fallback$forecast_prob - 0.77) < 1e-9)

  # The skipped observation must not appear as an invented zero.
  stopifnot(all(rows$.station != "ST03"))
  stopifnot(all(rows$.station != "ST04"))
  stopifnot(all(rows$.station != "ST05"))
  stopifnot(all(rows$.station != "ST06"))
  stopifnot(all(rows$.station != "ST07"))

  a <- res$audit
  stopifnot(a$counts$n_rows == 5)
  stopifnot(a$counts$n_observations == 8)
  stopifnot(a$counts$n_skipped_observations == 6)
  stopifnot(a$counts$skips_by_reason$duplicate_observation == 1)
  stopifnot(a$counts$skips_by_reason$no_snapshot_within_gap == 1)
  stopifnot(a$counts$skips_by_reason$station_outside_grid == 1)
  stopifnot(a$counts$skips_by_reason$snapshot_after_observation == 1)
  stopifnot(a$counts$skips_by_reason$cell_missing == 1)
  stopifnot(a$counts$skips_by_reason$invalid_probability == 1)
  stopifnot(a$status == "ok")
  stopifnot(a$sufficiency == "insufficient_data")
  stopifnot(a$is_verification_result == FALSE)
  stopifnot(nchar(a$outputs$csv$sha256) == 64)
  stopifnot(nchar(a$inputs$observations$sha256) == 64)
  stopifnot(nchar(a$inputs$catalog$sha256) == 64)
  stopifnot(a$inputs$catalog$status == "loaded")
  stopifnot(a$counts$rows_with_verification_cell_id == 5)
  stopifnot(a$counts$rows_without_verification_cell_id == 0)
  stopifnot(a$splits$unique_event_times == 6)
  stopifnot(a$splits$status == "insufficient_data")
  stopifnot(a$splits$leakage$event_in_multiple_splits == FALSE)
  stopifnot(a$splits$leakage$timestamp_in_multiple_splits == FALSE)
  stopifnot(a$inputs$snapshots$n_loaded == 8)

  # The CSV is parseable, has exactly the harness columns and no BOM.
  hdr <- readLines(csv_path, n = 1)
  stopifnot(identical(
    hdr,
    "event_id,regime,lead_window,forecast_prob,observed,impact_level,verification_cell_id,split"
  ))
  raw <- readBin(csv_path, "raw", 3)
  stopifnot(!identical(as.integer(raw), c(0xEF, 0xBB, 0xBF)))
  csv <- read.csv(csv_path, stringsAsFactors = FALSE)
  stopifnot(identical(names(csv),
                      c("event_id", "regime", "lead_window",
                        "forecast_prob", "observed", "impact_level",
                        "verification_cell_id", "split")))
  stopifnot(nrow(csv) == 5)
  stopifnot(all(csv$forecast_prob >= 0 & csv$forecast_prob <= 1))
  stopifnot(all(csv$observed %in% c(0, 1)))

  # A gzipped shadow-season snapshot must load through the same path.
  gz_dir <- tempfile("gz_snap_")
  dir.create(gz_dir)
  src <- list.files(sdir, pattern = "^mvp_.*\\.json$", full.names = TRUE)[1]
  raw <- readBin(src, "raw", file.size(src))
  gz_path <- file.path(gz_dir, paste0(sub("\\.json$", "", basename(src)), ".json.gz"))
  con <- gzfile(gz_path, "wb")
  writeBin(raw, con)
  close(con)
  gz_snaps <- load_snapshots(gz_dir, "storm")
  stopifnot(length(gz_snaps$ok) == 1)
  unlink(gz_dir, recursive = TRUE)

  # The audit is valid JSON with the declared counts.
  aj <- fromJSON(audit_path, simplifyVector = TRUE)
  stopifnot(aj$schema == SCHEMA_ID)
  stopifnot(aj$counts$n_rows == 5)
  stopifnot(aj$counts$n_events == 2)
  stopifnot(aj$outputs$csv$n_rows == 5)

  # Exceedance mode converts a physical gust field to a deterministic 0/1
  # threshold exceedance without the 0-100 index scaling.
  ex_snap <- prepare_snapshot(file.path(sdir, "mvp_20260101_000000Z.json"), "storm")
  stopifnot(isTRUE(ex_snap$ok))
  ex_hit <- sample_cell(ex_snap, 0, -25, -55, "deterministic_exceedance", 50)
  ex_miss <- sample_cell(ex_snap, 0, -25, -55, "deterministic_exceedance", 51)
  stopifnot(isTRUE(ex_hit$ok), ex_hit$prob == 1)
  stopifnot(isTRUE(ex_miss$ok), ex_miss$prob == 0)
  prob_snap <- ex_snap
  prob_snap$frames[["0"]]$values <- rep(0.5, 9)
  prob_ok <- sample_cell(prob_snap, 0, -25, -55, "probability", 90)
  stopifnot(isTRUE(prob_ok$ok), abs(prob_ok$prob - 0.5) < 1e-9)

  cat("verification dataset selftest: OK\n")
}

# ---------------------------------------------------------------------------
# Main
# ---------------------------------------------------------------------------

main <- function() {
  if (has_flag("--selftest")) {
    selftest()
    return(invisible(NULL))
  }

  snapshots_dir <- arg_value("--snapshots-dir", "datos/archive/snapshots")
  observations_path <- arg_value("--observations")
  if (is.null(observations_path)) {
    stop("--observations is required (or use --selftest)", call. = FALSE)
  }
  field <- arg_value("--field", "storm")
  value_mode <- arg_value("--value-mode", "probability_index")
  event_threshold <- suppressWarnings(as.numeric(arg_value("--event-threshold", "90")))
  if (!value_mode %in% c("probability_index", "deterministic_exceedance", "probability")) {
    stop("--value-mode must be probability_index, deterministic_exceedance or probability",
         call. = FALSE)
  }
  if (!is.finite(event_threshold) || event_threshold <= 0) {
    stop("--event-threshold must be a positive number", call. = FALSE)
  }
  if (!field %in% HAZARD_FIELDS &&
      !identical(value_mode, "deterministic_exceedance") &&
      !identical(value_mode, "probability")) {
    stop("--field must be one of: ", paste(HAZARD_FIELDS, collapse = ", "),
         call. = FALSE)
  }
  max_gap_min <- suppressWarnings(as.numeric(arg_value("--max-gap-min", "30")))
  if (!is.finite(max_gap_min) || max_gap_min < 0) {
    stop("--max-gap-min must be a non-negative number", call. = FALSE)
  }
  event_round_min <- suppressWarnings(as.numeric(arg_value("--event-round-min", "60")))
  if (!is.finite(event_round_min) || event_round_min < 1) {
    stop("--event-round-min must be >= 1 minute", call. = FALSE)
  }
  default_regime <- arg_value("--default-regime", "unknown")
  catalog_path <- arg_value("--catalog", CATALOG_DEFAULT)
  train_fraction <- suppressWarnings(as.numeric(arg_value("--train-fraction", "0.6")))
  validation_fraction <- suppressWarnings(
    as.numeric(arg_value("--validation-fraction", "0.2"))
  )
  if (!is.finite(train_fraction) || train_fraction <= 0 || train_fraction >= 1) {
    stop("--train-fraction must be in (0, 1)", call. = FALSE)
  }
  if (!is.finite(validation_fraction) ||
      validation_fraction < 0 || validation_fraction >= 1 ||
      train_fraction + validation_fraction >= 1) {
    stop("--validation-fraction must be >= 0 and train + validation < 1",
         call. = FALSE)
  }
  out_csv <- arg_value("--out", "datos/outputs/verification_dataset.csv")
  out_audit <- arg_value("--audit-out",
                         "datos/outputs/verification_dataset_audit.json")
  generated_utc <- arg_value(
    "--generated-utc",
    format(Sys.time(), "%Y-%m-%dT%H:%M:%SZ", tz = "UTC")
  )
  mock <- has_flag("--mock") ||
    grepl("mock", observations_path, fixed = TRUE) ||
    grepl("mock", snapshots_dir, fixed = TRUE)

  res <- build_dataset(
    snapshots_dir = snapshots_dir,
    observations_path = observations_path,
    field = field,
    max_gap_min = max_gap_min,
    event_round_min = event_round_min,
    default_regime = default_regime,
    catalog_path = catalog_path,
    train_fraction = train_fraction,
    validation_fraction = validation_fraction,
    out_csv = out_csv,
    out_audit = out_audit,
    generated_utc = generated_utc,
    mock = mock,
    value_mode = value_mode,
    event_threshold = event_threshold
  )

  a <- res$audit
  cat(sprintf(
    "verification dataset: %d rows, %d events, %d/%d observations used, %d skipped\n",
    a$counts$n_rows, a$counts$n_events,
    a$counts$n_observations_with_rows, a$counts$n_observations,
    a$counts$n_skipped_observations
  ))
  cat(sprintf("status: %s | sufficiency: %s\n", a$status, a$sufficiency))
  cat(sprintf(
    "catalog: %s | rows with cell id: %d/%d\n",
    a$inputs$catalog$status,
    a$counts$rows_with_verification_cell_id,
    a$counts$n_rows
  ))
  cat(sprintf(
    "split: train %d | validation %d | test %d (status %s)\n",
    a$splits$by_split$train$rows,
    a$splits$by_split$validation$rows,
    a$splits$by_split$test$rows,
    a$splits$status
  ))
  if (a$status == "empty") {
    cat("note: empty dataset; no truth was invented. See skips in the audit JSON.\n")
  } else if (a$sufficiency == "insufficient_data") {
    cat("note: fewer than 30 events or one outcome class missing; descriptive only (SAP §9).\n")
  }
  cat("csv:  ", out_csv, "\n", sep = "")
  cat("audit:", out_audit, "\n", sep = "")
}

main()
