#!/usr/bin/env Rscript
# Gated logistic / isotonic calibration harness for the raudal index.
#
# The operational alert thresholds stay untouched until enough verified R2
# event truth exists. This script:
#   * reads a verified event feature table when present;
#   * checks the pre-declared gates (>=30 positive and >=30 negative events,
#     finite forecast_prob in [0,1], verified label qualities);
#   * refits logistic (Platt on logit score) and isotonic models in
#     leave-one-event-out and reports Brier/log-loss/AUC;
#   * otherwise writes an explicit insufficient_event_truth report and never
#     invents coefficients, curves, skill or thresholds.
#
# Expected verified input columns (CSV, RFC 4180):
#   event_id, observed (0/1), forecast_prob (0..1), label_quality
# Optional predictors (used only if all present):
#   susceptibility, burst_mm_10min, api5_mm
#
# Usage:
#   Rscript scripts/fit_raudal_calibration.R --selftest
#   Rscript scripts/fit_raudal_calibration.R \
#     --input datos/raudal/calibration_features.csv \
#     --out datos/outputs/raudal_calibration_model.json

suppressPackageStartupMessages({
  library(jsonlite)
})

MIN_POSITIVE_EVENTS <- 30L
MIN_NEGATIVE_EVENTS <- 30L
OUT_DEFAULT <- "datos/outputs/raudal_calibration_model.json"
WEB_DEFAULT <- "web/public/data/raudal_calibration_model.json"

arg_value <- function(name, default = NULL) {
  args <- commandArgs(trailingOnly = TRUE)
  hit <- which(args == name)
  if (!length(hit)) return(default)
  if (hit[1] == length(args)) stop("Missing value for ", name, call. = FALSE)
  args[hit[1] + 1]
}
has_flag <- function(name) name %in% commandArgs(trailingOnly = TRUE)

eps <- 1e-6
clamp_prob <- function(p) pmin(1 - eps, pmax(eps, p))
logit <- function(p) log(clamp_prob(p) / (1 - clamp_prob(p)))
sigmoid <- function(z) 1 / (1 + exp(-pmin(35, pmax(-35, z))))

brier_score <- function(prob, y) mean((prob - y)^2)
log_loss <- function(prob, y) {
  p <- clamp_prob(prob)
  -mean(y * log(p) + (1 - y) * log(1 - p))
}
auc_rank <- function(prob, y) {
  pos <- prob[y == 1]
  neg <- prob[y == 0]
  if (!length(pos) || !length(neg)) return(NA_real_)
  ranks <- rank(c(pos, neg), ties.method = "average")
  n1 <- length(pos)
  n0 <- length(neg)
  (sum(ranks[seq_len(n1)]) - n1 * (n1 + 1) / 2) / (n1 * n0)
}

fit_logistic <- function(x, y) {
  d <- data.frame(y = y, x = logit(x))
  model <- suppressWarnings(stats::glm(y ~ x, data = d, family = stats::binomial()))
  coefs <- stats::coef(model)
  if (length(coefs) != 2 || any(!is.finite(coefs))) {
    stop("logistic fit did not produce finite coefficients", call. = FALSE)
  }
  list(
    intercept = unname(coefs[1]),
    slope = unname(coefs[2]),
    predict = function(new_x) sigmoid(unname(coefs[1]) + unname(coefs[2]) * logit(new_x))
  )
}

fit_isotonic <- function(x, y) {
  iso <- stats::isoreg(x, y)
  # isoreg orders x internally; $x and $yf are aligned in ascending order.
  list(
    x = as.numeric(iso$x),
    y = as.numeric(pmin(1, pmax(0, iso$yf))),
    predict = function(new_x) {
      stats::approx(
        x = as.numeric(iso$x),
        y = as.numeric(pmin(1, pmax(0, iso$yf))),
        xout = new_x,
        method = "constant",
        f = 0,
        rule = 2,
        ties = mean
      )$y
    }
  )
}

metrics_block <- function(prob, y) {
  list(
    n = length(y),
    positives = as.integer(sum(y == 1)),
    brier = round(brier_score(prob, y), 6),
    log_loss = round(log_loss(prob, y), 6),
    auc = round(auc_rank(prob, y), 4)
  )
}

