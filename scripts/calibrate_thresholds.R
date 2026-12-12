#!/usr/bin/env Rscript
# Threshold calibration harness for Ara Alert.
#
# Calibrates ordered yellow/orange/red probability thresholds from the same
# event-level table used by scripts/verify_forecasts.R:
#
#   event_id, regime, lead_window, forecast_prob, observed
#
# Optional columns forecast_gust and forecast_rain trigger a secondary
# magnitude calibration (km/h and mm/h, assumed units).
#
# The rule is deliberately explicit:
#   * grid search over candidate thresholds;
#   * a level is feasible only if FAR <= MAX_FAR and POD >= MIN_POD;
#   * among feasible candidates, maximise CSI;
#   * amarillo < naranja < rojo with a minimum separation of MIN_SEPARATION.
# If no triple satisfies the rule, the report status is "insufficient_data"
# and thresholds are null. Values are never invented.
#
# Usage:
#   Rscript scripts/calibrate_thresholds.R --selftest
#   Rscript scripts/calibrate_thresholds.R \
#     --input tests/datos_mock/forecasts_mock.csv \
#     --boot 200 --out datos/outputs/calibration_report.json
#
# The script does not modify config.yml, the SAP or any existing file. It only
# writes the requested JSON report.

suppressPackageStartupMessages({
  library(jsonlite)
})

# Deterministic bootstrap. The workspace standard uses L'Ecuyer-CMRG.
RNGkind("L'Ecuyer-CMRG")
set.seed(20261208)

SCHEMA <- "ara-alert/calibration-report/v1"
LEVELS <- c("amarillo", "naranja", "rojo")

MAX_FAR <- 0.30
MIN_POD <- 0.60
MIN_SEPARATION <- 0.05
GRID_STEP <- 0.01
DESCRIPTIVE_LIMIT <- 30L
MIN_EVENTS <- 2L

REQUIRED_COLUMNS <- c("event_id", "regime", "lead_window", "forecast_prob", "observed")
OPTIONAL_MAGNITUDE <- c("forecast_gust", "forecast_rain")

arg_value <- function(name, default = NULL) {
  args <- commandArgs(trailingOnly = TRUE)
  hit <- which(args == name)
  if (length(hit) == 0) return(default)
  if (hit == length(args)) stop("Missing value for ", name)
  args[hit + 1]
}

has_flag <- function(name) name %in% commandArgs(trailingOnly = TRUE)

na_thresholds <- function() {
  setNames(as.list(rep(NA_real_, length(LEVELS))), LEVELS)
}

na_overall <- function() {
  setNames(lapply(LEVELS, function(level) {
    list(
      threshold = NA_real_,
      n = NA_integer_,
      hits = NA_integer_,
      false_alarms = NA_integer_,
      misses = NA_integer_,
      correct_negatives = NA_integer_,
      pod = NA_real_,
      far = NA_real_,
      csi = NA_real_,
      bias = NA_real_,
      brier = NA_real_,
      brier_skill = NA_real_
    )
  }), LEVELS)
}

contingency <- function(values, obs, threshold) {
  alert <- values >= threshold
  event <- obs == 1
  h <- sum(alert & event)
  f <- sum(alert & !event)
  m <- sum(!alert & event)
  c <- sum(!alert & !event)
  n <- h + f + m + c
  pod <- if (h + m > 0) h / (h + m) else NA_real_
  far <- if (h + f > 0) f / (h + f) else NA_real_
  csi <- if (h + m + f > 0) h / (h + m + f) else NA_real_
  bias <- if (h + m > 0) (h + f) / (h + m) else NA_real_
  list(
    n = n, h = h, f = f, m = m, c = c,
    pod = pod, far = far, csi = csi, bias = bias
  )
}

brier_metrics <- function(score_values, obs, ref_rate) {
  brier <- mean((score_values - obs)^2)
  ref <- mean((ref_rate - obs)^2)
  skill <- if (is.finite(ref) && ref > 0) 1 - brier / ref else NA_real_
  list(brier = brier, brier_skill = skill)
}

