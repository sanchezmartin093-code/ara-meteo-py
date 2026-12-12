#!/usr/bin/env Rscript
# Nowcast motion library and CLI for Ara Alert (Phase 2 research helper).
#
# Purpose
# -------
# Provide transparent, vectorised motion estimates for mesoscale convective
# systems (MCS) to replace two provisional shortcuts currently used by the
# Rust server:
#   1. a fixed north-east displacement for every storm cell
#      (crates/clima-server/src/main.rs, EtaVector construction), and
#   2. a surface-wind steering proxy (station_motion_kmh with a 0.75 factor).
#
# This file is a pure R library plus a small command-line interface. It does
# not fetch data, does not modify the API, and is NOT wired into the Rust
# server yet. Integration is Phase 2 work; see docs/NOWCAST_MOTION.md.
#
# Public functions
# ----------------
#   corfidi_vectors()            Corfidi (1996, 1998) propagation vector
#   motion_from_displacement()   vector from two positions and a time step
#   obs_weight()                 observation weight as a function of lead time
#   blend_motion()               lead-time weighted NWP/observation blend
#
# Usage
# -----
#   Rscript scripts/nowcast_motion.R --selftest
#   Rscript scripts/nowcast_motion.R --input motions.json --out motions_out.json
#
# Units and sign conventions
# --------------------------
# Wind components (u, v) and all JSON wind inputs default to m/s. u is the
# eastward component and v the northward component ("flow toward", the same
# convention used by the GFS/GEFS ingestion and by `v850 < 0` in docs/SAP.md).
# Output speeds are km/h; directions follow the meteorological convention
# (degrees clockwise from north, the direction the vector points FROM). The
# `*_dir_to_deg` fields give the reciprocal bearing the vector points TOWARD,
# which is usually what an ETA cone needs. Set the JSON field
# "units": "km_h" when the components are already in km/h.
#
# Determinism: no random numbers are used. Timestamps can be pinned with
# --generated-utc for reproducible test fixtures.

suppressPackageStartupMessages({
  library(jsonlite)
})

# Local equirectangular constants, kept identical to the Rust assimilation
# code so that R and Rust displacements are directly comparable.
KM_PER_DEG_LON_EQ <- 111.32
KM_PER_DEG_LAT <- 110.57

# ---------------------------------------------------------------------------
# Small vector helpers
# ---------------------------------------------------------------------------

# Recycle length-1 arguments to the common length and reject incompatible
# lengths. Named arguments are used in every call so errors are readable.
recycle_num <- function(...) {
  xs <- list(...)
  if (!length(xs)) stop("No vectors supplied", call. = FALSE)
  # Bare NA is logical in R; treat logical vectors as numeric so that missing
  # values can flow through the models and become JSON null.
  xs <- lapply(xs, function(x) if (is.logical(x)) as.numeric(x) else x)
  lens <- vapply(xs, length, integer(1))
  n <- max(lens)
  bad <- lens != 1L & lens != n
  if (any(bad)) {
    labels <- names(xs)
    if (is.null(labels)) labels <- paste0("arg", seq_along(xs))
    stop(
      "Vector length mismatch: ",
      paste(sprintf("%s (length %d)", labels[bad], lens[bad]), collapse = ", "),
      "; expected length 1 or ", n,
      call. = FALSE
    )
  }
  lapply(xs, function(x) {
    if (!is.numeric(x)) stop("All inputs must be numeric", call. = FALSE)
    if (length(x) == n) x else rep(x, n)
  })
}

# Recycle one field to n records, used when assembling JSON records.
recycle_to <- function(x, n, name) {
  if (length(x) == n) return(x)
  if (length(x) == 1L) return(rep(x, n))
  stop(
    "Field '", name, "' has length ", length(x), "; expected 1 or ", n,
    call. = FALSE
  )
}

# Numeric coercion that fails loudly on non-numeric strings but preserves NA.
# An explicit JSON null arrives as NULL; treat it as a missing value. An empty
# numeric vector (for example []) is left empty so the length check rejects it.
as_numeric_strict <- function(x, name) {
  if (is.null(x)) return(NA_real_)
  y <- suppressWarnings(as.numeric(x))
  if (length(y) != length(x) || any(is.na(y) & !is.na(x))) {
    stop("Field '", name, "' must be numeric", call. = FALSE)
  }
  y
}

