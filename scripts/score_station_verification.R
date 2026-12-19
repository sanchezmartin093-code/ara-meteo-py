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
  list(name = "rain_heavy_ge15mmh_rate", forecast = "forecast_rain_mmh", observed = "obs_rain_heavy", cut = 15),
  list(name = "rain_torrential_ge30mmh", forecast = "forecast_rain", observed = "obs_rain_torrential"),
  list(name = "rain_torrential_ge30mmh_rate", forecast = "forecast_rain_mmh", observed = "obs_rain_torrential", cut = 30),
  list(name = "rain_torrential_ge30mmh_p30", forecast = "forecast_rain_torrential", observed = "obs_rain_torrential"),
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
                       threshold, index_threshold = 50,
                       threshold_kind = "index_0_100") {
  f <- suppressWarnings(as.numeric(df[[field]]))
  o <- suppressWarnings(as.numeric(df[[observed_col]]))
  valid <- is.finite(f) & is.finite(o)
  f <- f[valid]
  o <- o[valid]
  n <- length(f)
  if (n == 0) {
    return(list(
      metric = spec_name, field = field, observed_event = observed_col,
      lead_window = lead_window,
      index_threshold = if (threshold_kind == "index_0_100") threshold else NA_real_,
      threshold = threshold, threshold_kind = threshold_kind,
      n = 0L, positives = 0L, negatives = 0L,
      hits = 0L, misses = 0L, false_alarms = 0L, correct_negatives = 0L,
      pod = NA_real_, pod_ci95_low = NA_real_, pod_ci95_high = NA_real_,
      far = NA_real_, far_ci95_low = NA_real_, far_ci95_high = NA_real_,
      csi = NA_real_, bias = NA_real_, accuracy = NA_real_,
      brier_index_descriptive = NA_real_, sample_sufficient = FALSE,
      metric_status = "no_rows"
    ))
  }
  pred <- f >= threshold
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
    lead_window = lead_window,
    index_threshold = if (threshold_kind == "index_0_100") threshold else NA_real_,
    threshold = threshold, threshold_kind = threshold_kind,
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

build_artifact <- function(df_raw, input_path, threshold = 50, tolerance_min = 15,
                           include_legacy = FALSE) {
  df <- df_raw
  need <- c("lead_hours", "station_id", "cycle_utc", "valid_utc", "source",
            "hazard_model_version")
  for (col in need) if (!col %in% names(df)) df[[col]] <- NA
  df$hazard_model_version <- as.character(df$hazard_model_version)
  df$hazard_model_version[is.na(df$hazard_model_version)] <- ""
  df$hazard_model_version <- trimws(df$hazard_model_version)
  rows_input <- nrow(df)
  has_version <- nzchar(df$hazard_model_version)
  excluded_legacy <- if (include_legacy) 0L else as.integer(sum(!has_version))
  if (!include_legacy) df <- df[has_version, , drop = FALSE]
  num_cols <- c(
    "lead_hours", "station_lat", "station_lon", "grid_distance_km",
    "forecast_rain", "forecast_rain_mmh", "forecast_rain_torrential",
    "forecast_storm", "forecast_wind_gust",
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
      cut_value <- if (!is.null(spec$cut)) spec$cut else threshold
      cut_kind <- if (!is.null(spec$cut)) "mm_per_h" else "index_0_100"
      for (win in c("all", LEAD_WINDOWS)) {
        part <- if (win == "all") df else df[which(df$lead_window == win), , drop = FALSE]
        if (nrow(part) == 0) next
        row <- metric_row(
          part, spec$name, spec$forecast, spec$observed, win,
          cut_value, index_threshold = threshold, threshold_kind = cut_kind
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
  rain_rate_skill <- list()
  if (n_pairs > 0) {
    for (win in c("all", LEAD_WINDOWS)) {
      part <- if (win == "all") df else df[which(df$lead_window == win), , drop = FALSE]
      if (nrow(part) == 0) next
      f <- suppressWarnings(as.numeric(part$forecast_rain_mmh))
      o <- suppressWarnings(as.numeric(part$obs_rain_mmh))
      ok <- is.finite(f) & is.finite(o)
      n <- sum(ok)
      if (n == 0) next
      f <- f[ok]
      o <- o[ok]
      corr <- if (n >= 3 && stats::sd(f) > 0 && stats::sd(o) > 0) {
        stats::cor(f, o)
      } else {
        NA_real_
      }
      rain_rate_skill[[length(rain_rate_skill) + 1]] <- list(
        lead_window = win,
        n = as.integer(n),
        forecast_mean_mmh = round(mean(f), 3),
        observed_mean_mmh = round(mean(o), 3),
        bias_mmh = round(mean(f) - mean(o), 3),
        mae_mmh = round(mean(abs(f - o)), 3),
        rmse_mmh = round(sqrt(mean((f - o)^2)), 3),
        correlation = if (is.finite(corr)) round(corr, 3) else NA_real_
      )
    }
  }
  station_rain_rate <- list()
  if (n_pairs > 0 && "station_id" %in% names(df)) {
    ok <- is.finite(df$forecast_rain_mmh) & is.finite(df$obs_rain_mmh)
    d <- df[ok, , drop = FALSE]
    if (nrow(d) > 0) {
      groups <- split(d, d$station_id)
      for (sid in names(groups)) {
        g <- groups[[sid]]
        nn <- nrow(g)
        if (nn == 0) next
        name_val <- if ("station_name" %in% names(g)) {
          vals <- g$station_name[!is.na(g$station_name) & nzchar(as.character(g$station_name))]
          if (length(vals)) as.character(vals[[1]]) else as.character(sid)
        } else as.character(sid)
        src_val <- if ("source" %in% names(g)) {
          vals <- g$source[!is.na(g$source) & nzchar(as.character(g$source))]
          if (length(vals)) as.character(vals[[1]]) else "unknown"
        } else "unknown"
        f <- g$forecast_rain_mmh
        o <- g$obs_rain_mmh
        station_rain_rate[[length(station_rain_rate) + 1]] <- list(
          station_id = as.character(sid),
          station_name = name_val,
          source = src_val,
          n = as.integer(nn),
          forecast_mean_mmh = round(mean(f), 3),
          observed_mean_mmh = round(mean(o), 3),
          bias_mmh = round(mean(f) - mean(o), 3),
          mae_mmh = round(mean(abs(f - o)), 3),
          rmse_mmh = round(sqrt(mean((f - o)^2)), 3)
        )
      }
    }
  }
  sources <- if (n_pairs > 0) as.list(table(df$source)) else list()
  lead_counts <- if (n_pairs > 0) as.list(table(df$lead_window, useNA = "no")) else list()
  version_counts <- if (n_pairs > 0) as.list(table(df$hazard_model_version)) else list()
  valid_first <- if (n_pairs > 0 && any(is.finite(as.POSIXct(df$valid_utc, tz = "UTC")))) {
    min(df$valid_utc, na.rm = TRUE)
  } else ""
  valid_last <- if (n_pairs > 0) max(df$valid_utc, na.rm = TRUE) else ""
  station_distance_mean <- if (n_pairs > 0 && any(is.finite(df$grid_distance_km))) {
    round(mean(df$grid_distance_km, na.rm = TRUE), 2)
  } else NA_real_
  sample_info <- list(
    rows_input = as.integer(rows_input),
    n_pairs = as.integer(n_pairs),
    excluded_legacy_rows = as.integer(excluded_legacy),
    hazard_model_versions = version_counts,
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
    rain_rate_skill = rain_rate_skill,
    rain_rate_by_station = station_rain_rate,
    limitations = c(
      "Los campos 0-100 son índices de peligro, no probabilidades calibradas.",
      "La verdad proviene de una red escasa (DMH EMAs, OMBG y METAR); no hay radar operativo.",
      "La lluvia METAR no es una cantidad medida; solo DMH EMA y OMBG aportan lluvia.",
      "La lluvia OMBG se reconstruye desde dailyrainin y puede tener cadencia irregular.",
      "Los umbrales de evento observado son >=15 y >=30 mm/h (lluvia) y >=70/>=90 km/h (ráfaga).",
      "Por defecto se excluyen filas sin hazard_model_version (snapshots legacy previos al fix de QPF); usar --include-legacy para incluirlas.",
      "La tasa pronosticada rain_mmh es un QPF determinista multi-modelo (GFS/ECMWF); no es una probabilidad.",
      "rain_rate_by_station es diagnóstico descriptivo de sesgo por estación; no aplica corrección MOS hasta que la muestra por estación sea suficiente.",
      "Un estrato con <30 positivos o <30 negativos se marca insufficient_sample."
    )
  )
  list(artifact = artifact, summary = summary_rows, rain_rate = rain_rate_skill)
}

score_from_file <- function(input_path, out_json, out_csv, threshold = 50,
                            tolerance_min = 15, include_legacy = FALSE) {
  if (!file.exists(input_path)) stop("Missing input CSV: ", input_path)
  df <- read.csv(
    input_path, stringsAsFactors = FALSE, check.names = FALSE,
    na.strings = c("", "NA")
  )
  built <- build_artifact(df, input_path, threshold, tolerance_min, include_legacy)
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
    hazard_model_version = rep("qpf-v3-ecmwf-blend", 4),
    grid_distance_km = c(2, 2, 5, 5),
    forecast_rain = c(80, 20, 80, 20),
    forecast_rain_mmh = c(20, 5, 4, 0),
    forecast_rain_torrential = c(80, 20, 20, 0),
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
  rate_all <- rows[rows$metric == "rain_heavy_ge15mmh_rate" & rows$lead_window == "all", ]
  stopifnot(nrow(rate_all) == 1L && rate_all$hits == 1L &&
              rate_all$misses == 0L && rate_all$false_alarms == 0L &&
              rate_all$threshold == 15 && rate_all$threshold_kind == "mm_per_h")
  p30_all <- rows[rows$metric == "rain_torrential_ge30mmh_p30" & rows$lead_window == "all", ]
  stopifnot(nrow(p30_all) == 1L && p30_all$n == 4L)
  stopifnot(length(art$rain_rate_skill) >= 1L)
  rr_all <- Filter(function(x) x$lead_window == "all", art$rain_rate_skill)[[1]]
  stopifnot(rr_all$n == 4L && abs(rr_all$mae_mmh - 2.75) < 1e-9)
  stopifnot(length(art$rain_rate_by_station) == 2L)
  st_a <- Filter(function(x) x$station_id == "A", art$rain_rate_by_station)[[1]]
  stopifnot(st_a$n == 2L && abs(st_a$bias_mmh - 3.5) < 1e-9 &&
              abs(st_a$mae_mmh - 3.5) < 1e-9)
  # Legacy rows without hazard_model_version are excluded by default.
  legacy <- df
  legacy$hazard_model_version[1] <- ""
  built_legacy <- build_artifact(legacy, "selftest.csv", include_legacy = FALSE)
  stopifnot(built_legacy$artifact$sample$excluded_legacy_rows == 1L)
  stopifnot(built_legacy$artifact$sample$n_pairs == 3L)
  built_all <- build_artifact(legacy, "selftest.csv", include_legacy = TRUE)
  stopifnot(built_all$artifact$sample$excluded_legacy_rows == 0L)
  stopifnot(built_all$artifact$sample$n_pairs == 4L)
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
include_legacy <- has_flag("--include-legacy")
score_from_file(input, out_json, out_csv, threshold, tolerance, include_legacy)
cat(sprintf("station verification artifact: %s\n", out_json))
