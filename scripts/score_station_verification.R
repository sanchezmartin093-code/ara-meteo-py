#!/usr/bin/env Rscript
# Score archived forecast-vs-station pairs for Ara Alert.
#
# Input is the CSV produced by `scripts/build_station_verification.py`.
# This scorer computes descriptive contingency scores by forecast lead and
# observed event. The 0-100 hazard fields are NOT calibrated probabilities;
# POD/FAR/CSI/Brier below are descriptive index scores, not a probabilistic
# skill claim. Skill metrics are labelled insufficient until both positives
# and negatives reach >= 30 rows (P2 readiness convention).
#
# Usage:
#   Rscript scripts/score_station_verification.R \
#     --input datos/outputs/station_verification_pairs.csv \
#     --out-json datos/outputs/station_verification.json \
#     --out-csv datos/outputs/station_verification_summary.csv
#   Rscript scripts/score_station_verification.R --selftest
#
# Contract: ara-alert/station-verification/v1.

suppressPackageStartupMessages({
  library(jsonlite)
})

SCHEMA <- "ara-alert/station-verification/v1"
LEAD_WINDOWS <- c("0-3h", "3-6h", "6-12h", "12-24h", ">24h")
SPECS <- list(
  list(name = "rain_heavy_ge15mmh", forecast = "forecast_rain", observed = "obs_rain_heavy"),
  list(name = "rain_torrential_ge30mmh", forecast = "forecast_rain", observed = "obs_rain_torrential"),
  list(name = "storm_observed", forecast = "forecast_storm", observed = "obs_storm"),
  list(name = "raudal_proxy_torrential", forecast = "forecast_flash_flood", observed = "obs_rain_torrential"),
  list(name = "gust_ge70kmh", forecast = "forecast_wind_gust", observed = "obs_gust70"),
  list(name = "gust_ge90kmh", forecast = "forecast_wind_gust", observed = "obs_gust90")
)

arg_value <- function(name, default = NULL) {
  args <- commandArgs(trailingOnly = TRUE)
  hit <- which(args == name)
  if (length(hit) == 0) return(default)
  if (hit[1] == length(args)) stop("Missing value for ", name, call. = FALSE)
  args[hit[1] + 1]
}

has_flag <- function(name) name %in% commandArgs(trailingOnly = TRUE)

format_utc_now <- function() {
  format(Sys.time(), "%Y-%m-%dT%H:%M:%SZ", tz = "UTC")
}

lead_window_for <- function(h) {
  out <- rep(NA_character_, length(h))
  ok <- is.finite(h)
  out[ok & h < 3] <- "0-3h"
  out[ok & h >= 3 & h < 6] <- "3-6h"
  out[ok & h >= 6 & h < 12] <- "6-12h"
  out[ok & h >= 12 & h <= 24] <- "12-24h"
  out[ok & h > 24] <- ">24h"
  out
}

wilson_ci <- function(k, n, z = 1.959963984540054) {
  if (!is.finite(n) || n <= 0) return(c(NA_real_, NA_real_))
  p <- k / n
  denom <- 1 + z^2 / n
  center <- (p + z^2 / (2 * n)) / denom
  half <- (z * sqrt(p * (1 - p) / n + z^2 / (4 * n^2))) / denom
  c(max(0, center - half), min(1, center + half))
}

metric_row <- function(df, spec_name, field, observed_col, lead_window,
                       threshold, index_threshold = 50) {
  f <- suppressWarnings(as.numeric(df[[field]]))
  o <- suppressWarnings(as.numeric(df[[observed_col]]))
  valid <- is.finite(f) & is.finite(o)
  f <- f[valid]
  o <- o[valid]
  n <- length(f)
  if (n == 0) {
    return(list(
      metric = spec_name, field = field, observed_event = observed_col,
      lead_window = lead_window, index_threshold = index_threshold,
      n = 0L, positives = 0L, negatives = 0L,
      hits = 0L, misses = 0L, false_alarms = 0L, correct_negatives = 0L,
      pod = NA_real_, pod_ci95_low = NA_real_, pod_ci95_high = NA_real_,
      far = NA_real_, far_ci95_low = NA_real_, far_ci95_high = NA_real_,
      csi = NA_real_, bias = NA_real_, accuracy = NA_real_,
      brier_index_descriptive = NA_real_, sample_sufficient = FALSE,
      metric_status = "no_rows"
    ))
  }
  pred <- f >= index_threshold
  event <- o >= 0.5
  h <- sum(pred & event)
  m <- sum(!pred & event)
  fa <- sum(pred & !event)
  cn <- sum(!pred & !event)
  positives <- h + m
  negatives <- fa + cn
  pod <- if (positives > 0) h / positives else NA_real_
  far <- if (h + fa > 0) fa / (h + fa) else NA_real_
  csi <- if (h + m + fa > 0) h / (h + m + fa) else NA_real_
  bias <- if (positives > 0) (h + fa) / positives else NA_real_
  accuracy <- (h + cn) / n
  pod_ci <- wilson_ci(h, positives)
  far_ci <- wilson_ci(fa, h + fa)
  sufficient <- n >= 30 && positives >= 30 && negatives >= 30
  list(
    metric = spec_name, field = field, observed_event = observed_col,
    lead_window = lead_window, index_threshold = index_threshold,
    n = as.integer(n), positives = as.integer(positives),
    negatives = as.integer(negatives),
    hits = as.integer(h), misses = as.integer(m),
    false_alarms = as.integer(fa), correct_negatives = as.integer(cn),
    pod = pod, pod_ci95_low = pod_ci[1], pod_ci95_high = pod_ci[2],
    far = far, far_ci95_low = far_ci[1], far_ci95_high = far_ci[2],
    csi = csi, bias = bias, accuracy = accuracy,
    brier_index_descriptive = mean((pmin(100, pmax(0, f)) / 100 - event)^2),
    sample_sufficient = sufficient,
    metric_status = if (sufficient) "sufficient" else "insufficient_sample"
  )
}

