#!/usr/bin/env Rscript
# Surface diagnostics for the 2026-12-08 Asuncion wind event.
suppressPackageStartupMessages({library(readr); library(dplyr); library(ggplot2); library(patchwork); library(lubridate); library(jsonlite)})
proj <- "/Users/martinsanchez/Documents/Proyectos_PY/02_datos_y_portales/ara-meteo-py"
case <- file.path(proj, "auditoria/fase0_linea_base/2026-12-08")
fig  <- file.path(proj, "entregables/fuentes/figuras")
d <- read_csv(file.path(case, "derivados/sgas_pressure_tendency.csv"), show_col_types = FALSE) |>
  mutate(t = as.POSIXct(time_local, format = "%Y-%m-%d %H:%M", tz = "UTC"),
         hour = hour(t) + minute(t)/60) |>
  filter(as.Date(t) == as.Date("2026-12-08"), hour >= 12)
pmin <- d |> slice_min(qnh_hpa, n = 1, with_ties = FALSE)
peak <- d |> filter(!is.na(gust_kmh)) |> slice_max(gust_kmh, n = 1, with_ties = FALSE)

p1 <- ggplot(d, aes(hour, qnh_hpa)) +
  annotate("rect", xmin = 22, xmax = 24, ymin = -Inf, ymax = Inf, fill = "#d9d9d9", alpha = .6) +
  geom_line(linewidth = .6, colour = "#1f4e79") +
  geom_point(size = 1.8, colour = "#1f4e79") +
  annotate("point", x = pmin$hour, y = pmin$qnh_hpa, colour = "#d7301f", size = 2.6) +
  annotate("text", x = pmin$hour - .12, y = pmin$qnh_hpa + 8,
           label = paste0(round(pmin$qnh_hpa), " hPa\n21:56"), hjust = 1, size = 3, colour = "#d7301f") +
  annotate("text", x = 23, y = 1003, label = "METAR NIL\n(12 h)", size = 3, colour = "#555555") +
  scale_x_continuous(breaks = 12:23, limits = c(12, 24), expand = c(.01, 0)) +
  labs(x = NULL, y = "QNH (hPa)", title = "Presión en SGAS (Luque) — 8 dic 2026 (hora local)") +
  theme_minimal(base_size = 9) + theme(panel.grid.minor = element_blank())

p2 <- ggplot(d, aes(hour, gust_kmh)) +
  annotate("rect", xmin = 22, xmax = 24, ymin = -Inf, ymax = Inf, fill = "#d9d9d9", alpha = .6) +
  geom_col(fill = "#8c6d31", width = .06, na.rm = TRUE) +
  geom_point(aes(y = wind_kmh), colour = "#1f4e79", size = 1.2, na.rm = TRUE) +
  annotate("point", x = peak$hour, y = peak$gust_kmh, colour = "#d7301f", size = 2.6) +
  annotate("text", x = peak$hour - .12, y = peak$gust_kmh - 18,
           label = paste0(round(peak$gust_kmh), " km/h\n070°"), hjust = 1, size = 3, colour = "#d7301f") +
  scale_x_continuous(breaks = 12:23, limits = c(12, 24), expand = c(.01, 0)) +
  labs(x = "Hora local (HOP)", y = "Viento (km/h)",
       subtitle = "Barras: ráfaga · puntos: viento medio") +
  theme_minimal(base_size = 9) + theme(panel.grid.minor = element_blank())

p <- p1 / p2 + plot_annotation(caption = "Ára Alert · METAR/SPECI SGAS (Ogimet)")
ggsave(file.path(fig, "sgas_pressure_wind_20261208.svg"), p, width = 7, height = 5.2)
ggsave(file.path(fig, "png", "sgas_pressure_wind_20261208.png"), p, width = 7, height = 5.2, dpi = 200)

out <- list(
  case = "2026-12-08_temporal_ASU",
  peak_gust_kmh = round(peak$gust_kmh, 1),
  peak_gust_dir_deg = peak$wind_dir_deg,
  peak_gust_local = peak$time_local,
  min_qnh_hpa = pmin$qnh_hpa,
  min_qnh_local = pmin$time_local,
  pressure_drop_hpa = max(d$qnh_hpa) - min(d$qnh_hpa),
  figure = "entregables/fuentes/figuras/sgas_pressure_wind_20261208.svg"
)
write_json(out, file.path(case, "derivados/mecanismo_metricas.json"), pretty = TRUE, auto_unbox = TRUE)
cat(toJSON(out, pretty = TRUE, auto_unbox = TRUE))