# Meteorological direction FROM which a vector points, in degrees clockwise
# from north. A vector toward the north (u = 0, v > 0) comes from 180 deg; a
# vector toward the east (u > 0, v = 0) comes from 270 deg. Calm vectors have
# an undefined direction and return NA.
direction_from_uv <- function(u, v) {
  speed <- sqrt(u^2 + v^2)
  d <- (270 - atan2(v, u) * 180 / pi) %% 360
  d[!is.finite(speed) | speed < 1e-9] <- NA_real_
  d
}

# Bearing TOWARD which a vector points, in degrees clockwise from north.
direction_to_uv <- function(u, v) {
  speed <- sqrt(u^2 + v^2)
  d <- (90 - atan2(v, u) * 180 / pi) %% 360
  d[!is.finite(speed) | speed < 1e-9] <- NA_real_
  d
}

# ---------------------------------------------------------------------------
# Motion models
# ---------------------------------------------------------------------------

# Corfidi (1996, 1998) propagation vector for an MCS.
#
#   V_LLJ   = (u850, v850)   low-level inflow vector, flow-toward convention
#   V_mean  = (u_mean, v_mean) 850-300 hPa mean wind vector
#   V_prop  = V_mean - V_LLJ    Corfidi (downshear) propagation vector
#   V_motion = V_mean + V_prop  resulting system motion (advection + propagation)
#
# Equivalently, V_prop is the mean advection plus the vector opposite the
# low-level inflow. For the regional SALLJ regime (inflow from the north, i.e.
# v850 < 0) and an eastward mean flow, V_prop points east/north-east; the
# selftest locks that behaviour. Only the LLJ-based (downshear) variant is
# implemented; the upper-level "upshear" variant is future work.
#
# Returns components in the input units, speed in km/h and directions in
# meteorological degrees. NA inputs propagate to NA outputs (JSON null).
corfidi_vectors <- function(u850, v850, u_mean, v_mean,
                            units = c("m_s", "km_h")) {
  units <- match.arg(units)
  x <- recycle_num(
    u850 = u850, v850 = v850, u_mean = u_mean, v_mean = v_mean
  )
  u_prop <- x$u_mean - x$u850
  v_prop <- x$v_mean - x$v850
  u_motion <- x$u_mean + u_prop
  v_motion <- x$v_mean + v_prop
  scale <- if (units == "m_s") 3.6 else 1

  list(
    u_prop = u_prop,
    v_prop = v_prop,
    speed_kmh = sqrt(u_prop^2 + v_prop^2) * scale,
    dir_from_deg = direction_from_uv(u_prop, v_prop),
    dir_to_deg = direction_to_uv(u_prop, v_prop),
    u_motion = u_motion,
    v_motion = v_motion,
    motion_speed_kmh = sqrt(u_motion^2 + v_motion^2) * scale,
    motion_dir_from_deg = direction_from_uv(u_motion, v_motion),
    motion_dir_to_deg = direction_to_uv(u_motion, v_motion)
  )
}

# Estimate a motion vector from two positions (e.g. satellite or radar
# centroids, or optical-flow endpoints) and the elapsed time.
#
# Uses a local equirectangular approximation with 111.32 km per degree of
# longitude at the equator and 110.57 km per degree of latitude, evaluated at
# the mean latitude. This is accurate to well under 1 % for the ~100 km
# displacements relevant to a 0-3 h nowcast, but it is not a geodesic. `dt_min`
# must be strictly positive; invalid rows abort instead of returning silently
# wrong speeds.
motion_from_displacement <- function(lon0, lat0, lon1, lat1, dt_min) {
  x <- recycle_num(
    lon0 = lon0, lat0 = lat0, lon1 = lon1, lat1 = lat1, dt_min = dt_min
  )
  if (any(!is.na(x$dt_min) & x$dt_min <= 0)) {
    stop("dt_min must be > 0 minutes", call. = FALSE)
  }
  if (any(!is.na(x$lat0) & abs(x$lat0) > 90) ||
      any(!is.na(x$lat1) & abs(x$lat1) > 90)) {
    stop("Latitudes must be in [-90, 90]", call. = FALSE)
  }

  # Shortest longitudinal path, robust to +/-180 deg wrapping.
  dlon <- ((x$lon1 - x$lon0 + 180) %% 360) - 180
  lat_mid <- (x$lat0 + x$lat1) / 2
  dx_km <- dlon * KM_PER_DEG_LON_EQ * cos(lat_mid * pi / 180)
  dy_km <- (x$lat1 - x$lat0) * KM_PER_DEG_LAT
  dt_h <- x$dt_min / 60
  u_kmh <- dx_km / dt_h
  v_kmh <- dy_km / dt_h

  list(
    u_kmh = u_kmh,
    v_kmh = v_kmh,
    speed_kmh = sqrt(u_kmh^2 + v_kmh^2),
    dir_from_deg = direction_from_uv(u_kmh, v_kmh),
    dir_to_deg = direction_to_uv(u_kmh, v_kmh),
    dx_km = dx_km,
    dy_km = dy_km,
    dt_h = dt_h
  )
}