# score_values is the quantity used for the Brier score. For a probability
# calibration it is forecast_prob; for a magnitude calibration it is the
# deterministic exceedance indicator (0/1), which is coarse and labelled as such.
metrics_for_threshold <- function(values, obs, threshold,
                                  score_values = values, ref_rate = mean(obs)) {
  ct <- contingency(values, obs, threshold)
  bm <- brier_metrics(score_values, obs, ref_rate)
  list(
    threshold = threshold,
    n = ct$n,
    hits = ct$h,
    false_alarms = ct$f,
    misses = ct$m,
    correct_negatives = ct$c,
    pod = ct$pod,
    far = ct$far,
    csi = ct$csi,
    bias = ct$bias,
    brier = bm$brier,
    brier_skill = bm$brier_skill
  )
}

# Sequential grid search. Candidates are ascending. For each level the lowest
# threshold that attains the maximum CSI among feasible candidates is chosen
# (earliest warning under the same skill guarantee). The next level starts at
# least MIN_SEPARATION above the previous threshold.
select_levels <- function(values, obs, candidates,
                          max_far = MAX_FAR, min_pod = MIN_POD,
                          min_sep = MIN_SEPARATION) {
  candidates <- sort(unique(candidates[is.finite(candidates)]))
  thresholds <- na_thresholds()
  detail <- list()
  prev <- NA_real_

  if (length(candidates) == 0) {
    return(list(status = "insufficient_data", thresholds = thresholds,
                failed_level = "amarillo", detail = detail))
  }

  for (i in seq_along(LEVELS)) {
    level <- LEVELS[i]
    if (i == 1) {
      cand <- candidates
    } else {
      cand <- candidates[candidates >= prev + min_sep - 1e-9]
    }
    if (length(cand) == 0) {
      return(list(status = "insufficient_data", thresholds = thresholds,
                  failed_level = level, detail = detail))
    }

    ct <- lapply(cand, function(t) contingency(values, obs, t))
    pod <- vapply(ct, `[[`, numeric(1), "pod")
    far <- vapply(ct, `[[`, numeric(1), "far")
    csi <- vapply(ct, `[[`, numeric(1), "csi")

    feasible <- is.finite(pod) & is.finite(far) &
      (pod >= min_pod - 1e-9) & (far <= max_far + 1e-9)

    if (!any(feasible)) {
      return(list(status = "insufficient_data", thresholds = thresholds,
                  failed_level = level, detail = detail))
    }

    best <- max(csi[feasible])
    pick <- which(feasible & (csi >= best - 1e-9))[1]
    thresholds[[level]] <- cand[pick]
    prev <- thresholds[[level]]

    detail[[level]] <- list(
      threshold = cand[pick],
      pod = pod[pick],
      far = far[pick],
      csi = csi[pick],
      n_candidates = length(cand),
      n_feasible = sum(feasible)
    )
  }

  list(status = "ok", thresholds = thresholds, failed_level = NULL, detail = detail)
}

fold_metrics <- function(test_values, test_obs, thresholds, score_mode, ref_rate) {
  setNames(lapply(LEVELS, function(level) {
    t <- thresholds[[level]]
    score_values <- if (identical(score_mode, "value")) {
      test_values
    } else {
      as.numeric(test_values >= t)
    }
    metrics_for_threshold(
      test_values, test_obs, t,
      score_values = score_values, ref_rate = ref_rate
    )
  }), LEVELS)
}

# Leave-one-event-out. Thresholds are refitted on the remaining events and
# evaluated on the held-out event only. Folds without both classes in training
# are reported as insufficient instead of being silently dropped.
loeo_folds <- function(df, value_col, candidates, score_mode,
                       max_far = MAX_FAR, min_pod = MIN_POD,
                       min_sep = MIN_SEPARATION) {
  ids <- unique(df$event_id)
  folds <- vector("list", length(ids))

  for (i in seq_along(ids)) {
    held <- ids[i]
    train <- df[df$event_id != held, , drop = FALSE]
    test <- df[df$event_id == held, , drop = FALSE]

    if (nrow(train) < 2 || !any(train$observed == 1) || !any(train$observed == 0)) {
      folds[[i]] <- list(
        fold = i,
        held_out_event = held,
        n_train = nrow(train),
        n_test = nrow(test),
        status = "insufficient_data",
        thresholds = na_thresholds(),
        metrics = NULL,
        note = "training fold lacks both observed classes"
      )
      next
    }

    sel <- select_levels(
      train[[value_col]], train$observed, candidates,
      max_far = max_far, min_pod = min_pod, min_sep = min_sep
    )

    if (!identical(sel$status, "ok")) {
      folds[[i]] <- list(
        fold = i,
        held_out_event = held,
        n_train = nrow(train),
        n_test = nrow(test),
        status = "insufficient_data",
        thresholds = na_thresholds(),
        metrics = NULL,
        note = paste0("no feasible threshold in training fold (level: ",
                      sel$failed_level, ")")
      )
      next
    }

    folds[[i]] <- list(
      fold = i,
      held_out_event = held,
      n_train = nrow(train),
      n_test = nrow(test),
      status = "ok",
      thresholds = sel$thresholds,
      metrics = fold_metrics(
        test[[value_col]], test$observed, sel$thresholds,
        score_mode = score_mode, ref_rate = mean(train$observed)
      ),
      note = NULL
    )
  }

  folds
}

