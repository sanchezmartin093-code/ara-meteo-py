#!/usr/bin/env Rscript
# Verify the short-range motion-perturbation ensemble on archived C13 triples.
#
# For each triple (t0, t1, t2):
#   * estimate the optical motion from t0 -> t1;
#   * perturb it (angle +/-25 deg, speed factor 0.75..1.25);
#   * advect t1 to t2 for each member;
#   * compare the ensemble with the observed t2 BT field.
#
# Metrics: CRPS (BT), Brier score and reliability for the cold-cloud probability,
# rank histogram, ensemble spread and RMSE. The sample is small and descriptive;
# this is not a calibration claim.
#
# Usage:
#   Rscript scripts/verify_short_range_ensemble.R
#   Rscript scripts/verify_short_range_ensemble.R --selftest
#
# See docs/ENSEMBLE_VERIFICATION.md.

suppressPackageStartupMessages({
  library(terra)
  library(jsonlite)
})

source("scripts/evaluate_nowcast_ablation.R")

DEFAULT_OUT <- "datos/outputs/ensemble_verification.json"
SCHEMA_ID <- "ara-alert/ensemble-verification/v1"
DEFAULT_MEMBERS <- 10L
DEFAULT_SEED <- 20261208L
DEFAULT_SPREAD_INFLATION <- 3.0
THRESHOLD_C <- -35

arg_value <- function(name, default = NULL) {
  args <- commandArgs(trailingOnly = TRUE)
  hit <- which(args == name)
  if (length(hit) == 0) return(default)
  if (hit[1] == length(args)) stop("Missing value for ", name, call. = FALSE)
  args[hit[1] + 1]
}

has_flag <- function(name) name %in% commandArgs(trailingOnly = TRUE)

crps_one <- function(obs, members) {
  x <- sort(members[is.finite(members)])
  n <- length(x)
  if (n == 0 || !is.finite(obs)) return(NA_real_)
  mean(abs(x - obs)) - sum((2 * seq_len(n) - n - 1) * x) / (n * n)
}

rank_of_truth <- function(obs, members) {
  x <- members[is.finite(members)]
  if (!length(x) || !is.finite(obs)) return(NA_real_)
  sum(x < obs) + 0.5 * sum(x == obs)
}

brier_score <- function(prob, obs) mean((prob - obs)^2)

reliability_table <- function(prob, obs, bins = 10) {
  breaks <- seq(0, 1, length.out = bins + 1)
  bin <- cut(prob, breaks = breaks, include.lowest = TRUE, right = TRUE)
  out <- data.frame(
    bin = levels(bin), n = 0L, mean_prob = NA_real_, obs_freq = NA_real_,
    stringsAsFactors = FALSE
  )
  for (i in seq_along(levels(bin))) {
    idx <- bin == levels(bin)[i]
    out$n[i] <- sum(idx)
    if (any(idx)) {
      out$mean_prob[i] <- mean(prob[idx])
      out$obs_freq[i] <- mean(obs[idx] == 1)
    }
  }
  out[out$n > 0, , drop = FALSE]
}

rank_histogram <- function(ranks, members) {
  # Continuous BT ties are rare; round the half-rank to the nearest bin.
  idx <- as.integer(round(ranks)) + 1L
  idx <- idx[is.finite(idx) & idx >= 1L & idx <= members + 1L]
  counts <- tabulate(idx, nbins = members + 1L)
  list(
    bins = 0:members,
    counts = as.integer(counts),
    frequency = round(counts / sum(counts), 4)
  )
}

perturbed_motion <- function(u_kmh, v_kmh, members, seed) {
  speed <- sqrt(u_kmh^2 + v_kmh^2)
  direction <- atan2(u_kmh, v_kmh)
  set.seed(seed)
  out <- data.frame(
    member = 0:(members - 1L),
    angle_deg = c(0, runif(members - 1L, -25, 25)),
    speed_factor = c(1, runif(members - 1L, 0.75, 1.25)),
    stringsAsFactors = FALSE
  )
  out$u_kmh <- speed * out$speed_factor * sin(direction + out$angle_deg * pi / 180)
  out$v_kmh <- speed * out$speed_factor * cos(direction + out$angle_deg * pi / 180)
  out
}

