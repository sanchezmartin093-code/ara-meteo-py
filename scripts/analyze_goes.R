#!/usr/bin/env Rscript
# GOES-19 ABI C13 (10.3 um) diagnostics for the 2026-12-08 case.
# Computes brightness temperature near Asuncion and renders one full-disk crop.
suppressPackageStartupMessages({library(terra); library(ggplot2); library(readr); library(dplyr); library(jsonlite)})

proj <- "/Users/martinsanchez/Documents/Proyectos_PY/02_datos_y_portales/ara-meteo-py"
raw  <- file.path(proj, "datos/raw/goes19")
out  <- file.path(proj, "auditoria/fase0_linea_base/2026-12-08/derivados")
fig  <- file.path(proj, "entregables/fuentes/figuras")
dir.create(out, showWarnings = FALSE, recursive = TRUE); dir.create(file.path(fig,"png"), showWarnings=FALSE, recursive=TRUE)

goes_ll <- function(xv, yv, lon0 = -75, hh = 35786023, a = 6378137, b = 6356752.31414) {
  H <- hh + a
  g <- expand.grid(ix = seq_along(xv), iy = seq_along(yv))
  cx <- cos(xv)[g$ix]; sx <- sin(xv)[g$ix]; cy <- cos(yv)[g$iy]; sy <- sin(yv)[g$iy]
  A <- (cy*cx)^2/a^2 + (cy*sx)^2/b^2 + sy^2/b^2
  B <- -2*H*cy*cx/a^2; C <- H^2/a^2 - 1
  disc <- B^2 - 4*A*C; disc[disc < 0] <- NA
  t <- (-B - sqrt(disc))/(2*A)
  X <- H - t*cy*cx; Y <- t*cy*sx; Z <- t*sy
  e2 <- 1 - b^2/a^2
  data.frame(ix = g$ix, iy = g$iy,
             lon = lon0 + atan2(Y, X)*180/pi,
             lat = atan2(Z, (1-e2)*sqrt(X^2 + Y^2))*180/pi)
}

files <- sort(list.files(raw, pattern = "^OR_ABI-L2-CMIPF-M6C13.*\\.nc$", full.names = TRUE))
res <- list(); first <- TRUE
for (f in files) {
  r <- rast(f)[[1]]; nr <- nrow(r); nc <- ncol(r)
  m <- matrix(values(r)[, 1], nrow = nr, ncol = nc, byrow = TRUE)
  xv <- seq(-0.151872, 0.151872, length.out = nc)
  yv <- seq( 0.151872,-0.151872, length.out = nr)
  # coarse pass to locate the Paraguay window
  ix <- seq(1, nc, by = 8); iy <- seq(1, nr, by = 8)
  g <- goes_ll(xv[ix], yv[iy])
  inb <- !is.na(g$lon) & g$lon > -64 & g$lon < -52 & g$lat > -31 & g$lat < -19
  r0 <- max(1, min(iy[g$iy[inb]]) - 16); r1 <- min(nr, max(iy[g$iy[inb]]) + 16)
  c0 <- max(1, min(ix[g$ix[inb]]) - 16); c1 <- min(nc, max(ix[g$ix[inb]]) + 16)
  sub <- m[r0:r1, c0:c1]
  gg <- goes_ll(xv[c0:c1], yv[r0:r1])
  df <- data.frame(lon = gg$lon, lat = gg$lat, bt = as.vector(t(sub)) - 273.15)
  df <- df[!is.na(df$bt), ]
  # Asuncion box +-0.6 deg
  ab <- df[abs(df$lon + 57.6) < 0.6 & abs(df$lat + 25.3) < 0.6, ]
  ts <- sub(".*_s(\\d{14}).*", "\\1", basename(f))
  res[[length(res)+1]] <- data.frame(
    file = basename(f), scan_start = ts,
    bt_min_c = round(min(ab$bt, na.rm = TRUE), 1),
    bt_mean_c = round(mean(ab$bt, na.rm = TRUE), 1),
    frac_lt_m70 = round(mean(ab$bt < -70), 3),
    frac_lt_m60 = round(mean(ab$bt < -60), 3)
  )
  if (first) {
    d2 <- df |>
      mutate(lon_r = round(lon/0.05)*0.05, lat_r = round(lat/0.05)*0.05) |>
      group_by(lon_r, lat_r) |>
      summarise(bt = min(bt, na.rm = TRUE), .groups = "drop")
    p <- ggplot(d2, aes(lon_r, lat_r, fill = bt)) +
      geom_raster() +
      scale_fill_gradientn(colours = c("#ffffff","#bdbdbd","#7a7a7a","#3d3d3d","#000000"),
                           limits = c(-90, 30), name = "BT (°C)") +
      annotate("path", x = -57.6 + 0.60*cos(seq(0,2*pi,length.out=120)),
               y = -25.3 + 0.54*sin(seq(0,2*pi,length.out=120)), colour = "#d7301f", linewidth = 0.6) +
      annotate("point", x = -57.6, y = -25.3, colour = "#d7301f", size = 1.6) +
      annotate("text", x = -57.0, y = -24.9, label = "Asunción", colour = "#d7301f", size = 3.2, hjust = 0) +
      coord_fixed(xlim = c(-63, -53), ylim = c(-30, -20), expand = FALSE) +
      labs(title = "GOES-19 ABI 10.3 µm — 2026-12-09 00:50 UTC (21:50 HOP)",
           subtitle = "Radiancia calibrada convertida a temperatura de brillo; círculo ~60 km alrededor de Asunción",
           x = NULL, y = NULL,
           caption = "Ára Alert · www.ara-alert.com · caso 2026-12-08 · datos: NOAA GOES-19 ABI L2 CMIPF (dominio público)") +
      theme_minimal(base_size = 9) +
      theme(panel.grid = element_blank())
    ggsave(file.path(fig, "goes19_c13_20261209_0050.svg"), p, width = 7, height = 6.2)
    ggsave(file.path(fig, "png", "goes19_c13_20261209_0050.png"), p, width = 7, height = 6.2, dpi = 200)
    first <- FALSE
  }
  rm(r, m, sub, df); gc(verbose = FALSE)
}
res <- bind_rows(res) |> arrange(scan_start)
write_csv(res, file.path(out, "goes19_bt_asuncion.csv"))
cat(toJSON(res, pretty = TRUE, digits = NA))
