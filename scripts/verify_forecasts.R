#!/usr/bin/env Rscript
# Verification harness for Ara Alert.
#
# Input CSV columns:
#   event_id, regime, lead_window, forecast_prob, observed, model_version
#
# Usage:
#   Rscript scripts/verify_forecasts.R --input tests/datos_mock/forecasts_mock.csv \
#     --threshold 0.5 --boot 1000 --out datos/outputs/verification_report.json
#   Rscript scripts/verify_forecasts.R --selftest

suppressPackageStartupMessages({
  library(jsonlite)
})

set.seed(20261208)

arg_value <- function(name, default = NULL) {
  args <- commandArgs(trailingOnly = TRUE)
  hit <- which(args == name)
  if (length(hit) == 0) return(default)
  if (hit == length(args)) stop("Missing value for ", name)
  args[hit + 1]
}

has_flag <- function(name) name %in% commandArgs(trailingOnly = TRUE)

contingency <- function(prob, obs, threshold) {
  alert <- prob >= threshold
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
  list(h = h, f = f, m = m, c = c, n = n,
       pod = pod, far = far, csi = csi, bias = bias)
}

brier_score <- function(prob, obs) mean((prob - obs)^2)

brier_decomposition <- function(prob, obs, bins = 10) {
  rt <- reliability_table(prob, obs, bins)
  n <- length(prob)
  o_bar <- mean(obs)
  rel <- sum(rt$n * (rt$mean_prob - rt$obs_freq)^2) / n
  res <- sum(rt$n * (rt$obs_freq - o_bar)^2) / n
  unc <- o_bar * (1 - o_bar)
  list(
    reliability = rel,
    resolution = res,
    uncertainty = unc,
    brier = rel - res + unc,
    bins = rt
  )
}

crps_one <- function(obs, members) {
  x <- sort(members[is.finite(members)])
  n <- length(x)
  if (n == 0) return(NA_real_)
  mean(abs(x - obs)) - sum((2 * seq_len(n) - n - 1) * x) / (n * n)
}

crps_block <- function(df, prefix = "ens_") {
  cols <- grep(paste0("^", prefix), names(df), value = TRUE)
  if (!length(cols)) return(NULL)
  if (!"observed_value" %in% names(df)) return(NULL)
  vals <- vapply(seq_len(nrow(df)), function(i) {
    crps_one(df$observed_value[i], as.numeric(df[i, cols]))
  }, numeric(1))
  list(crps = mean(vals, na.rm = TRUE), n = sum(is.finite(vals)), members = length(cols))
}

# Fractions Skill Score on point neighbourhoods (km). Input must contain
# x_km/y_km; grouping uses event_id and, when present, lead_window.
fss_block <- function(df, threshold, radii_km) {
  need <- c("event_id", "forecast_prob", "observed", "x_km", "y_km")
  if (!all(need %in% names(df))) return(NULL)
  grp <- if ("lead_window" %in% names(df)) {
    interaction(df$event_id, df$lead_window, drop = TRUE)
  } else {
    factor(df$event_id)
  }
  groups <- split(df, grp)
  out <- list()
  for (r in radii_km) {
    vals <- numeric(0)
    for (part in groups) {
      if (nrow(part) < 4) next
      d <- as.matrix(dist(cbind(part$x_km, part$y_km)))
      f <- vapply(seq_len(nrow(part)), function(i) {
        mean(part$forecast_prob[d[i, ] <= r] >= threshold)
      }, numeric(1))
      o <- vapply(seq_len(nrow(part)), function(i) {
        mean(part$observed[d[i, ] <= r] == 1)
      }, numeric(1))
      den <- mean(f^2 + o^2)
      if (den > 0) vals <- c(vals, 1 - mean((f - o)^2) / den)
    }
    out[[paste0("fss_", r, "km")]] <- if (length(vals)) mean(vals, na.rm = TRUE) else NA_real_
  }
  out
}

brier_skill <- function(prob, obs) {
  bs <- brier_score(prob, obs)
  clim <- mean(obs)
  bs_ref <- mean((clim - obs)^2)
  if (!is.finite(bs_ref) || bs_ref == 0) return(NA_real_)
  1 - bs / bs_ref
}

