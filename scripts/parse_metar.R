#!/usr/bin/env Rscript
# Parse Ogimet METAR/SPECI archives into a tidy table and key metrics.
# Usage: Rscript scripts/parse_metar.R <case_dir>
suppressPackageStartupMessages({library(readr); library(dplyr); library(stringr); library(jsonlite); library(lubridate)})

case_dir <- commandArgs(trailingOnly = TRUE)[1]
metar_dir <- file.path(case_dir, "metar")
out_dir   <- file.path(case_dir, "derivados")
dir.create(out_dir, showWarnings = FALSE, recursive = TRUE)

parse_one <- function(path) {
  icao <- sub("_.*$", "", basename(path))
  lines <- readLines(path, warn = FALSE)
  lines <- lines[nzchar(lines)]
  parts <- strsplit(lines, ",", fixed = TRUE)
  get <- function(i) vapply(parts, function(x) if (length(x) >= i) x[i] else NA_character_, "")
  y <- as.integer(get(2)); mo <- as.integer(get(3)); dd <- as.integer(get(4))
  hh <- as.integer(get(5)); mm <- as.integer(get(6))
  msg <- vapply(parts, function(x) paste(x[-(1:6)], collapse = ","), "")
  ts  <- as.POSIXct(sprintf("%04d-%02d-%02d %02d:%02d:00", y, mo, dd, hh, mm), tz = "UTC")
  wind <- str_match(msg, "(\\d{3}|VRB)(\\d{2,3})(?:G(\\d{2,3}))?KT")
  spd <- as.numeric(wind[,3]); gst <- as.numeric(wind[,4])
  dir <- suppressWarnings(as.numeric(wind[,2]))
  tibble(
    icao = icao, time_utc = ts,
    time_local = format(ts - hours(3), "%Y-%m-%d %H:%M"),
    wind_dir_deg = dir, wind_kt = spd, gust_kt = gst,
    wind_kmh = spd * 1.852,
    gust_kmh = ifelse(is.na(gst), NA_real_, gst * 1.852),
    qnh_hpa = suppressWarnings(as.numeric(str_match(msg, "Q(\\d{4})")[,2])),
    ts = str_detect(msg, "\\bTS"), tsra = str_detect(msg, "TSRA"),
    speci = str_detect(msg, "^SPECI"), nil = str_detect(msg, "NIL"),
    raw = msg
  )
}
d <- bind_rows(lapply(list.files(metar_dir, pattern = "\\.txt$", full.names = TRUE), parse_one)) |>
  arrange(icao, time_utc) |> distinct(icao, time_utc, .keep_all = TRUE)
write_csv(d, file.path(out_dir, "metar_tidy.csv"), na = "")

sgas <- d |> filter(icao == "SGAS")
sgas_obs <- sgas |> filter(!nil, !is.na(qnh_hpa)) |>
  mutate(dt_h = as.numeric(difftime(time_utc, lag(time_utc), units = "hours")),
         dp = qnh_hpa - lag(qnh_hpa), dpdt = dp / dt_h)
write_csv(sgas_obs, file.path(out_dir, "sgas_pressure_tendency.csv"), na = "")

sgas_wind <- sgas |> filter(!is.na(gust_kt))
peak <- sgas_wind |> slice_max(gust_kt, n = 1, with_ties = FALSE)
pmin <- sgas_obs |> slice_min(qnh_hpa, n = 1, with_ties = FALSE)
drop <- sgas_obs |> filter(!is.na(dpdt)) |> slice_min(dpdt, n = 1, with_ties = FALSE)
nil_start <- sgas |> filter(nil) |> slice_min(time_utc, n = 1, with_ties = FALSE)
nil_end   <- sgas |> filter(nil) |> slice_max(time_utc, n = 1, with_ties = FALSE)

regional <- d |> filter(!is.na(gust_kt), !nil) |> group_by(icao) |>
  slice_max(gust_kt, n = 1, with_ties = FALSE) |> ungroup() |>
  transmute(icao, time_local, gust_kt, gust_kmh = round(gust_kmh, 1), wind_dir_deg)

metrics <- list(
  case = "2026-12-08_temporal_ASU",
  generated_utc = format(Sys.time(), "%Y-%m-%dT%H:%M:%SZ", tz = "UTC"),
  station = "SGAS (Silvio Pettirossi, Luque)",
  peak_gust_kt = peak$gust_kt, peak_gust_kmh = round(peak$gust_kmh, 1),
  peak_gust_time_utc = format(peak$time_utc, "%Y-%m-%dT%H:%M:%SZ", tz = "UTC"),
  peak_gust_time_local = peak$time_local, peak_gust_dir_deg = peak$wind_dir_deg,
  min_qnh_hpa = pmin$qnh_hpa, min_qnh_time_local = pmin$time_local,
  max_pressure_fall_hpa_per_h = round(drop$dpdt, 2),
  max_pressure_fall_time_local = drop$time_local,
  pressure_amplitude_hpa = max(sgas_obs$qnh_hpa, na.rm = TRUE) - min(sgas_obs$qnh_hpa, na.rm = TRUE),
  nil_first_local = nil_start$time_local, nil_last_local = nil_end$time_local,
  nil_hours = round(as.numeric(difftime(nil_end$time_utc, nil_start$time_utc, units = "hours")) + 1, 1),
  n_speci = sum(sgas$speci), n_reports = nrow(sgas),
  regional_peak_gusts = regional
)
write_json(metrics, file.path(out_dir, "metricas_clave.json"), pretty = TRUE, auto_unbox = TRUE, digits = NA)
cat(toJSON(metrics, pretty = TRUE, auto_unbox = TRUE, digits = NA))