pooled_oof <- function(folds) {
  out <- setNames(lapply(LEVELS, function(level) {
    h <- f <- m <- cc <- 0L
    for (fold in folds) {
      if (!identical(fold$status, "ok")) next
      mt <- fold$metrics[[level]]
      h <- h + mt[["hits"]]
      f <- f + mt[["false_alarms"]]
      m <- m + mt[["misses"]]
      cc <- cc + mt[["correct_negatives"]]
    }
    n <- h + f + m + cc
    list(
      n = n,
      hits = h,
      false_alarms = f,
      misses = m,
      correct_negatives = cc,
      pod = if (h + m > 0) h / (h + m) else NA_real_,
      far = if (h + f > 0) f / (h + f) else NA_real_,
      csi = if (h + m + f > 0) h / (h + m + f) else NA_real_,
      bias = if (h + m > 0) (h + f) / (h + m) else NA_real_
    )
  }), LEVELS)
  out
}

summarize_loeo <- function(folds) {
  if (length(folds) == 0) {
    return(list(
      n_folds = 0L,
      n_feasible_folds = 0L,
      mean = NULL,
      pooled = NULL,
      thresholds_median = na_thresholds(),
      thresholds_min = na_thresholds(),
      thresholds_max = na_thresholds(),
      note = "leave-one-event-out not possible (fewer than two events)"
    ))
  }

  ok <- vapply(folds, function(f) identical(f$status, "ok"), logical(1))
  metric_names <- c("pod", "far", "csi", "bias", "brier", "brier_skill")

  mean_block <- setNames(lapply(LEVELS, function(level) {
    setNames(lapply(metric_names, function(metric) {
      vals <- vapply(folds[ok], function(f) f$metrics[[level]][[metric]], numeric(1))
      finite <- vals[is.finite(vals)]
      list(
        mean = if (length(finite)) mean(finite) else NA_real_,
        n = length(finite)
      )
    }), metric_names)
  }), LEVELS)

  threshold_summary <- function(fun) {
    setNames(lapply(LEVELS, function(level) {
      vals <- vapply(folds[ok], function(f) f$thresholds[[level]], numeric(1))
      vals <- vals[is.finite(vals)]
      if (length(vals)) fun(vals) else NA_real_
    }), LEVELS)
  }

  list(
    n_folds = length(folds),
    n_feasible_folds = sum(ok),
    mean = mean_block,
    pooled = pooled_oof(folds),
    thresholds_median = threshold_summary(stats::median),
    thresholds_min = threshold_summary(min),
    thresholds_max = threshold_summary(max),
    note = paste0(
      "Thresholds are refitted in each training fold; metrics are computed on ",
      "the held-out event with the training-fold climatology as BSS reference."
    )
  )
}