evaluate_case_raw <- function(t0_path, t1_path, t2_path, members, seed) {
  t1 <- read_frame(t1_path)
  t2 <- read_frame(t2_path)
  geom <- frame_geometry(t1$raster)
  lead_min <- as.numeric(difftime(parse_frame_time(t2_path),
                                  parse_frame_time(t1_path), units = "mins"))
  generated <- format(parse_frame_time(t1_path), "%Y-%m-%dT%H:%M:%SZ", tz = "UTC")
  optical <- optical_motion(t0_path, t1_path, generated)
  if (!isTRUE(optical$ok)) {
    return(list(ok = FALSE, reason = optical$reason))
  }

  motion <- perturbed_motion(optical$u_kmh, optical$v_kmh, members, seed)
  forecasts <- lapply(seq_len(nrow(motion)), function(i) {
    advect_matrix(t1$matrix, motion$u_kmh[i], motion$v_kmh[i], lead_min, geom)
  })
  arr <- array(unlist(forecasts), dim = c(nrow(t1$matrix), ncol(t1$matrix), nrow(motion)))
  truth <- t2$matrix
  valid <- is.finite(truth)
  for (k in seq_len(dim(arr)[3])) valid <- valid & is.finite(arr[, , k])
  if (!any(valid)) {
    return(list(ok = FALSE, reason = "no valid ensemble cells"))
  }
  idx <- which(valid)
  n <- length(idx)
  member_matrix <- matrix(NA_real_, nrow = n, ncol = members)
  for (k in seq_len(members)) member_matrix[, k] <- arr[, , k][idx]
  list(
    ok = TRUE,
    case_id = paste0("c13_", format(parse_frame_time(t1_path), "%Y%m%dT%H%MZ", tz = "UTC")),
    t0_utc = format(parse_frame_time(t0_path), "%Y-%m-%dT%H:%M:%SZ", tz = "UTC"),
    t1_utc = format(parse_frame_time(t1_path), "%Y-%m-%dT%H:%M:%SZ", tz = "UTC"),
    t2_utc = format(parse_frame_time(t2_path), "%Y-%m-%dT%H:%M:%SZ", tz = "UTC"),
    lead_min = lead_min,
    optical = optical,
    motion = motion,
    n_valid_cells = n,
    truth_values = as.numeric(truth[idx]),
    member_matrix = member_matrix
  )
}

row_quantile_sorted <- function(sorted_vals, q) {
  m <- ncol(sorted_vals)
  pos <- (m - 1) * q + 1
  lo <- as.integer(floor(pos))
  hi <- as.integer(ceiling(pos))
  weight <- pos - lo
  if (lo == hi) return(sorted_vals[, lo])
  sorted_vals[, lo] * (1 - weight) + sorted_vals[, hi] * weight
}

score_case <- function(raw, spread_inflation, threshold_c, members) {
  vals <- raw$member_matrix
  if (is.finite(spread_inflation) && spread_inflation != 1) {
    centre <- rowMeans(vals)
    vals <- centre + spread_inflation * (vals - centre)
  }
  truth_values <- raw$truth_values
  # Row-wise sort once and evaluate every member statistic with vectorised
  # matrix operations. This keeps leave-one-case-out calibration affordable.
  sorted_vals <- t(apply(vals, 1, sort))
  weights <- 2 * seq_len(members) - members - 1
  crps <- rowMeans(abs(sorted_vals - truth_values)) -
    as.vector(sorted_vals %*% weights) / (members * members)
  rank <- rowSums(sorted_vals < truth_values) +
    0.5 * rowSums(sorted_vals == truth_values)
  spread <- row_quantile_sorted(sorted_vals, 0.9) -
    row_quantile_sorted(sorted_vals, 0.1)
  p_cold <- rowMeans(vals <= threshold_c)
  truth_cold <- as.integer(truth_values <= threshold_c)
  mean_member <- rowMeans(vals)
  list(
    crps = mean(crps, na.rm = TRUE),
    brier = brier_score(p_cold, truth_cold),
    rmse = sqrt(mean((mean_member - truth_values)^2)),
    mean_spread_c = mean(spread, na.rm = TRUE),
    p_cold = p_cold,
    truth_cold = truth_cold,
    ranks = rank,
    rank_histogram = rank_histogram(rank, members)
  )
}