# Observation weight as a function of nowcast age (lead time in minutes).
#
# Provisional, pre-registered design choice (not yet calibrated):
#   1.00 at +0 min, 0.50 at +60 min, 0.00 at +180 min, linear in between and
#   clamped outside. It reflects the rapid loss of skill of a Lagrangian
#   extrapolation and must be validated in shadow mode before freezing.
obs_weight <- function(lead_min,
                       breaks = c(0, 60, 180),
                       weights = c(1.0, 0.5, 0.0)) {
  if (length(breaks) != 3L || length(weights) != 3L) {
    stop("breaks and weights must each have length 3", call. = FALSE)
  }
  if (any(diff(breaks) <= 0)) stop("breaks must be strictly increasing", call. = FALSE)
  if (any(weights < 0 | weights > 1)) stop("weights must be in [0, 1]", call. = FALSE)

  x <- as.numeric(lead_min)
  xc <- pmin(pmax(x, breaks[1]), breaks[3])
  out <- ifelse(
    xc <= breaks[2],
    weights[1] + (weights[2] - weights[1]) *
      (xc - breaks[1]) / (breaks[2] - breaks[1]),
    weights[2] + (weights[3] - weights[2]) *
      (xc - breaks[2]) / (breaks[3] - breaks[2])
  )
  out[is.na(x)] <- NA_real_
  out
}

# Lead-time weighted blend of an NWP motion vector and an observation-derived
# motion vector:
#
#   V = (1 - w) * V_nwp + w * V_obs
#
# `w_obs` is supplied by the caller (use obs_weight() to derive it from lead
# time). w_obs is clamped to [0, 1]; NA weights fall back to pure NWP. If the
# observation components are missing, the effective weight is 0 for that
# record and the NWP vector is returned unchanged. The blend is unit-agnostic;
# `units` is only used to express the output speed in km/h.
blend_motion <- function(nwp_u, nwp_v, obs_u, obs_v, w_obs,
                         units = c("m_s", "km_h")) {
  units <- match.arg(units)
  x <- recycle_num(
    nwp_u = nwp_u, nwp_v = nwp_v, obs_u = obs_u, obs_v = obs_v,
    w_obs = w_obs
  )
  if (any(!is.na(x$w_obs) & (x$w_obs < 0 | x$w_obs > 1))) {
    stop("w_obs must be in [0, 1]", call. = FALSE)
  }

  w <- x$w_obs
  w[is.na(w)] <- 0
  obs_ok <- is.finite(x$obs_u) & is.finite(x$obs_v)
  w_eff <- ifelse(obs_ok, w, 0)

  # Start from the NWP vector and handle the exact endpoints separately. This
  # keeps 0 * NA from turning a valid pure-observation (w = 1) or pure-NWP
  # (w = 0) vector into NA when the other source is missing.
  u <- x$nwp_u
  v <- x$nwp_v
  idx_obs <- obs_ok & w_eff >= 1
  idx_nwp <- !obs_ok | w_eff <= 0
  idx_mix <- obs_ok & !idx_obs & !idx_nwp
  u[idx_obs] <- x$obs_u[idx_obs]
  v[idx_obs] <- x$obs_v[idx_obs]
  u[idx_nwp] <- x$nwp_u[idx_nwp]
  v[idx_nwp] <- x$nwp_v[idx_nwp]
  if (any(idx_mix)) {
    u[idx_mix] <- (1 - w_eff[idx_mix]) * x$nwp_u[idx_mix] +
      w_eff[idx_mix] * x$obs_u[idx_mix]
    v[idx_mix] <- (1 - w_eff[idx_mix]) * x$nwp_v[idx_mix] +
      w_eff[idx_mix] * x$obs_v[idx_mix]
  }
  scale <- if (units == "m_s") 3.6 else 1

  list(
    u = u,
    v = v,
    w_obs = w_eff,
    speed_kmh = sqrt(u^2 + v^2) * scale,
    dir_from_deg = direction_from_uv(u, v),
    dir_to_deg = direction_to_uv(u, v)
  )
}