reliability_table <- function(prob, obs, bins = 10) {
  breaks <- seq(0, 1, length.out = bins + 1)
  bin <- cut(prob, breaks = breaks, include.lowest = TRUE, right = TRUE)
  out <- data.frame(bin = levels(bin), n = 0L, mean_prob = NA_real_, obs_freq = NA_real_,
                    stringsAsFactors = FALSE)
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

bootstrap_by_event <- function(df, threshold, B = 1000) {
  ids <- unique(df$event_id)
  if (length(ids) < 2) return(NULL)
  stats <- matrix(NA_real_, nrow = B, ncol = 6,
                  dimnames = list(NULL, c("pod", "far", "csi", "bias", "brier", "brier_skill")))
  for (b in seq_len(B)) {
    draw <- sample(ids, length(ids), replace = TRUE)
    rows <- do.call(rbind, lapply(draw, function(id) df[df$event_id == id, , drop = FALSE]))
    ct <- contingency(rows$forecast_prob, rows$observed, threshold)
    stats[b, ] <- c(ct$pod, ct$far, ct$csi, ct$bias,
                    brier_score(rows$forecast_prob, rows$observed),
                    brier_skill(rows$forecast_prob, rows$observed))
  }
  q <- function(x) {
    if (all(is.na(x))) return(c(NA_real_, NA_real_))
    as.numeric(quantile(x, probs = c(0.025, 0.975), na.rm = TRUE))
  }
  list(
    pod = q(stats[, "pod"]),
    far = q(stats[, "far"]),
    csi = q(stats[, "csi"]),
    bias = q(stats[, "bias"]),
    brier = q(stats[, "brier"]),
    brier_skill = q(stats[, "brier_skill"])
  )
}

metrics_block <- function(df, threshold, B) {
  ct <- contingency(df$forecast_prob, df$observed, threshold)
  events <- length(unique(df$event_id))
  ci <- bootstrap_by_event(df, threshold, B)
  list(
    n = ct$n,
    events = events,
    hits = ct$h,
    false_alarms = ct$f,
    misses = ct$m,
    correct_negatives = ct$c,
    pod = ct$pod,
    far = ct$far,
    csi = ct$csi,
    bias = ct$bias,
    brier = brier_score(df$forecast_prob, df$observed),
    brier_skill = brier_skill(df$forecast_prob, df$observed),
    descriptive_only = events < 30,
    ci = ci
  )
}

by_group <- function(df, group, threshold, B) {
  parts <- split(df, df[[group]])
  out <- lapply(parts, function(part) metrics_block(part, threshold, B))
  names(out) <- names(parts)
  out
}

selftest <- function() {
  # Perfect separation: POD=1, FAR=0, CSI=1, Bias=1, Brier=0.025, BSS=0.9.
  prob <- c(0.9, 0.8, 0.2, 0.1)
  obs <- c(1, 1, 0, 0)
  ct <- contingency(prob, obs, 0.5)
  stopifnot(ct$h == 2, ct$f == 0, ct$m == 0, ct$c == 2)
  stopifnot(abs(ct$pod - 1) < 1e-9, abs(ct$far - 0) < 1e-9,
            abs(ct$csi - 1) < 1e-9, abs(ct$bias - 1) < 1e-9)
  stopifnot(abs(brier_score(prob, obs) - 0.025) < 1e-9)
  stopifnot(abs(brier_skill(prob, obs) - 0.9) < 1e-9)

  # One hit, one false alarm: POD=1, FAR=0.5, CSI=0.5, Bias=2.
  prob2 <- c(0.9, 0.2, 0.8, 0.1)
  obs2 <- c(1, 0, 0, 0)
  ct2 <- contingency(prob2, obs2, 0.5)
  stopifnot(ct2$h == 1, ct2$f == 1, ct2$m == 0, ct2$c == 2)
  stopifnot(abs(ct2$pod - 1) < 1e-9, abs(ct2$far - 0.5) < 1e-9,
            abs(ct2$csi - 0.5) < 1e-9, abs(ct2$bias - 2) < 1e-9)

  # Brier decomposition must add up to the Brier score.
  bd <- brier_decomposition(prob, obs)
  stopifnot(abs(bd$brier - brier_score(prob, obs)) < 1e-9)
  stopifnot(bd$reliability >= -1e-9, bd$resolution >= -1e-9)

  # CRPS: a perfect ensemble has zero score; a two-member [0,1] ensemble
  # against 0.5 has CRPS 0.25.
  stopifnot(abs(crps_one(0.7, c(0.7, 0.7))) < 1e-9)
  stopifnot(abs(crps_one(0.5, c(0, 1)) - 0.25) < 1e-9)

  # FSS: a perfect forecast scores 1.0; a one-cell displacement improves
  # monotonically as the neighbourhood grows.
  gx <- rep(0:4, each = 5); gy <- rep(0:4, times = 5)
  obs_grid <- as.integer(gx == 2 & gy == 2)
  fct_grid <- as.integer(gx == 3 & gy == 2)
  gdf <- data.frame(
    event_id = rep("e1", 25), forecast_prob = fct_grid,
    observed = obs_grid, x_km = gx * 10, y_km = gy * 10
  )
  perfect <- gdf; perfect$forecast_prob <- perfect$observed
  fss_p <- fss_block(perfect, 0.5, c(10, 20, 30))
  stopifnot(abs(fss_p$fss_10km - 1) < 1e-9)
  fss_s <- fss_block(gdf, 0.5, c(10, 20, 30))
  stopifnot(fss_s$fss_20km >= fss_s$fss_10km,
            fss_s$fss_30km >= fss_s$fss_20km)

  # Impact-stratified verification: by_impact_level must partition the rows
  # without changing the per-band contingency counts.
  idf <- data.frame(
    event_id = c("e1", "e1", "e2", "e2"),
    forecast_prob = c(0.9, 0.1, 0.8, 0.2),
    observed = c(1, 0, 0, 1),
    impact_level = c("high", "high", "low", "low")
  )
  ig <- by_group(idf, "impact_level", 0.5, 10)
  stopifnot(setequal(names(ig), c("high", "low")))
  stopifnot(ig$high$n == 2, ig$low$n == 2)
  stopifnot(ig$high$hits == 1, ig$low$hits == 0, ig$low$misses == 1)

  cat("verification selftest: OK\n")
}

main <- function() {
  if (has_flag("--selftest")) {
    selftest()
    return(invisible(NULL))
  }

  input <- arg_value("--input")
  if (is.null(input)) stop("--input is required (or use --selftest)")
  threshold <- as.numeric(arg_value("--threshold", "0.5"))
  B <- as.integer(arg_value("--boot", "1000"))
  fss_radii <- as.numeric(strsplit(arg_value("--fss-km", "20,40,60"), ",")[[1]])
  out <- arg_value("--out", "datos/outputs/verification_report.json")
  mock <- has_flag("--mock")
  generated <- arg_value("--generated-utc", format(Sys.time(), "%Y-%m-%dT%H:%M:%SZ", tz = "UTC"))

  df <- read.csv(input, stringsAsFactors = FALSE)
  required <- c("event_id", "regime", "lead_window", "forecast_prob", "observed")
  missing <- setdiff(required, names(df))
  if (length(missing)) stop("Missing columns: ", paste(missing, collapse = ", "))
  if (any(is.na(df$forecast_prob)) || any(df$forecast_prob < 0 | df$forecast_prob > 1)) {
    stop("forecast_prob must be in [0, 1]")
  }
  if (any(!df$observed %in% c(0, 1))) stop("observed must be 0/1")
  if (threshold < 0 || threshold > 1) stop("threshold must be in [0, 1]")
  if ("impact_level" %in% names(df)) {
    allowed_impact <- c("low", "moderate", "high", "extreme")
    impact <- trimws(as.character(df$impact_level))
    impact[!is.na(impact) & impact == ""] <- NA_character_
    df$impact_level <- impact
    bad <- unique(impact[!is.na(impact) & !impact %in% allowed_impact])
    if (length(bad)) {
      stop("impact_level must be one of: ", paste(allowed_impact, collapse = ", "))
    }
  }

  report <- list(
    generated_utc = generated,
    input = input,
    threshold = threshold,
    bootstrap = B,
    model_version = if ("model_version" %in% names(df)) unique(df$model_version) else NA,
    mock = mock,
    note = if (mock) "Synthetic data for harness testing; not a verification result." else NULL,
    n_rows = nrow(df),
    n_events = length(unique(df$event_id)),
    overall = metrics_block(df, threshold, B),
    by_regime = by_group(df, "regime", threshold, B),
    by_lead_window = by_group(df, "lead_window", threshold, B),
    by_impact_level = if ("impact_level" %in% names(df)) {
      labeled <- df[!is.na(df$impact_level) & df$impact_level != "", , drop = FALSE]
      by_group(labeled, "impact_level", threshold, B)
    } else {
      list(available = FALSE,
           note = "no impact_level column; add it to stratify POD/FAR by expected impact")
    },
    reliability = reliability_table(df$forecast_prob, df$observed),
    brier_decomposition = brier_decomposition(df$forecast_prob, df$observed),
    crps = {
      x <- crps_block(df)
      if (is.null(x)) list(available = FALSE, note = "no ens_* and observed_value columns") else x
    },
    fss = {
      x <- fss_block(df, threshold, fss_radii)
      if (is.null(x)) list(available = FALSE, note = "no x_km/y_km columns") else x
    }
  )

  dir.create(dirname(out), recursive = TRUE, showWarnings = FALSE)
  write_json(report, out, pretty = TRUE, auto_unbox = TRUE, na = "null", digits = 4)

  cat(sprintf("verification: %d rows, %d events, threshold %.2f\n",
              report$n_rows, report$n_events, threshold))
  cat(sprintf("POD %.3f  FAR %.3f  CSI %.3f  Bias %.3f  Brier %.4f  BSS %.3f\n",
              report$overall$pod, report$overall$far, report$overall$csi,
              report$overall$bias, report$overall$brier, report$overall$brier_skill))
  if (isTRUE(report$overall$descriptive_only)) {
    cat("note: < 30 events; report as descriptive only\n")
  }
  cat("report:", out, "\n")
}

main()