evaluate_case <- function(t0_path, t1_path, t2_path, members, seed, threshold_c,
                         spread_inflation = 1.0) {
  raw <- evaluate_case_raw(t0_path, t1_path, t2_path, members, seed)
  if (!isTRUE(raw$ok)) return(raw)
  scored <- score_case(raw, spread_inflation, threshold_c, members)
  c(raw[c("ok", "case_id", "t0_utc", "t1_utc", "t2_utc", "lead_min",
          "optical", "motion", "n_valid_cells")], scored)
}

choose_spread <- function(case_crps, candidate, held_out = NULL) {
  # Choose the candidate with the lowest mean CRPS on the training cases
  # (all cases except held_out when evaluating leave-one-case-out). Ties go
  # to the smaller, less aggressive inflation.
  rows <- if (is.null(held_out)) seq_len(nrow(case_crps)) else setdiff(seq_len(nrow(case_crps)), held_out)
  means <- colMeans(case_crps[rows, , drop = FALSE], na.rm = TRUE)
  idx <- order(means, candidate)[1]
  list(candidate = candidate[idx], train_crps = unname(means[idx]))
}

selftest <- function() {
  checks <- 0
  check <- function(ok, msg) {
    if (!isTRUE(ok)) stop(msg, call. = FALSE)
    checks <<- checks + 1
  }

  check(abs(crps_one(0, rep(0, 10))) < 1e-12, "CRPS perfect")
  check(crps_one(0, c(-1, 0, 1)) > 0, "CRPS positive")
  check(abs(brier_score(c(0.5, 0.5), c(0, 1)) - 0.25) < 1e-12, "Brier")
  rt <- reliability_table(c(0.1, 0.9, 0.9, 0.9), c(0, 1, 1, 1), bins = 5)
  check(nrow(rt) >= 1 && sum(rt$n) == 4, "reliability")
  rh <- rank_histogram(c(0, 2, 4), 4)
  check(length(rh$counts) == 5 && sum(rh$counts) == 3, "rank histogram")
  m <- perturbed_motion(10, 5, 5, 7)
  check(nrow(m) == 5 && all(is.finite(m$u_kmh)) && all(is.finite(m$v_kmh)), "perturbation")
  pick <- choose_spread(matrix(c(2.0, 2.2, 2.0, 1.5), nrow = 2, byrow = TRUE), c(1, 2))
  check(pick$candidate == 2, "spread selection")
  pick_loo <- choose_spread(matrix(c(2.0, 2.2, 2.0, 1.5), nrow = 2, byrow = TRUE), c(1, 2), held_out = 2)
  check(pick_loo$candidate == 1, "LOO spread selection")
  tmp <- tempfile("cases_")
  dir.create(tmp)
  on.exit(unlink(tmp, recursive = TRUE), add = TRUE)
  for (stamp in c("20260101000000", "20260101002000", "20260101004000",
                  "20260101010000", "20260101012000", "20260101014000")) {
    file.create(file.path(tmp, paste0("goes19_c13_bt_apparent_", stamp, ".tif")))
  }
  np_cases <- discover_cases_non_overlapping(tmp)
  check(length(np_cases) == 2, "non-overlapping triples")

  cat(sprintf("selftest: OK (%d checks)\n", checks))
  invisible(NULL)
}