# ---------------------------------------------------------------------------
# JSON assembly
# ---------------------------------------------------------------------------

MOTION_GROUPS <- list(
  corfidi = c("u850", "v850", "u_mean", "v_mean"),
  displacement = c("lon0", "lat0", "lon1", "lat1", "dt_min"),
  blend = c("nwp_u", "nwp_v", "obs_u", "obs_v")
)

# Flatten the accepted JSON layouts into a named list of fields:
#   - a top-level array of point objects (jsonlite returns a data.frame),
#   - a top-level object with parallel arrays (u850, v850, ...),
#   - a top-level object with one of the containers "points", "records",
#     "motions" or "arrays" holding an object or an array of objects.
# Containers are merged positionally with top-level scalars/arrays.
extract_fields <- function(x) {
  if (is.data.frame(x)) return(as.list(x))
  if (!is.list(x)) {
    stop("Input JSON must be an object or an array of objects", call. = FALSE)
  }
  containers <- intersect(names(x), c("points", "records", "motions", "arrays"))
  out <- x[setdiff(names(x), containers)]
  for (nm in containers) {
    obj <- x[[nm]]
    if (is.data.frame(obj)) {
      for (f in names(obj)) out[[f]] <- obj[[f]]
    } else if (is.list(obj) && !is.null(names(obj))) {
      for (f in names(obj)) out[[f]] <- obj[[f]]
    } else {
      stop(
        "Unsupported container '", nm,
        "': expected an object or an array of objects",
        call. = FALSE
      )
    }
  }
  out
}