as_array <- function(x) {
  if (length(x) == 0) return(character(0))
  I(unname(x))
}

build_artifact <- function(df_raw, input_path, threshold = 50, tolerance_min = 15) {
  df <- df_raw
  need <- c("lead_hours", "station_id", "cycle_utc", "valid_utc", "source")
  for (col in need) if (!col %in% names(df)) df[[col]] <- NA
  num_cols <- c(
    "lead_hours", "station_lat", "station_lon", "grid_distance_km",
    "forecast_rain", "forecast_storm", "forecast_wind_gust",
    "forecast_hail_proxy", "forecast_flash_flood",
    "obs_delta_min", "obs_rain_10min_mm", "obs_rain_mmh",
    "obs_wind_kmh", "obs_gust_kmh", "obs_qnh_hpa", "obs_temp_c",
    "obs_rain_heavy", "obs_rain_torrential", "obs_storm",
    "obs_gust70", "obs_gust90"
  )
  for (col in intersect(num_cols, names(df))) {
    df[[col]] <- suppressWarnings(as.numeric(df[[col]]))
  }
  df$lead_window <- lead_window_for(df$lead_hours)
  n_pairs <- nrow(df)
  strata <- list()
  if (n_pairs > 0) {
    for (spec in SPECS) {
      for (win in c("all", LEAD_WINDOWS)) {
        part <- if (win == "all") df else df[which(df$lead_window == win), , drop = FALSE]
        if (nrow(part) == 0) next
        row <- metric_row(
          part, spec$name, spec$forecast, spec$observed, win,
          threshold
        )
        if (row$n > 0) strata[[length(strata) + 1]] <- row
      }
    }
  }
  summary_rows <- if (length(strata)) {
    do.call(rbind, lapply(strata, function(x) as.data.frame(x, stringsAsFactors = FALSE)))
  } else {
    data.frame()
  }
  sources <- if (n_pairs > 0) as.list(table(df$source)) else list()
  lead_counts <- if (n_pairs > 0) as.list(table(df$lead_window, useNA = "no")) else list()
  valid_first <- if (n_pairs > 0 && any(is.finite(as.POSIXct(df$valid_utc, tz = "UTC")))) {
    min(df$valid_utc, na.rm = TRUE)
  } else ""
  valid_last <- if (n_pairs > 0) max(df$valid_utc, na.rm = TRUE) else ""
  station_distance_mean <- if (n_pairs > 0 && any(is.finite(df$grid_distance_km))) {
    round(mean(df$grid_distance_km, na.rm = TRUE), 2)
  } else NA_real_
  sample_info <- list(
    n_pairs = as.integer(n_pairs),
    n_stations = if (n_pairs > 0) length(unique(df$station_id)) else 0L,
    n_cycles = if (n_pairs > 0) length(unique(df$cycle_utc)) else 0L,
    first_valid_utc = valid_first,
    last_valid_utc = valid_last,
    sources = sources,
    lead_windows = lead_counts,
    grid_distance_km_mean = station_distance_mean,
    pairs_file = basename(input_path)
  )
  artifact <- list(
    schema = SCHEMA,
    generated_utc = format_utc_now(),
    descriptive_only = TRUE,
    skill_claim = FALSE,
    official_authority = "DMH / DINAC Paraguay (experimental, non-official)",
    disclaimer = paste0(
      "Índices 0-100 no calibrados; verificación descriptiva contra estaciones ",
      "cercanas. No es un aviso oficial ni una estimación de habilidad ",
      "probabilística hasta alcanzar >=30 positivos y >=30 negativos por estrato."
    ),
    index_threshold = threshold,
    tolerance_min = tolerance_min,
    sample = sample_info,
    strata = if (length(strata)) strata else list(),
    limitations = c(
      "Los campos 0-100 son índices de peligro, no probabilidades calibradas.",
      "La verdad proviene de una red escasa (DMH EMAs, OMBG y METAR); no hay radar operativo.",
      "La lluvia METAR no es una cantidad medida; solo DMH EMA y OMBG aportan lluvia.",
      "La lluvia OMBG se reconstruye desde dailyrainin y puede tener cadencia irregular.",
      "Los umbrales de evento observado son >=15 y >=30 mm/h (lluvia) y >=70/>=90 km/h (ráfaga).",
      "Un estrato con <30 positivos o <30 negativos se marca insufficient_sample."
    )
  )
  list(artifact = artifact, summary = summary_rows)
}