discover_cases_non_overlapping <- function(frames_dir) {
  files <- sort(list.files(frames_dir, pattern = "^goes19_c13_bt_apparent_.*[.]tif$",
                           full.names = TRUE))
  if (length(files) < 3) return(list())
  times <- as.numeric(as.POSIXct(
    sub(".*_([0-9]{14})[.]tif$", "\\1", basename(files)),
    format = "%Y%m%d%H%M%S", tz = "UTC"
  ))
  candidates <- list()
  for (i in seq_len(length(files) - 2)) {
    gap1 <- (times[i + 1] - times[i]) / 60
    gap2 <- (times[i + 2] - times[i + 1]) / 60
    if (!is.finite(gap1) || !is.finite(gap2)) next
    if (gap1 < 15 || gap1 > 90 || gap2 < 15 || gap2 > 90) next
    ratio <- gap1 / gap2
    if (!is.finite(ratio) || ratio < 0.5 || ratio > 2) next
    candidates[[length(candidates) + 1]] <- list(
      t0 = files[i], t1 = files[i + 1], t2 = files[i + 2],
      t0_num = times[i], t2_num = times[i + 2]
    )
  }
  # Non-overlapping triples only: sliding triples share two frames and are
  # pseudo-replicates, not independent cases.
  cases <- list()
  last_end <- NA_real_
  for (candidate in candidates) {
    if (is.na(last_end) || candidate$t0_num >= last_end) {
      cases[[length(cases) + 1]] <- candidate[c("t0", "t1", "t2")]
      last_end <- candidate$t2_num
    }
  }
  cases
}