bootstrap_block <- function(df, value_col, thresholds, B, score_mode) {
  ids <- unique(df$event_id)
  if (B < 1 || length(ids) < 2) return(NULL)

  metric_names <- c("pod", "far", "csi", "bias", "brier", "brier_skill")
  arr <- array(
    NA_real_,
    dim = c(B, length(LEVELS), length(metric_names)),
    dimnames = list(NULL, LEVELS, metric_names)
  )

  for (b in seq_len(B)) {
    draw <- sample(ids, length(ids), replace = TRUE)
    rows <- do.call(rbind, lapply(draw, function(id) {
      df[df$event_id == id, , drop = FALSE]
    }))
    ref <- mean(rows$observed)
    for (level in LEVELS) {
      t <- thresholds[[level]]
      sv <- if (identical(score_mode, "value")) {
        rows[[value_col]]
      } else {
        as.numeric(rows[[value_col]] >= t)
      }
      mt <- metrics_for_threshold(
        rows[[value_col]], rows$observed, t,
        score_values = sv, ref_rate = ref
      )
      arr[b, level, ] <- unlist(mt[metric_names], use.names = FALSE)
    }
  }

  q <- function(x) {
    x <- x[is.finite(x)]
    if (!length(x)) return(c(NA_real_, NA_real_))
    as.numeric(stats::quantile(x, probs = c(0.025, 0.975), names = FALSE))
  }

  by_level <- setNames(lapply(LEVELS, function(level) {
    setNames(lapply(metric_names, function(metric) {
      x <- arr[, level, metric]
      list(
        mean = if (any(is.finite(x))) mean(x, na.rm = TRUE) else NA_real_,
        ci95 = I(q(x))
      )
    }), metric_names)
  }), LEVELS)

  list(B = B, by_level = by_level)
}

calibrate_block <- function(df, value_col, candidates, score_mode, B,
                            min_sep, max_far = MAX_FAR, min_pod = MIN_POD) {
  values <- df[[value_col]]

  sel <- select_levels(
    values, df$observed, candidates,
    max_far = max_far, min_pod = min_pod, min_sep = min_sep
  )

  if (!identical(sel$status, "ok")) {
    folds <- loeo_folds(
      df, value_col, candidates, score_mode,
      max_far = max_far, min_pod = min_pod, min_sep = min_sep
    )
    return(list(
      status = "insufficient_data",
      thresholds = na_thresholds(),
      failed_level = sel$failed_level,
      detail = sel$detail,
      overall = na_overall(),
      folds = folds,
      loeo = summarize_loeo(folds),
      bootstrap = NULL
    ))
  }

  overall <- setNames(lapply(LEVELS, function(level) {
    t <- sel$thresholds[[level]]
    sv <- if (identical(score_mode, "value")) values else as.numeric(values >= t)
    metrics_for_threshold(
      values, df$observed, t,
      score_values = sv, ref_rate = mean(df$observed)
    )
  }), LEVELS)

  folds <- loeo_folds(
    df, value_col, candidates, score_mode,
    max_far = max_far, min_pod = min_pod, min_sep = min_sep
  )

  list(
    status = "ok",
    thresholds = sel$thresholds,
    failed_level = NULL,
    detail = sel$detail,
    overall = overall,
    folds = folds,
    loeo = summarize_loeo(folds),
    bootstrap = bootstrap_block(df, value_col, sel$thresholds, B, score_mode)
  )
}

magnitude_grid <- function(x) {
  x <- x[is.finite(x)]
  if (length(x) < 2) return(numeric(0))
  r <- range(x)
  if (!is.finite(r[1]) || r[1] == r[2]) return(numeric(0))
  step <- (r[2] - r[1]) / 100
  unique(round(seq(r[1], r[2], by = step), 4))
}