score_from_file <- function(input_path, out_json, out_csv, threshold = 50,
                            tolerance_min = 15) {
  if (!file.exists(input_path)) stop("Missing input CSV: ", input_path)
  df <- read.csv(
    input_path, stringsAsFactors = FALSE, check.names = FALSE,
    na.strings = c("", "NA")
  )
  built <- build_artifact(df, input_path, threshold, tolerance_min)
  dir.create(dirname(out_json), recursive = TRUE, showWarnings = FALSE)
  dir.create(dirname(out_csv), recursive = TRUE, showWarnings = FALSE)
  write_json(
    built$artifact, out_json, auto_unbox = TRUE, pretty = TRUE,
    na = "null", digits = NA
  )
  write.csv(
    built$summary, out_csv, row.names = FALSE, na = "", quote = TRUE
  )
  invisible(built)
}

run_selftest <- function() {
  df <- data.frame(
    lead_hours = c(1, 2, 4, 13),
    station_id = c("A", "A", "B", "B"),
    cycle_utc = c("2026-12-19T00:00:00Z", "2026-12-19T00:00:00Z",
                  "2026-12-19T00:00:00Z", "2026-12-19T00:00:00Z"),
    valid_utc = c("2026-12-19T01:00:00Z", "2026-12-19T02:00:00Z",
                  "2026-12-19T04:00:00Z", "2026-12-19T13:00:00Z"),
    source = c("DMH_EMA", "DMH_EMA", "METAR", "METAR"),
    grid_distance_km = c(2, 2, 5, 5),
    forecast_rain = c(80, 20, 80, 20),
    forecast_storm = c(80, 20, 80, 20),
    forecast_wind_gust = c(20, 20, 80, 20),
    forecast_hail_proxy = c(0, 0, 0, 0),
    forecast_flash_flood = c(80, 20, 20, 20),
    obs_delta_min = c(0, 0, 0, 0),
    obs_rain_10min_mm = c(3, 0, 0, 0),
    obs_rain_mmh = c(18, 0, 0, 0),
    obs_wind_kmh = c(10, 10, 10, 10),
    obs_gust_kmh = c(NA, NA, 80, 10),
    obs_qnh_hpa = c(1005, 1005, 1005, 1005),
    obs_temp_c = c(23, 23, 23, 23),
    obs_wx = c("", "", "TSRA", ""),
    obs_rain_heavy = c(1, 0, 0, 0),
    obs_rain_torrential = c(0, 0, 0, 0),
    obs_storm = c(1, 0, 1, 0),
    obs_gust70 = c(NA, NA, 1, 0),
    obs_gust90 = c(NA, NA, 0, 0)
  )
  built <- build_artifact(df, "selftest.csv", threshold = 50, tolerance_min = 15)
  art <- built$artifact
  stopifnot(art$schema == SCHEMA)
  stopifnot(art$sample$n_pairs == 4L)
  stopifnot(art$skill_claim == FALSE && art$descriptive_only == TRUE)
  rows <- built$summary
  rain_all <- rows[rows$metric == "rain_heavy_ge15mmh" & rows$lead_window == "all", ]
  stopifnot(nrow(rain_all) == 1L)
  stopifnot(rain_all$hits == 1L && rain_all$misses == 0L &&
              rain_all$false_alarms == 1L && rain_all$correct_negatives == 2L)
  stopifnot(abs(rain_all$pod - 1) < 1e-9)
  stopifnot(abs(rain_all$far - 0.5) < 1e-9)
  stopifnot(abs(rain_all$csi - 0.5) < 1e-9)
  stopifnot(rain_all$sample_sufficient == FALSE)
  stopifnot(rain_all$metric_status == "insufficient_sample")
  gust_all <- rows[rows$metric == "gust_ge70kmh" & rows$lead_window == "all", ]
  stopifnot(nrow(gust_all) == 1L && gust_all$n == 2L)
  stopifnot(gust_all$hits == 1L && gust_all$correct_negatives == 1L)
  win_0_3 <- rows[rows$metric == "rain_heavy_ge15mmh" & rows$lead_window == "0-3h", ]
  stopifnot(nrow(win_0_3) == 1L && win_0_3$n == 2L)
  cat("score_station_verification.R --selftest: OK\n")
}

if (has_flag("--selftest")) {
  run_selftest()
  quit(save = "no", status = 0)
}

input <- arg_value("--input", "datos/outputs/station_verification_pairs.csv")
out_json <- arg_value("--out-json", "datos/outputs/station_verification.json")
out_csv <- arg_value("--out-csv", "datos/outputs/station_verification_summary.csv")
threshold <- as.numeric(arg_value("--index-threshold", 50))
tolerance <- as.numeric(arg_value("--tolerance-min", 15))
score_from_file(input, out_json, out_csv, threshold, tolerance)
cat(sprintf("station verification artifact: %s\n", out_json))