# Build the serialisable report. Fields are validated as a data contract:
# a partially supplied method aborts, NA is allowed and becomes JSON null.
build_report <- function(fields, units, input_path = NULL, generated_utc = NULL) {
  units <- match.arg(units, c("m_s", "km_h"))

  for (group in names(MOTION_GROUPS)) {
    need <- MOTION_GROUPS[[group]]
    have <- need %in% names(fields)
    if (any(have) && !all(have)) {
      stop(
        "Incomplete ", group, " fields; missing: ",
        paste(need[!have], collapse = ", "),
        call. = FALSE
      )
    }
  }

  has_corfidi <- all(MOTION_GROUPS$corfidi %in% names(fields))
  has_disp <- all(MOTION_GROUPS$displacement %in% names(fields))
  has_blend <- all(MOTION_GROUPS$blend %in% names(fields))

  if (!has_corfidi && !has_disp && !has_blend) {
    stop(
      "No complete motion block found. Provide Corfidi ",
      "(u850, v850, u_mean, v_mean), displacement ",
      "(lon0, lat0, lon1, lat1, dt_min), or blend ",
      "(nwp_u, nwp_v, obs_u, obs_v) fields.",
      call. = FALSE
    )
  }
  if (has_blend && !any(c("w_obs", "lead_min") %in% names(fields))) {
    stop("Blend fields require either 'w_obs' or 'lead_min'", call. = FALSE)
  }

  numeric_names <- c(
    unlist(MOTION_GROUPS, use.names = FALSE),
    "w_obs", "lead_min"
  )
  numeric_names <- intersect(numeric_names, names(fields))
  for (nm in numeric_names) {
    fields[[nm]] <- as_numeric_strict(fields[[nm]], nm)
  }

  # Explicit JSON null for an identity field should not abort the record.
  for (nm in intersect(c("id", "event_id", "name"), names(fields))) {
    if (is.null(fields[[nm]])) fields[[nm]] <- NA_character_
  }

  tracked <- c(numeric_names, "id", "event_id", "name")
  tracked <- intersect(tracked, names(fields))
  lengths <- vapply(tracked, function(nm) length(fields[[nm]]), integer(1))
  n <- max(lengths)
  for (nm in tracked) fields[[nm]] <- recycle_to(fields[[nm]], n, nm)

  cf <- if (has_corfidi) {
    corfidi_vectors(
      fields$u850, fields$v850, fields$u_mean, fields$v_mean, units = units
    )
  } else {
    NULL
  }
  dd <- if (has_disp) {
    motion_from_displacement(
      fields$lon0, fields$lat0, fields$lon1, fields$lat1, fields$dt_min
    )
  } else {
    NULL
  }

  bl <- NULL
  w_source <- NULL
  if (has_blend) {
    if ("w_obs" %in% names(fields)) {
      w <- fields$w_obs
      w_source <- rep("provided", n)
      if ("lead_min" %in% names(fields)) {
        fill <- is.na(w)
        if (any(fill)) {
          w[fill] <- obs_weight(fields$lead_min)[fill]
          w_source[fill] <- "lead_min_fill"
        }
      }
    } else {
      w <- obs_weight(fields$lead_min)
      w_source <- rep("lead_min", n)
    }
    bl <- blend_motion(
      fields$nwp_u, fields$nwp_v, fields$obs_u, fields$obs_v, w,
      units = units
    )
  }

  ids <- if ("id" %in% names(fields)) {
    as.character(fields$id)
  } else if ("event_id" %in% names(fields)) {
    as.character(fields$event_id)
  } else if ("name" %in% names(fields)) {
    as.character(fields$name)
  } else {
    sprintf("rec-%03d", seq_len(n))
  }
  # Fill individual missing ids with a stable row-based fallback.
  missing_id <- is.na(ids)
  if (any(missing_id)) {
    ids[missing_id] <- sprintf("rec-%03d", seq_len(n))[missing_id]
  }

  records <- lapply(seq_len(n), function(i) {
    rec <- list(id = ids[i])

    if (has_corfidi) {
      rec$corfidi <- list(
        inputs = list(
          u850 = fields$u850[i], v850 = fields$v850[i],
          u_mean = fields$u_mean[i], v_mean = fields$v_mean[i]
        ),
        u_prop = cf$u_prop[i],
        v_prop = cf$v_prop[i],
        speed_kmh = cf$speed_kmh[i],
        dir_from_deg = cf$dir_from_deg[i],
        dir_to_deg = cf$dir_to_deg[i],
        u_motion = cf$u_motion[i],
        v_motion = cf$v_motion[i],
        motion_speed_kmh = cf$motion_speed_kmh[i],
        motion_dir_from_deg = cf$motion_dir_from_deg[i],
        motion_dir_to_deg = cf$motion_dir_to_deg[i]
      )
    }

    if (has_disp) {
      rec$displacement <- list(
        inputs = list(
          lon0 = fields$lon0[i], lat0 = fields$lat0[i],
          lon1 = fields$lon1[i], lat1 = fields$lat1[i],
          dt_min = fields$dt_min[i]
        ),
        dx_km = dd$dx_km[i],
        dy_km = dd$dy_km[i],
        u_kmh = dd$u_kmh[i],
        v_kmh = dd$v_kmh[i],
        speed_kmh = dd$speed_kmh[i],
        dir_from_deg = dd$dir_from_deg[i],
        dir_to_deg = dd$dir_to_deg[i]
      )
    }

    if (has_blend) {
      rec$blend <- list(
        inputs = list(
          nwp_u = fields$nwp_u[i], nwp_v = fields$nwp_v[i],
          obs_u = fields$obs_u[i], obs_v = fields$obs_v[i]
        ),
        w_obs = bl$w_obs[i],
        w_source = w_source[i],
        u = bl$u[i],
        v = bl$v[i],
        speed_kmh = bl$speed_kmh[i],
        dir_from_deg = bl$dir_from_deg[i],
        dir_to_deg = bl$dir_to_deg[i]
      )
      if ("lead_min" %in% names(fields)) {
        rec$blend$lead_min <- fields$lead_min[i]
      }
    }

    rec
  })

  list(
    schema = "ara-alert/nowcast-motion/v0",
    phase = "phase-2",
    status = "research-not-integrated",
    generated_utc = generated_utc %||%
      format(Sys.time(), "%Y-%m-%dT%H:%M:%SZ", tz = "UTC"),
    input = input_path,
    units = list(
      wind_input = units,
      speed = "km_h",
      direction = paste(
        "meteorological degrees clockwise from north;",
        "dir_from_deg = vector points FROM, dir_to_deg = vector points TOWARD"
      )
    ),
    methods = list(
      corfidi = "V_prop = V_mean - V_LLJ; V_motion = V_mean + V_prop",
      displacement = paste(
        "local equirectangular:",
        "111.32 km/deg lon at equator, 110.57 km/deg lat"
      ),
      blend = "V = (1 - w) * V_nwp + w * V_obs",
      obs_weight = paste(
        "piecewise linear: 1.0 at +0 min,",
        "0.5 at +60 min, 0.0 at +180 min"
      )
    ),
    integration = list(
      rust_server = "not integrated (Phase 2)",
      note = paste(
        "The Rust server still uses a fixed NE displacement",
        "and a surface-wind steering proxy."
      )
    ),
    n_records = n,
    records = records
  )
}

