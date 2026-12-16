#!/usr/bin/env Rscript
# Exploratory calibrated multi-model blend for W1 (gust >= 90 km/h).
#
# Fits an L2-regularised logistic model on physically motivated GFS/GEFS
# features using chronological train/validation/test event splits. The test
# split is never used for feature selection, scaling or lambda selection.
# Output is explicitly exploratory and NOT a P2/operational calibration claim.
#
# Usage:
#   Rscript scripts/fit_w1_calibrated_blend.R \
#     --features datos/hindcast/w1_blend/w1_features.csv \
#     --out-dir datos/hindcast/w1_blend --threshold 0.5 --boot 1000
#   Rscript scripts/fit_w1_calibrated_blend.R --selftest

suppressPackageStartupMessages({
  library(jsonlite)
})

FEATURES <- c(
  "gfs_gust_kmh", "gefs_mean_kmh", "gfs_mucape_jkg", "gfs_cin_jkg",
  "gfs_shear_ms", "gfs_sallj_flag", "gfs_pwat_mm", "gefs_spread_kmh"
)
LAMBDAS <- c(0.01, 0.1, 0.5, 1, 2, 5, 10, 20, 50)

arg_value <- function(name, default = NULL) {
  args <- commandArgs(trailingOnly = TRUE)
  hit <- which(args == name)
  if (!length(hit)) return(default)
  if (hit[1] == length(args)) stop("Missing value for ", name, call. = FALSE)
  args[hit[1] + 1]
}

has_flag <- function(name) name %in% commandArgs(trailingOnly = TRUE)

sigmoid <- function(z) {
  out <- numeric(length(z))
  pos <- z >= 0
  out[pos] <- 1 / (1 + exp(-z[pos]))
  out[!pos] <- exp(z[!pos]) / (1 + exp(z[!pos]))
  out
}

fit_logistic <- function(X, y, lambda) {
  Xd <- cbind(`(Intercept)` = 1, X)
  p0 <- min(max(mean(y), 1e-3), 1 - 1e-3)
  init <- rep(0, ncol(Xd))
  init[1] <- log(p0 / (1 - p0))
  nll <- function(beta) {
    z <- as.vector(Xd %*% beta)
    log1pexp <- ifelse(z > 0, z + log1p(exp(-z)), log1p(exp(z)))
    sum(log1pexp - y * z) + 0.5 * lambda * sum(beta[-1]^2)
  }
  fit <- optim(init, nll, method = "BFGS", control = list(maxit = 2000, reltol = 1e-10))
  if (fit$convergence != 0) stop("logistic optimisation did not converge", call. = FALSE)
  beta <- fit$par[-1]
  names(beta) <- colnames(X)
  list(intercept = unname(fit$par[1]), coefficients = beta, lambda = lambda,
       convergence = fit$convergence)
}

predict_logistic <- function(model, X) {
  as.vector(sigmoid(model$intercept + as.vector(X %*% model$coefficients)))
}

brier_score <- function(prob, y) mean((prob - y)^2)

log_loss <- function(prob, y) {
  p <- pmin(1 - 1e-9, pmax(1e-9, prob))
  -mean(y * log(p) + (1 - y) * log(1 - p))
}

auc_rank <- function(prob, y) {
  pos <- prob[y == 1]; neg <- prob[y == 0]
  if (!length(pos) || !length(neg)) return(NA_real_)
  ranks <- rank(c(pos, neg), ties.method = "average")
  n1 <- length(pos); n0 <- length(neg)
  (sum(ranks[seq_len(n1)]) - n1 * (n1 + 1) / 2) / (n1 * n0)
}

metrics_block <- function(prob, y, ref_prob = mean(y)) {
  brier <- brier_score(prob, y)
  ref <- mean((ref_prob - y)^2)
  list(
    n = length(y), positives = as.integer(sum(y == 1)),
    brier = round(brier, 6),
    brier_skill_vs_train_prevalence = if (is.finite(ref) && ref > 0) round(1 - brier / ref, 6) else NA_real_,
    log_loss = round(log_loss(prob, y), 6),
    auc = round(auc_rank(prob, y), 4),
    prob_min = round(min(prob), 6), prob_max = round(max(prob), 6)
  )
}

standardize <- function(X, centre, scale) {
  sweep(sweep(X, 2, centre, "-"), 2, scale, "/")
}