build_report <- function(df, input, B, generated, mock) {
  n_events <- length(unique(df$event_id))
  n_rows <- nrow(df)
  descriptive_only <- n_events < DESCRIPTIVE_LIMIT
  notes <- character(0)

  if (isTRUE(mock)) {
    notes <- c(notes, paste0(
      "Synthetic mock input: thresholds and metrics are a harness demonstration, ",
      "not an operational calibration result."
    ))
  }
  notes <- c(notes, paste0(
    "Thresholds are not applied automatically to config.yml, the SAP or the ",
    "operational rule engine; they require a frozen model version and the ",
    "v0.1-sap-frozen tag before any use."
  ))
  if (descriptive_only) {
    notes <- c(notes, sprintf(
      "Fewer than %d events: results are descriptive only (SAP section 9).",
      DESCRIPTIVE_LIMIT
    ))
  }

  has_both_classes <- any(df$observed == 1) && any(df$observed == 0)
  structural_ok <- n_events >= MIN_EVENTS && has_both_classes

  if (!structural_ok) {
    reason <- if (n_events < MIN_EVENTS) {
      "fewer than two events"
    } else if (!any(df$observed == 1)) {
      "no observed events (no positives)"
    } else {
      "no observed non-events (no negatives)"
    }
    notes <- c(notes, sprintf(
      "insufficient_data: %s; thresholds are null by design.", reason
    ))
    block <- list(
      status = "insufficient_data",
      thresholds = na_thresholds(),
      failed_level = NULL,
      detail = list(),
      overall = na_overall(),
      folds = list(),
      loeo = NULL,
      bootstrap = NULL
    )
    status_reason <- reason
  } else {
    candidates <- round(seq(GRID_STEP, 1 - GRID_STEP, by = GRID_STEP), 2)
    block <- calibrate_block(
      df, "forecast_prob", candidates, score_mode = "value", B = B,
      min_sep = MIN_SEPARATION
    )
    status_reason <- if (identical(block$status, "ok")) {
      NA_character_
    } else {
      sprintf("constraint_not_met_at_%s", block$failed_level)
    }
  }

  if (!identical(block$status, "ok")) {
    notes <- c(notes, paste0(
      "No threshold triple satisfied FAR <= ", MAX_FAR, " and POD >= ", MIN_POD,
      " with the required ordering and minimum separation; null thresholds ",
      "are returned instead of invented values."
    ))
  }

  magnitude <- list()
  for (col in intersect(OPTIONAL_MAGNITUDE, names(df))) {
    sub <- df[is.finite(df[[col]]), , drop = FALSE]
    if (nrow(sub) < 2) next

    units <- if (identical(col, "forecast_gust")) "km/h" else "mm/h"
    hazard <- if (identical(col, "forecast_gust")) "severe_wind" else "torrential_rain"
    cand <- magnitude_grid(sub[[col]])
    rng <- range(sub[[col]], na.rm = TRUE)
    mag_sep <- if (is.finite(diff(rng))) 0.05 * diff(rng) else 0

    if (length(cand) < 3) {
      magnitude[[col]] <- list(
        column = col,
        units = units,
        hazard = hazard,
        n_rows = nrow(sub),
        n_events = length(unique(sub$event_id)),
        status = "insufficient_data",
        thresholds = na_thresholds(),
        failed_level = NULL,
        detail = list(),
        overall = na_overall(),
        folds = list(),
        loeo = NULL,
        bootstrap = NULL,
        note = "fewer than three distinct magnitude candidates"
      )
      next
    }

    mb <- calibrate_block(
      sub, col, cand, score_mode = "alert", B = B,
      min_sep = mag_sep, max_far = MAX_FAR, min_pod = MIN_POD
    )
    magnitude[[col]] <- c(
      list(
        column = col,
        units = units,
        hazard = hazard,
        n_rows = nrow(sub),
        n_events = length(unique(sub$event_id)),
        note = paste0(
          "Rows must be hazard-specific for this magnitude threshold to be ",
          "valid; BSS uses the deterministic exceedance indicator as a 0/1 ",
          "probability."
        )
      ),
      mb
    )
  }

  thresholds <- if (identical(block$status, "ok")) block$thresholds else na_thresholds()
  overall <- if (identical(block$status, "ok")) block$overall else na_overall()

  list(
    schema = SCHEMA,
    generated_utc = generated,
    input = input,
    mock = isTRUE(mock),
    n_rows = n_rows,
    n_events = n_events,
    status = block$status,
    status_reason = status_reason,
    descriptive_only = descriptive_only,
    applied_to_sap = FALSE,
    calibration_variable = "forecast_prob",
    constraints = list(
      objective = "maximize_csi",
      max_far = MAX_FAR,
      min_pod = MIN_POD,
      min_separation = MIN_SEPARATION,
      grid_step = GRID_STEP,
      levels = I(LEVELS),
      ordering = "amarillo <= naranja <= rojo",
      tie_break = "lowest threshold within the maximum-CSI plateau",
      bss_reference = paste0(
        "climatology of the evaluated sample; training-fold climatology in LOEO"
      ),
      bootstrap = "block bootstrap by event",
      descriptive_limit_events = DESCRIPTIVE_LIMIT
    ),
    thresholds = thresholds,
    overall = overall,
    folds = block$folds,
    loeo = block$loeo,
    bootstrap = block$bootstrap,
    magnitude_thresholds = if (length(magnitude)) magnitude else NA,
    notes = I(unique(notes))
  )
}