loeo_metrics <- function(d, model_name) {
  ids <- unique(d$event_id)
  preds <- rep(NA_real_, nrow(d))
  for (held in ids) {
    test <- d[d$event_id == held, , drop = FALSE]
    train <- d[d$event_id != held, , drop = FALSE]
    if (length(unique(train$observed)) < 2) next
    fit <- tryCatch(
      if (model_name == "logistic") fit_logistic(train$forecast_prob, train$observed)
      else fit_isotonic(train$forecast_prob, train$observed),
      error = function(e) NULL
    )
    if (is.null(fit)) next
    preds[d$event_id == held] <- fit$predict(test$forecast_prob)
  }
  ok <- is.finite(preds)
  if (!any(ok)) return(list(status = "insufficient_data", n_evaluated = 0L))
  list(
    status = "ok",
    n_evaluated = as.integer(sum(ok)),
    metrics = metrics_block(preds[ok], d$observed[ok]),
    predictions = preds
  )
}

fit_models <- function(d) {
  model_fits <- list(
    logistic = fit_logistic(d$forecast_prob, d$observed),
    isotonic = fit_isotonic(d$forecast_prob, d$observed)
  )
  loeo <- lapply(names(model_fits), function(name) loeo_metrics(d, name))
  names(loeo) <- names(model_fits)
  ok <- vapply(loeo, function(x) identical(x$status, "ok"), logical(1))
  selected <- if (any(ok)) {
    briers <- vapply(loeo[ok], function(x) x$metrics$brier, numeric(1))
    names(briers)[which.min(briers)]
  } else {
    NA_character_
  }
  grid <- seq(0.01, 0.99, by = 0.01)
  curve <- NULL
  if (is.finite(selected)) {
    pred <- model_fits[[selected]]$predict(grid)
    curve <- lapply(seq_along(grid), function(i) {
      list(score = round(grid[i], 2), calibrated_prob = round(pred[i], 4))
    })
  }
  list(
    fits = model_fits,
    loeo = loeo,
    selected = selected,
    curve = curve
  )
}

gates_for <- function(df) {
  positives <- length(unique(df$event_id[df$observed == 1]))
  negatives <- length(unique(df$event_id[df$observed == 0]))
  reasons <- character(0)
  if (nrow(df) == 0) reasons <- c(reasons, "empty_or_missing_verified_table")
  if (positives < MIN_POSITIVE_EVENTS) {
    reasons <- c(reasons, sprintf("positive_events_%d_below_%d", positives, MIN_POSITIVE_EVENTS))
  }
  if (negatives < MIN_NEGATIVE_EVENTS) {
    reasons <- c(reasons, sprintf("negative_events_%d_below_%d", negatives, MIN_NEGATIVE_EVENTS))
  }
  required <- c("event_id", "observed", "forecast_prob", "label_quality")
  missing_cols <- setdiff(required, names(df))
  if (length(missing_cols)) {
    reasons <- c(reasons, paste0("missing_columns:", paste(missing_cols, collapse = "|")))
  } else {
    if (any(!df$observed %in% c(0, 1))) reasons <- c(reasons, "observed_not_binary")
    if (any(!is.finite(df$forecast_prob)) || any(df$forecast_prob < 0 | df$forecast_prob > 1)) {
      reasons <- c(reasons, "forecast_prob_out_of_range")
    }
    bad_quality <- grepl("screening|assumed|control|unverified", df$label_quality, ignore.case = TRUE)
    if (any(bad_quality)) reasons <- c(reasons, "unverified_or_screening_labels_present")
  }
  list(
    ready = length(reasons) == 0,
    reasons = as.list(reasons),
    positives = positives,
    negatives = negatives
  )
}

insufficient_payload <- function(df, input_path) {
  gates <- gates_for(df)
  list(
    generated_utc = format(Sys.time(), "%Y-%m-%dT%H:%M:%SZ", tz = "UTC"),
    status = "insufficient_event_truth",
    calibration_ready = FALSE,
    operational_thresholds_written = FALSE,
    input = input_path,
    n_rows = nrow(df),
    n_events = length(unique(df$event_id)),
    n_positive_events = gates$positives,
    n_negative_events = gates$negatives,
    gates = list(
      min_positive_events = MIN_POSITIVE_EVENTS,
      min_negative_events = MIN_NEGATIVE_EVENTS,
      required_columns = list("event_id", "observed", "forecast_prob", "label_quality"),
      reasons = gates$reasons
    ),
    requested_models = list("logistic", "isotonic"),
    models = list(
      logistic = list(status = "not_fitted", reason = "gates_not_met"),
      isotonic = list(status = "not_fitted", reason = "gates_not_met")
    ),
    selected_model = NULL,
    loeo_metrics = NULL,
    calibrated_curve = NULL,
    note = paste(
      "No logistic/isotonic coefficients or thresholds were written:",
      "verified R2 event truth has not reached 30 positive and 30 negative events."
    )
  )
}