selftest <- function() {
  set.seed(20261208)
  X <- cbind(x1 = rnorm(120), x2 = rbinom(120, 1, 0.3))
  eta <- -1 + 1.2 * X[, "x1"] + 1.5 * X[, "x2"]
  y <- rbinom(120, 1, sigmoid(eta))
  mod <- fit_logistic(X, y, 0.5)
  stopifnot(mod$convergence == 0, mod$coefficients["x1"] > 0)
  p <- predict_logistic(mod, X)
  stopifnot(all(p >= 0 & p <= 1), is.finite(brier_score(p, y)), is.finite(log_loss(p, y)))
  stopifnot(auc_rank(c(0.9, 0.8, 0.2, 0.1), c(1, 1, 0, 0)) == 1)
  stopifnot(abs(brier_score(c(0.5, 0.5), c(0, 1)) - 0.25) < 1e-12)
  cat("w1 calibrated blend selftest: OK\n")
  invisible(NULL)
}

main <- function() {
  if (has_flag("--selftest")) {
    selftest()
    return(invisible(NULL))
  }
  features_path <- arg_value("--features")
  out_dir <- arg_value("--out-dir")
  feature_names_arg <- arg_value("--feature-names", NULL)
  features <- if (is.null(feature_names_arg) || !nzchar(feature_names_arg)) {
    FEATURES
  } else {
    trimws(strsplit(feature_names_arg, ",", fixed = TRUE)[[1]])
  }
  features <- features[nzchar(features)]
  if (!length(features)) stop("--feature-names is empty", call. = FALSE)
  threshold <- as.numeric(arg_value("--threshold", "0.5"))
  boot <- as.integer(arg_value("--boot", "1000"))
  if (is.null(features_path) || is.null(out_dir)) {
    stop("--features and --out-dir are required", call. = FALSE)
  }
  df <- read.csv(features_path, stringsAsFactors = FALSE, check.names = FALSE)
  needed <- c("event_id", "event_time_utc", "station_id", "observed", "split", features)
  if (length(setdiff(needed, names(df)))) stop("feature table missing required columns", call. = FALSE)
  df$observed <- as.integer(df$observed)
  for (col in features) df[[col]] <- as.numeric(df[[col]])
  if (anyNA(df[, features, drop = FALSE]) ||
      any(!is.finite(as.matrix(df[, features, drop = FALSE])))) {
    # Fail closed: never fabricate missing predictors in a calibrated model.
    na_counts <- vapply(features, function(col) sum(!is.finite(df[[col]])), integer(1))
    stop("NA/non-finite features: ", paste(names(na_counts)[na_counts > 0], na_counts[na_counts > 0], collapse = ", "),
         call. = FALSE)
  }
  train <- df[df$split == "train", , drop = FALSE]
  validation <- df[df$split == "validation", , drop = FALSE]
  test <- df[df$split == "test", , drop = FALSE]
  if (!nrow(train) || !nrow(validation) || !nrow(test)) stop("empty split", call. = FALSE)
  if (length(unique(train$observed)) < 2 || length(unique(validation$observed)) < 2) {
    stop("train/validation split lacks both classes", call. = FALSE)
  }

  centre <- vapply(train[, features, drop = FALSE], mean, numeric(1))
  scale <- vapply(train[, features, drop = FALSE], sd, numeric(1))
  scale[!is.finite(scale) | scale == 0] <- 1
  X_train <- standardize(as.matrix(train[, features, drop = FALSE]), centre, scale)
  X_val <- standardize(as.matrix(validation[, features, drop = FALSE]), centre, scale)
  X_test <- standardize(as.matrix(test[, features, drop = FALSE]), centre, scale)

  # Select lambda on validation only; test is untouched.
  val_rows <- list()
  best <- NULL
  for (lambda in LAMBDAS) {
    mod <- fit_logistic(X_train, train$observed, lambda)
    p_val <- predict_logistic(mod, X_val)
    ll <- log_loss(p_val, validation$observed)
    val_rows[[length(val_rows) + 1]] <- list(
      lambda = lambda, validation_log_loss = round(ll, 6),
      validation_brier = round(brier_score(p_val, validation$observed), 6),
      validation_auc = round(auc_rank(p_val, validation$observed), 4)
    )
    if (is.null(best) || ll < best$ll) best <- list(lambda = lambda, ll = ll)
  }
  selected_lambda <- best$lambda

  # Refit on train + validation with the validation-selected lambda.
  fit_df <- rbind(train, validation)
  centre_final <- vapply(fit_df[, features, drop = FALSE], mean, numeric(1))
  scale_final <- vapply(fit_df[, features, drop = FALSE], sd, numeric(1))
  scale_final[!is.finite(scale_final) | scale_final == 0] <- 1
  X_fit <- standardize(as.matrix(fit_df[, features, drop = FALSE]), centre_final, scale_final)
  model <- fit_logistic(X_fit, fit_df$observed, selected_lambda)
  X_test_final <- standardize(as.matrix(test[, features, drop = FALSE]), centre_final, scale_final)
  p_train_final <- predict_logistic(model, X_fit)
  p_val_final <- predict_logistic(
    model,
    standardize(as.matrix(validation[, features, drop = FALSE]), centre_final, scale_final)
  )
  p_test <- predict_logistic(model, X_test_final)
  ref_train_prev <- mean(fit_df$observed)

  test_skill_positive <- is.finite(report_test <- metrics_block(p_test, test$observed, ref_train_prev)$brier_skill_vs_train_prevalence) && report_test > 0
  report <- list(
    schema = "ara-alert/w1-calibrated-blend/v1",
    generated_utc = format(Sys.time(), "%Y-%m-%dT%H:%M:%SZ", tz = "UTC"),
    status = "exploratory_descriptive_not_p2_ready",
    test_brier_skill_positive = test_skill_positive,
    is_skill_claim = FALSE,
    operational_ready = FALSE,
    p2_gate_ready = FALSE,
    model = "L2-regularised logistic blend of GFS environmental features and GEFS summary",
    features = features,
    feature_scaling = list(centre = as.list(centre_final), scale = as.list(scale_final)),
    coefficients = list(
      intercept = unname(model$intercept),
      beta_standardized = as.list(setNames(unname(model$coefficients), features)),
      lambda = selected_lambda
    ),
    split_counts = list(
      train_validation_fit = list(n = nrow(fit_df), positives = sum(fit_df$observed == 1)),
      test = list(n = nrow(test), positives = sum(test$observed == 1))
    ),
    lambda_selection = list(grid = val_rows, selected = selected_lambda, used_split = "validation"),
    metrics = list(
      fit_split = metrics_block(p_train_final, fit_df$observed, ref_train_prev),
      validation_after_refit = metrics_block(p_val_final, validation$observed, ref_train_prev),
      test = metrics_block(p_test, test$observed, ref_train_prev)
    ),
    threshold = threshold,
    bootstrap = boot,
    caveats = c(
      "Exploratory only: SAP is not frozen and the sample has only ~31 W1 events over 5 seasons.",
      "The test split is chronological and never used for feature scaling or lambda selection, but event counts are small.",
      "Features are coarse 0.25 degree GFS/GEFS at point stations; representativeness error is not modelled.",
      "No ECMWF multi-season history or satellite W1 labels exist in this historical split.",
      "This report does not change shadow_mode, alert thresholds or any public feed."
    )
  )
  dir.create(out_dir, recursive = TRUE, showWarnings = FALSE)
  # Full predictions and test-only dataset for the shared verification harness.
  pred <- df
  pred$forecast_prob <- NA_real_
  X_all <- standardize(as.matrix(df[, features, drop = FALSE]), centre_final, scale_final)
  pred$forecast_prob <- round(predict_logistic(model, X_all), 6)
  write.csv(pred, file.path(out_dir, "w1_blend_predictions.csv"), row.names = FALSE, quote = TRUE)
  test_out <- data.frame(
    event_id = test$event_id, regime = "convective_wind", lead_window = "0-6h",
    forecast_prob = round(p_test, 6), observed = test$observed, stringsAsFactors = FALSE
  )
  test_csv <- file.path(out_dir, "verification_dataset_test.csv")
  write.csv(test_out, test_csv, row.names = FALSE, quote = TRUE)
  report_path <- file.path(out_dir, "calibration_report.json")
  write_json(report, report_path, auto_unbox = TRUE, pretty = TRUE, digits = NA, na = "null")
  report$outputs <- list(
    predictions = file.path(out_dir, "w1_blend_predictions.csv"),
    test_dataset = test_csv,
    report = report_path
  )
  write_json(report, report_path, auto_unbox = TRUE, pretty = TRUE, digits = NA, na = "null")
  # Reuse the shared verification harness on the untouched test split.
  harness <- system2(
    "Rscript",
    c("scripts/verify_forecasts.R", "--input", test_csv, "--threshold", as.character(threshold),
      "--boot", as.character(boot), "--out", file.path(out_dir, "verification_report_test.json")),
    stdout = TRUE, stderr = TRUE
  )
  status <- attr(harness, "status")
  if (!is.null(status) && status != 0) {
    stop("verify_forecasts.R failed on test split: ", paste(harness, collapse = " "), call. = FALSE)
  }
  cat(sprintf("W1 blend: test n=%d positives=%d | Brier %.4f | BSS %.4f | AUC %.3f\n",
              nrow(test), sum(test$observed == 1),
              report$metrics$test$brier,
              ifelse(is.na(report$metrics$test$brier_skill_vs_train_prevalence), NA,
                     report$metrics$test$brier_skill_vs_train_prevalence),
              ifelse(is.na(report$metrics$test$auc), NA, report$metrics$test$auc)))
  cat("output:", report_path, "\n")
}

main()