validate_input <- function(df) {
  missing <- setdiff(REQUIRED_COLUMNS, names(df))
  if (length(missing)) {
    stop("Missing columns: ", paste(missing, collapse = ", "))
  }

  if (anyNA(df$event_id) || any(!nzchar(as.character(df$event_id)))) {
    stop("event_id must be present and non-empty")
  }
  if (anyNA(df$regime) || anyNA(df$lead_window)) {
    stop("regime and lead_window must be present")
  }

  df$forecast_prob <- suppressWarnings(as.numeric(df$forecast_prob))
  obs_num <- suppressWarnings(as.numeric(df$observed))

  if (anyNA(df$forecast_prob) ||
      any(!is.finite(df$forecast_prob)) ||
      any(df$forecast_prob < 0 | df$forecast_prob > 1)) {
    stop("forecast_prob must be numeric and in [0, 1]")
  }
  if (anyNA(obs_num) || any(!is.finite(obs_num)) || any(!obs_num %in% c(0, 1))) {
    stop("observed must be 0/1")
  }
  df$observed <- as.integer(obs_num)

  for (col in intersect(OPTIONAL_MAGNITUDE, names(df))) {
    raw <- df[[col]]
    num <- suppressWarnings(as.numeric(raw))
    if (any(is.na(num) & !is.na(raw))) {
      stop(col, " must be numeric where present")
    }
    df[[col]] <- num
    if (all(is.na(num))) {
      warning("Optional column ", col, " has no finite values and is ignored")
    }
  }

  df
}

selftest <- function() {
  # Separable case: positive events have high probabilities for the first two
  # lead windows; negative events stay below 0.5. Magnitude columns are also
  # separable, so the optional block is exercised.
  sep <- data.frame(
    event_id = rep(c("P1", "P2", "P3", "P4", "P5", "N1", "N2", "N3", "N4", "N5"),
                   each = 4),
    regime = rep(c(rep("MCS", 5), rep("isolated", 5)), each = 4),
    lead_window = rep(c("0-30min", "30-120min", "2-6h", "6-18h"), 10),
    forecast_prob = c(
      0.95, 0.85, 0.30, 0.20,
      0.90, 0.80, 0.28, 0.18,
      0.92, 0.82, 0.32, 0.22,
      0.88, 0.78, 0.26, 0.16,
      0.94, 0.84, 0.29, 0.19,
      0.50, 0.35, 0.20, 0.10,
      0.48, 0.33, 0.18, 0.08,
      0.46, 0.31, 0.16, 0.06,
      0.44, 0.29, 0.14, 0.04,
      0.42, 0.27, 0.12, 0.02
    ),
    observed = c(rep(c(1, 1, 0, 0), 5), rep(0, 20)),
    forecast_gust = c(
      120, 110, 60, 40, 115, 105, 55, 35, 118, 108, 58, 38,
      112, 102, 52, 32, 116, 106, 56, 36,
      60, 50, 30, 20, 58, 48, 28, 18, 56, 46, 26, 16,
      54, 44, 24, 14, 52, 42, 22, 12
    ),
    forecast_rain = c(
      40, 35, 8, 3, 38, 33, 7, 2, 39, 34, 9, 4, 37, 32, 6, 1,
      36, 31, 5, 2,
      10, 6, 3, 1, 9, 5, 2, 1, 8, 5, 2, 1,
      7, 4, 2, 1, 6, 4, 2, 1
    ),
    stringsAsFactors = FALSE
  )

  report_ok <- build_report(
    sep, "selftest:separable", B = 50,
    generated = "2026-01-01T00:00:00Z", mock = TRUE
  )

  stopifnot(identical(report_ok$status, "ok"))
  stopifnot(all(is.finite(unlist(report_ok$thresholds))))
  stopifnot(report_ok$thresholds$amarillo < report_ok$thresholds$naranja)
  stopifnot(report_ok$thresholds$naranja < report_ok$thresholds$rojo)
  stopifnot(report_ok$overall$amarillo[["pod"]] >= MIN_POD - 1e-9)
  stopifnot(report_ok$overall$amarillo[["far"]] <= MAX_FAR + 1e-9)
  stopifnot(report_ok$loeo$n_folds == length(unique(sep$event_id)))
  stopifnot(report_ok$loeo$n_feasible_folds == report_ok$loeo$n_folds)
  stopifnot(report_ok$loeo$mean$amarillo$pod$mean >= MIN_POD - 1e-9)
  stopifnot(!is.null(report_ok$magnitude_thresholds$forecast_gust))
  stopifnot(identical(report_ok$magnitude_thresholds$forecast_gust$status, "ok"))
  stopifnot(identical(report_ok$magnitude_thresholds$forecast_rain$status, "ok"))

  # The JSON contract must round-trip.
  js <- toJSON(report_ok, auto_unbox = TRUE, na = "null", digits = 4)
  parsed <- fromJSON(js, simplifyVector = FALSE)
  stopifnot(identical(parsed$schema, SCHEMA))
  stopifnot(identical(parsed$status, "ok"))
  stopifnot(isFALSE(parsed$applied_to_sap))

  # Insufficient case: no threshold satisfies POD >= 0.6 with FAR <= 0.3.
  ins <- data.frame(
    event_id = rep(paste0("I", 1:6), each = 2),
    regime = "isolated",
    lead_window = rep(c("0-30min", "30-120min"), 6),
    forecast_prob = c(
      0.90, 0.80, 0.80, 0.70, 0.70, 0.60,
      0.85, 0.75, 0.75, 0.65, 0.65, 0.55
    ),
    observed = c(rep(1, 6), rep(0, 6)),
    stringsAsFactors = FALSE
  )

  report_bad <- build_report(
    ins, "selftest:insufficient", B = 50,
    generated = "2026-01-01T00:00:00Z", mock = TRUE
  )

  stopifnot(identical(report_bad$status, "insufficient_data"))
  stopifnot(all(is.na(unlist(report_bad$thresholds))))
  stopifnot(is.na(report_bad$overall$amarillo[["pod"]]))
  stopifnot(length(report_bad$notes) >= 1)

  cat("calibration selftest: OK\n")
}