`%||%` <- function(x, y) if (is.null(x)) y else x

# ---------------------------------------------------------------------------
# CLI
# ---------------------------------------------------------------------------

arg_value <- function(name, default = NULL) {
  args <- commandArgs(trailingOnly = TRUE)
  hit <- which(args == name)
  if (length(hit) == 0) return(default)
  if (hit == length(args)) stop("Missing value for ", name, call. = FALSE)
  args[hit + 1]
}

has_flag <- function(name) name %in% commandArgs(trailingOnly = TRUE)

normalise_units <- function(x) {
  if (is.null(x) || !length(x)) return("m_s")
  u <- tolower(trimws(as.character(x[1])))
  if (u %in% c("m_s", "m/s", "ms", "mps")) return("m_s")
  if (u %in% c("km_h", "km/h", "kmh", "kph")) return("km_h")
  stop(
    "Unsupported units '", u, "'; use 'm_s' or 'km_h'",
    call. = FALSE
  )
}

usage <- function() {
  cat(
    "Usage:\n",
    "  Rscript scripts/nowcast_motion.R --selftest\n",
    "  Rscript scripts/nowcast_motion.R --input motions.json --out motions_out.json\n",
    "\n",
    "Options:\n",
    "  --input PATH           JSON with arrays (u850, v850, u_mean, v_mean) or\n",
    "                         a points/records array (lon0, lat0, lon1, lat1, dt_min)\n",
    "  --out PATH             Output JSON path (required except --selftest)\n",
    "  --generated-utc TIME   Override the generated_utc timestamp (ISO 8601)\n",
    "  --selftest             Run internal numerical checks and exit\n",
    "  --help                 Show this message\n",
    sep = ""
  )
}