main <- function() {
  if (has_flag("--selftest")) {
    selftest()
    return(invisible(NULL))
  }

  frames_dir <- arg_value("--frames-dir", DEFAULT_FRAMES_DIR)
  out_path <- arg_value("--out", DEFAULT_OUT)
  members <- as.integer(arg_value("--members", as.character(DEFAULT_MEMBERS)))
  seed <- as.integer(arg_value("--seed", as.character(DEFAULT_SEED)))
  threshold_c <- as.numeric(arg_value("--threshold-c", as.character(THRESHOLD_C)))
  spread_inflation <- as.numeric(arg_value("--spread-inflation",
                                           as.character(DEFAULT_SPREAD_INFLATION)))
  candidates <- as.numeric(strsplit(arg_value("--spread-candidates", "1,2,3,4"), ",")[[1]])
  candidates <- sort(unique(candidates[is.finite(candidates) & candidates > 0]))
  calibrate <- has_flag("--calibrate")
  generated_utc <- arg_value("--generated-utc",
                             format(Sys.time(), "%Y-%m-%dT%H:%M:%SZ", tz = "UTC"))
  if (!is.finite(members) || members < 2 || members > 20) {
    stop("--members must be in 2..20", call. = FALSE)
  }
  if (!is.finite(spread_inflation) || spread_inflation <= 0) {
    stop("--spread-inflation must be > 0", call. = FALSE)
  }
  if (!length(candidates)) stop("--spread-candidates must contain positive numbers", call. = FALSE)

  cases <- discover_cases_non_overlapping(frames_dir)
  if (!length(cases)) stop("No consecutive C13 frame triples found", call. = FALSE)
  raw_cases <- lapply(cases, function(case) {
    evaluate_case_raw(case$t0, case$t1, case$t2, members, seed)
  })
  ok <- vapply(raw_cases, function(x) isTRUE(x$ok), logical(1))
  raw_cases <- raw_cases[ok]
  if (!length(raw_cases)) stop("No case could be evaluated", call. = FALSE)
  n_cases <- length(raw_cases)

  # Cache scores per candidate x case. This avoids repeating optical flow and
  # advection for every candidate, and lets us calibrate spread without
  # peeking at the held-out case outcome.
  candidate_scores <- lapply(candidates, function(k) {
    lapply(raw_cases, function(raw) score_case(raw, k, threshold_c, members))
  })
  raw_idx <- which(candidates == 1)
  if (!length(raw_idx)) {
    raw_scores <- lapply(raw_cases, function(raw) score_case(raw, 1, threshold_c, members))
  } else {
    raw_scores <- candidate_scores[[raw_idx]]
  }

  raw_case_crps <- vapply(raw_scores, function(x) x$crps, numeric(1))
  raw_case_brier <- vapply(raw_scores, function(x) x$brier, numeric(1))
  raw_p_cold <- unlist(lapply(raw_scores, function(x) x$p_cold))
  raw_truth_cold <- unlist(lapply(raw_scores, function(x) x$truth_cold))
  raw_ranks <- unlist(lapply(raw_scores, function(x) x$ranks))

  calibration <- NULL
  calibrated_scores <- raw_scores
  selected_k <- spread_inflation
  if (calibrate && length(candidates) > 1 && n_cases >= 2) {
    crps_matrix <- matrix(NA_real_, nrow = n_cases, ncol = length(candidates))
    for (ci in seq_along(candidates)) {
      crps_matrix[, ci] <- vapply(candidate_scores[[ci]], function(x) x$crps, numeric(1))
    }
    colnames(crps_matrix) <- as.character(candidates)
    fold_choice <- integer(n_cases)
    fold_crps <- numeric(n_cases)
    fold_brier <- numeric(n_cases)
    fold_rmse <- numeric(n_cases)
    fold_spread <- numeric(n_cases)
    calibrated_scores <- vector("list", n_cases)
    for (i in seq_len(n_cases)) {
      pick <- choose_spread(crps_matrix, candidates, held_out = i)
      fold_choice[i] <- pick$candidate
      ci <- match(pick$candidate, candidates)
      calibrated_scores[[i]] <- candidate_scores[[ci]][[i]]
      fold_crps[i] <- calibrated_scores[[i]]$crps
      fold_brier[i] <- calibrated_scores[[i]]$brier
      fold_rmse[i] <- calibrated_scores[[i]]$rmse
      fold_spread[i] <- calibrated_scores[[i]]$mean_spread_c
    }
    counts <- table(fold_choice)
    selected_k <- as.numeric(names(counts)[which.max(counts)])
    calibration <- list(
      method = "leave_one_case_out_spread_selection",
      candidates = candidates,
      selected_by_case = as.list(setNames(as.list(fold_choice), vapply(raw_cases, function(x) x$case_id, character(1)))),
      selected_k = selected_k,
      candidate_fold_crps = lapply(seq_len(nrow(crps_matrix)), function(i) {
        setNames(as.list(crps_matrix[i, ]), colnames(crps_matrix))
      }),
      fold_crps = as.list(fold_crps),
      fold_brier = as.list(fold_brier),
      fold_rmse = as.list(fold_rmse),
      fold_spread_c = as.list(fold_spread)
    )
  } else if (calibrate) {
    selected_k <- spread_inflation
  }

  calibrated_scores_out <- if (calibrate && !is.null(calibration)) {
    calibrated_scores
  } else {
    lapply(raw_cases, function(raw) score_case(raw, spread_inflation, threshold_c, members))
  }
  cal_case_crps <- vapply(calibrated_scores_out, function(x) x$crps, numeric(1))
  cal_case_brier <- vapply(calibrated_scores_out, function(x) x$brier, numeric(1))
  cal_case_rmse <- vapply(calibrated_scores_out, function(x) x$rmse, numeric(1))
  cal_case_spread <- vapply(calibrated_scores_out, function(x) x$mean_spread_c, numeric(1))
  cal_p_cold <- unlist(lapply(calibrated_scores_out, function(x) x$p_cold))
  cal_truth_cold <- unlist(lapply(calibrated_scores_out, function(x) x$truth_cold))
  cal_ranks <- unlist(lapply(calibrated_scores_out, function(x) x$ranks))

  raw_summary <- list(
    mean_crps = mean(raw_case_crps, na.rm = TRUE),
    mean_brier = mean(raw_case_brier, na.rm = TRUE),
    mean_rmse = mean(vapply(raw_scores, function(x) x$rmse, numeric(1)), na.rm = TRUE),
    mean_spread_c = mean(vapply(raw_scores, function(x) x$mean_spread_c, numeric(1)), na.rm = TRUE),
    reliability = reliability_table(raw_p_cold, raw_truth_cold, bins = 10),
    rank_histogram = rank_histogram(raw_ranks, members)
  )
  calibrated_summary <- list(
    mean_crps = mean(cal_case_crps, na.rm = TRUE),
    mean_brier = mean(cal_case_brier, na.rm = TRUE),
    mean_rmse = mean(cal_case_rmse, na.rm = TRUE),
    mean_spread_c = mean(cal_case_spread, na.rm = TRUE),
    reliability = reliability_table(cal_p_cold, cal_truth_cold, bins = 10),
    rank_histogram = rank_histogram(cal_ranks, members)
  )

  # Calibration claim only with enough non-overlapping cases, enough distinct
  # days (so one convective episode cannot masquerade as 30 independent cases),
  # AND an out-of-sample CRPS/Brier improvement.
  case_days <- unique(substr(vapply(raw_cases, function(x) x$t1_utc, character(1)), 1, 10))
  n_independent_days <- length(case_days)
  is_calibrated <- isTRUE(
    calibrate && !is.null(calibration) && n_cases >= 30 &&
      n_independent_days >= 30 &&
      calibrated_summary$mean_crps < raw_summary$mean_crps &&
      calibrated_summary$mean_brier <= raw_summary$mean_brier
  )
  status <- if (is_calibrated) "calibrated" else "descriptive"

  reliability <- calibrated_summary$reliability
  payload <- list(
    schema = SCHEMA_ID,
    generated_utc = generated_utc,
    status = status,
    is_skill_claim = FALSE,
    n_cases = n_cases,
    n_independent_days = n_independent_days,
    members = members,
    seed = seed,
    threshold_c = threshold_c,
    spread_inflation = selected_k,
    spread_inflation_mode = if (calibrate && !is.null(calibration)) "leave_one_case_out" else "fixed",
    calibration = calibration,
    calibration_criteria = list(
      min_cases = 30L,
      min_independent_days = 30L,
      non_overlapping_triples = TRUE,
      require_crps_improvement = TRUE,
      require_brier_not_worse = TRUE
    ),
    raw_summary = raw_summary,
    calibrated_summary = calibrated_summary,
    summary = c(
      calibrated_summary,
      list(
        raw_crps = raw_summary$mean_crps,
        raw_brier = raw_summary$mean_brier,
        calibrated_crps = calibrated_summary$mean_crps,
        calibrated_brier = calibrated_summary$mean_brier
      )
    ),
    cases = lapply(seq_len(n_cases), function(i) {
      raw <- raw_cases[[i]]
      cal <- calibrated_scores_out[[i]]
      list(
        case_id = raw$case_id,
        t0_utc = raw$t0_utc,
        t1_utc = raw$t1_utc,
        t2_utc = raw$t2_utc,
        lead_min = raw$lead_min,
        optical = raw$optical[c("u_kmh", "v_kmh", "speed_kmh", "score", "confidence")],
        n_valid_cells = raw$n_valid_cells,
        crps = cal$crps,
        raw_crps = raw_scores[[i]]$crps,
        brier = cal$brier,
        raw_brier = raw_scores[[i]]$brier,
        rmse = cal$rmse,
        mean_spread_c = cal$mean_spread_c,
        rank_histogram = cal$rank_histogram
      )
    }),
    limitations = c(
      sprintf("%d non-overlapping archived C13 triples over %d distinct UTC days; descriptive unless >=30 cases, >=30 days and out-of-sample improvement.", n_cases, n_independent_days),
      "No skill claim until the frozen SAP season is evaluated.",
      "The optical vector is estimated from t0->t1 and perturbed; it is research-only.",
      "The cold-cloud threshold is a proxy, not a surface impact or warning truth.",
      "FSS/CRPS use approximate neighbourhood/cell diagnostics, not the frozen SAP harness.",
      "Spread-calibration selection is leave-one-case-out; it is not an operational calibration."
    )
  )

  dir.create(dirname(out_path), recursive = TRUE, showWarnings = FALSE)
  write_json(payload, out_path, auto_unbox = TRUE, pretty = TRUE,
             na = "null", null = "null", digits = NA)
  cat(sprintf("ensemble verification: %d cases, %d members, status=%s\n",
              n_cases, members, status))
  cat(sprintf("raw CRPS %.3f | calibrated CRPS %.3f | raw Brier %.4f | calibrated Brier %.4f\n",
              raw_summary$mean_crps, calibrated_summary$mean_crps,
              raw_summary$mean_brier, calibrated_summary$mean_brier))
  cat("output:", out_path, "\n")
}

if (sys.nframe() == 0) main()