main <- function() {
  if (has_flag("--selftest")) {
    selftest()
    return(invisible(NULL))
  }

  input <- arg_value("--input")
  if (is.null(input)) stop("--input is required (or use --selftest)")

  B <- arg_value("--boot", "1000")
  if (!grepl("^[0-9]+$", B)) stop("--boot must be a non-negative integer")
  B <- as.integer(B)
  if (is.na(B)) stop("--boot must be a non-negative integer")

  out <- arg_value("--out", "datos/outputs/calibration_report.json")
  generated <- arg_value(
    "--generated-utc",
    format(Sys.time(), "%Y-%m-%dT%H:%M:%SZ", tz = "UTC")
  )
  mock <- has_flag("--mock") || grepl("mock", basename(input), ignore.case = TRUE)

  if (!file.exists(input)) stop("Input file not found: ", input)
  df <- read.csv(input, stringsAsFactors = FALSE, check.names = FALSE)
  df <- validate_input(df)

  report <- build_report(df, input, B, generated, mock)

  dir.create(dirname(out), recursive = TRUE, showWarnings = FALSE)
  write_json(report, out, pretty = TRUE, auto_unbox = TRUE, na = "null", digits = 4)

  cat(sprintf(
    "calibration: %d rows, %d events, status %s\n",
    report$n_rows, report$n_events, report$status
  ))

  if (identical(report$status, "ok")) {
    cat(sprintf(
      "thresholds: amarillo %.2f  naranja %.2f  rojo %.2f\n",
      report$thresholds$amarillo, report$thresholds$naranja, report$thresholds$rojo
    ))
    if (!is.null(report$loeo) && report$loeo$n_feasible_folds > 0) {
      cat(sprintf(
        "LOEO mean: POD %.3f  FAR %.3f  CSI %.3f  BSS %.3f\n",
        report$loeo$mean$amarillo$pod$mean,
        report$loeo$mean$amarillo$far$mean,
        report$loeo$mean$amarillo$csi$mean,
        report$loeo$mean$amarillo$brier_skill$mean
      ))
    }
  } else {
    cat("insufficient_data: thresholds not returned\n")
  }

  cat("report:", out, "\n")
}

main()