selftest <- function() {
  # 1. Corfidi: low-level inflow from the north (v850 < 0) and an eastward
  #    mean flow -> propagation toward the east/north-east.
  cf <- corfidi_vectors(0, -15, 10, 0)
  stopifnot(
    abs(cf$u_prop - 10) < 1e-12,
    abs(cf$v_prop - 15) < 1e-12,
    abs(cf$speed_kmh - sqrt(10^2 + 15^2) * 3.6) < 1e-9,
    cf$dir_to_deg > 0, cf$dir_to_deg < 90,          # bearing NE
    cf$dir_from_deg > 180, cf$dir_from_deg < 270    # from SW
  )

  # 1b. Pure northerly inflow with no mean flow -> propagation due north.
  cf2 <- corfidi_vectors(0, -12, 0, 0)
  stopifnot(
    abs(cf2$u_prop) < 1e-12,
    abs(cf2$v_prop - 12) < 1e-12,
    abs(cf2$dir_to_deg) < 1e-12
  )

  # 1c. Vectorisation with scalar recycling.
  cf3 <- corfidi_vectors(0, c(-15, -10), 10, 0)
  stopifnot(
    length(cf3$u_prop) == 2,
    all(abs(cf3$u_prop - 10) < 1e-12)
  )

  # 2. Zero vector: calm means zero speed and an undefined direction.
  z <- corfidi_vectors(0, 0, 0, 0)
  stopifnot(
    z$u_prop == 0, z$v_prop == 0, z$speed_kmh == 0,
    is.na(z$dir_from_deg), is.na(z$dir_to_deg)
  )

  # 3. Blend endpoints: w_obs = 1 is pure observation, 0 is pure NWP.
  b1 <- blend_motion(10, 20, -5, 5, 1)
  b0 <- blend_motion(10, 20, -5, 5, 0)
  bm <- blend_motion(10, 20, -5, 5, 0.5)
  stopifnot(
    b1$u == -5, b1$v == 5,
    b0$u == 10, b0$v == 20,
    bm$u == 2.5, bm$v == 12.5,
    abs(b0$speed_kmh - sqrt(10^2 + 20^2) * 3.6) < 1e-9
  )

  # Missing observations fall back to the NWP vector; missing NWP at w = 1
  # must still return the valid observation.
  bn <- blend_motion(10, 20, NA, NA, 1)
  stopifnot(bn$u == 10, bn$v == 20, bn$w_obs == 0)
  bo <- blend_motion(NA, NA, 5, 5, 1)
  stopifnot(bo$u == 5, bo$v == 5, bo$w_obs == 1)

  # Lead-time weights: 1.0 / 0.5 / 0.0 at +0 / +60 / +180 min.
  lw <- obs_weight(c(-5, 0, 30, 60, 120, 180, 240))
  stopifnot(all(abs(lw - c(1, 1, 0.75, 0.5, 0.25, 0, 0)) < 1e-12))

  # 4. Displacement conversion: one degree per hour at the equator.
  d_e <- motion_from_displacement(0, 0, 1, 0, 60)
  d_n <- motion_from_displacement(0, 0, 0, 1, 60)
  stopifnot(
    abs(d_e$u_kmh - 111.32) < 1e-9,
    abs(d_e$v_kmh) < 1e-12,
    abs(d_n$v_kmh - 110.57) < 1e-9,
    abs(d_n$u_kmh) < 1e-12
  )

  # A north-east displacement near Asuncion stays in the NE quadrant.
  d_ne <- motion_from_displacement(-57.6, -25.3, -57.1, -24.8, 30)
  stopifnot(
    d_ne$u_kmh > 0, d_ne$v_kmh > 0,
    d_ne$dir_to_deg > 30, d_ne$dir_to_deg < 60
  )

  # Vectorised input and explicit rejection of a zero time step.
  dv <- motion_from_displacement(c(0, 0), c(0, 0), c(1, 0), c(0, 1), c(60, 60))
  stopifnot(length(dv$u_kmh) == 2)
  bad <- try(motion_from_displacement(0, 0, 1, 0, 0), silent = TRUE)
  stopifnot(inherits(bad, "try-error"))

  cat("nowcast_motion selftest: OK\n")
}

main <- function() {
  if (has_flag("--help") || has_flag("-h")) {
    usage()
    return(invisible(NULL))
  }
  if (has_flag("--selftest")) {
    selftest()
    return(invisible(NULL))
  }

  input <- arg_value("--input")
  out <- arg_value("--out")
  if (is.null(input)) {
    stop("--input is required (or use --selftest)", call. = FALSE)
  }
  if (is.null(out)) stop("--out is required", call. = FALSE)
  if (!file.exists(input)) stop("Input not found: ", input, call. = FALSE)

  parsed <- fromJSON(input, simplifyVector = TRUE)
  fields <- extract_fields(parsed)

  units <- if (!is.null(fields$units) && length(fields$units) >= 1L) {
    normalise_units(fields$units)
  } else {
    "m_s"
  }

  report <- build_report(
    fields,
    units = units,
    input_path = input,
    generated_utc = arg_value("--generated-utc")
  )

  dir.create(dirname(out), recursive = TRUE, showWarnings = FALSE)
  write_json(
    report, out,
    pretty = TRUE, auto_unbox = TRUE, na = "null", digits = 6
  )

  # Read the file back so a malformed write fails the command.
  check <- fromJSON(out, simplifyVector = FALSE)
  if (!identical(as.integer(check$n_records), as.integer(report$n_records))) {
    stop("Output validation failed: n_records mismatch", call. = FALSE)
  }
  if (length(check$records) != report$n_records) {
    stop("Output validation failed: records length mismatch", call. = FALSE)
  }

  cat(sprintf(
    "nowcast_motion: %d record(s), units=%s\n", report$n_records, units
  ))
  cat("output:", out, "\n")
}

if (sys.nframe() == 0L) {
  main()
}