write_report <- function(payload, out_path, copy_web = TRUE) {
  dir.create(dirname(out_path), recursive = TRUE, showWarnings = FALSE)
  tmp <- paste0(out_path, ".tmp")
  jsonlite::write_json(payload, tmp, auto_unbox = TRUE, pretty = TRUE,
                       na = "null", null = "null", digits = NA)
  file.rename(tmp, out_path)
  if (copy_web && identical(out_path, OUT_DEFAULT)) {
    dir.create(dirname(WEB_DEFAULT), recursive = TRUE, showWarnings = FALSE)
    file.copy(out_path, WEB_DEFAULT, overwrite = TRUE)
  }
}

selftest <- function() {
  set.seed(20261219)
  n <- 80L
  x <- runif(n, 0.02, 0.98)
  y <- rbinom(n, 1, sigmoid(-0.4 + 2.4 * logit(x)))
  d <- data.frame(
    event_id = sprintf("e%03d", seq_len(n)),
    observed = y,
    forecast_prob = x,
    label_quality = "verified_r2"
  )
  gates <- gates_for(d)
  stopifnot(gates$ready)
  fits <- fit_models(d)
  stopifnot(fits$selected %in% c("logistic", "isotonic"))
  stopifnot(is.finite(fits$fits$logistic$slope), is.finite(fits$fits$logistic$intercept))
  pred_iso <- fits$fits$isotonic$predict(seq(0.05, 0.95, 0.1))
  stopifnot(all(pred_iso >= 0 & pred_iso <= 1))
  stopifnot(all(diff(fits$fits$isotonic$y) >= -1e-12))
  stopifnot(all(vapply(fits$loeo, function(z) z$status == "ok", logical(1))))
  small <- d[1:10, ]
  stopifnot(!gates_for(small)$ready)
  empty <- d[0, ]
  stopifnot(!gates_for(empty)$ready)
  cat("raudal calibration model selftest: OK\n")
  invisible(NULL)
}

main <- function() {
  if (has_flag("--selftest")) {
    selftest()
    return(invisible(NULL))
  }
  input_path <- arg_value("--input", "datos/raudal/calibration_features.csv")
  out_path <- arg_value("--out", OUT_DEFAULT)
  df <- data.frame()
  if (file.exists(input_path)) {
    df <- tryCatch(
      utils::read.csv(input_path, stringsAsFactors = FALSE, check.names = FALSE),
      error = function(e) data.frame()
    )
    if (nrow(df) > 0 && all(c("observed", "forecast_prob") %in% names(df))) {
      df$observed <- suppressWarnings(as.integer(df$observed))
      df$forecast_prob <- suppressWarnings(as.numeric(df$forecast_prob))
    }
  }
  gates <- gates_for(df)
  if (!gates$ready) {
    write_report(insufficient_payload(df, input_path), out_path)
    cat(sprintf("calibration model: insufficient_event_truth (%d positive, %d negative events)\n",
                gates$positives, gates$negatives))
    return(invisible(NULL))
  }
  fits <- fit_models(df)
  selected <- fits$selected
  payload <- list(
    generated_utc = format(Sys.time(), "%Y-%m-%dT%H:%M:%SZ", tz = "UTC"),
    status = "calibrated_exploratory",
    calibration_ready = TRUE,
    operational_thresholds_written = FALSE,
    input = input_path,
    n_rows = nrow(df),
    n_events = length(unique(df$event_id)),
    n_positive_events = gates$positives,
    n_negative_events = gates$negatives,
    gates = list(
      min_positive_events = MIN_POSITIVE_EVENTS,
      min_negative_events = MIN_NEGATIVE_EVENTS,
      required_columns = list("event_id", "observed", "forecast_prob", "label_quality"),
      reasons = list()
    ),
    requested_models = list("logistic", "isotonic"),
    models = list(
      logistic = list(
        status = "fitted",
        intercept = round(fits$fits$logistic$intercept, 6),
        slope = round(fits$fits$logistic$slope, 6)
      ),
      isotonic = list(
        status = "fitted",
        knots = lapply(seq_along(fits$fits$isotonic$x), function(i) {
          list(score = round(fits$fits$isotonic$x[i], 4),
               calibrated_prob = round(fits$fits$isotonic$y[i], 4))
        })
      )
    ),
    selected_model = selected,
    loeo_metrics = lapply(fits$loeo, function(z) z$metrics),
    calibrated_curve = fits$curve,
    note = paste(
      "Exploratory leave-one-event-out calibration fitted only after verified",
      "R2 gates. No operational alert thresholds are written by this harness."
    )
  )
  write_report(payload, out_path)
  cat(sprintf("calibration model: fitted (%s selected by LOEO Brier)\n", selected))
  invisible(NULL)
}

main()
