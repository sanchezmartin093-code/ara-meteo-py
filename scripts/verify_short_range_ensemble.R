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

evaluate_case <- function(t0_path, t1_path, t2_path, members, seed, threshold_c,
                         spread_inflation = 1.0) {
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

  n <- sum(valid)
  crps <- numeric(n)
  p_cold <- numeric(n)
  rank <- numeric(n)
  spread <- numeric(n)
  mean_member <- numeric(n)
  truth_values <- truth[valid]
  idx <- which(valid)
  for (j in seq_len(n)) {
    cell <- idx[j]
    row <- ((cell - 1) %% nrow(arr)) + 1
    col <- ((cell - 1) %/% nrow(arr)) + 1
    vals <- arr[row, col, ]
    if (is.finite(spread_inflation) && spread_inflation != 1) {
      # Transparent spread correction: keep the ensemble mean and inflate the
      # deviations. This is a provisional correction, not a calibration.
      centre <- mean(vals, na.rm = TRUE)
      vals <- centre + spread_inflation * (vals - centre)
    }
    crps[j] <- crps_one(truth_values[j], vals)
    p_cold[j] <- mean(vals <= threshold_c)
    rank[j] <- rank_of_truth(truth_values[j], vals)
    spread[j] <- quantile(vals, 0.9, na.rm = TRUE) - quantile(vals, 0.1, na.rm = TRUE)
    mean_member[j] <- mean(vals, na.rm = TRUE)
  }
  truth_cold <- as.integer(truth_values <= threshold_c)
  brier <- brier_score(p_cold, truth_cold)
  rmse <- sqrt(mean((mean_member - truth_values)^2))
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
    crps = mean(crps, na.rm = TRUE),
    brier = brier,
    rmse = rmse,
    mean_spread_c = mean(spread, na.rm = TRUE),
    p_cold = p_cold,
    truth_cold = truth_cold,
    ranks = rank,
    rank_histogram = rank_histogram(rank, members)
  )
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

  cat(sprintf("selftest: OK (%d checks)\n", checks))
  invisible(NULL)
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
  if (!is.finite(spread_inflation) || spread_inflation <= 0) {
    stop("--spread-inflation must be > 0", call. = FALSE)
  }
  generated_utc <- arg_value("--generated-utc",
                             format(Sys.time(), "%Y-%m-%dT%H:%M:%SZ", tz = "UTC"))
  if (!is.finite(members) || members < 2 || members > 20) {
    stop("--members must be in 2..20", call. = FALSE)
  }

  cases <- discover_cases(frames_dir)
  if (!length(cases)) stop("No consecutive C13 frame triples found", call. = FALSE)
  evaluated <- lapply(cases, function(case) {
    evaluate_case(
      case$t0, case$t1, case$t2, members, seed, threshold_c,
      spread_inflation = spread_inflation
    )
  })
  ok <- vapply(evaluated, function(x) isTRUE(x$ok), logical(1))
  evaluated <- evaluated[ok]
  if (!length(evaluated)) stop("No case could be evaluated", call. = FALSE)

  p_cold <- unlist(lapply(evaluated, function(x) x$p_cold))
  truth_cold <- unlist(lapply(evaluated, function(x) x$truth_cold))
  ranks <- unlist(lapply(evaluated, function(x) x$ranks))
  reliability <- reliability_table(p_cold, truth_cold, bins = 10)
  payload <- list(
    schema = SCHEMA_ID,
    generated_utc = generated_utc,
    status = "descriptive",
    is_skill_claim = FALSE,
    n_cases = length(evaluated),
    members = members,
    seed = seed,
    threshold_c = threshold_c,
    spread_inflation = spread_inflation,
    cases = lapply(evaluated, function(x) {
      list(
        case_id = x$case_id,
        t0_utc = x$t0_utc,
        t1_utc = x$t1_utc,
        t2_utc = x$t2_utc,
        lead_min = x$lead_min,
        optical = x$optical[c("u_kmh", "v_kmh", "speed_kmh", "score", "confidence")],
        n_valid_cells = x$n_valid_cells,
        crps = x$crps,
        brier = x$brier,
        rmse = x$rmse,
        mean_spread_c = x$mean_spread_c,
        rank_histogram = x$rank_histogram
      )
    }),
    summary = list(
      mean_crps = mean(vapply(evaluated, function(x) x$crps, numeric(1)), na.rm = TRUE),
      mean_brier = mean(vapply(evaluated, function(x) x$brier, numeric(1)), na.rm = TRUE),
      mean_rmse = mean(vapply(evaluated, function(x) x$rmse, numeric(1)), na.rm = TRUE),
      mean_spread_c = mean(vapply(evaluated, function(x) x$mean_spread_c, numeric(1)), na.rm = TRUE),
      reliability = reliability,
      rank_histogram = rank_histogram(ranks, members)
    ),
    limitations = c(
      "Two opportunistic 20-minute cases; descriptive only.",
      "No calibration claim: reliability has too few independent cases.",
      "The optical vector is estimated from t0->t1 and perturbed; it is research-only.",
      "The cold-cloud threshold is a proxy, not a surface impact or warning truth.",
      "FSS/CRPS use approximate neighbourhood/cell diagnostics, not the frozen SAP harness."
    )
  )

  dir.create(dirname(out_path), recursive = TRUE, showWarnings = FALSE)
  write_json(payload, out_path, auto_unbox = TRUE, pretty = TRUE,
             na = "null", null = "null", digits = NA)
  cat(sprintf("ensemble verification: %d cases, %d members\n", length(evaluated), members))
  cat(sprintf("mean CRPS %.3f | mean Brier %.4f | mean RMSE %.3f | spread %.3f\n",
              payload$summary$mean_crps, payload$summary$mean_brier,
              payload$summary$mean_rmse, payload$summary$mean_spread_c))
  cat("output:", out_path, "\n")
}

if (sys.nframe() == 0) main()
