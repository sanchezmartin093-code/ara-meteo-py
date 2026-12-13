# R geospatial runtime for the out-of-process artifact fetchers.
#
# rocker/geospatial has terra, GDAL (GRIB/netCDF) and jsonlite, but the GOES
# products fetcher also shells out to curl (S3 listing) and ncdump (GLM).
FROM rocker/geospatial:4.6.2

RUN apt-get update \
    && apt-get install -y --no-install-recommends curl netcdf-bin \
    && rm -rf /var/lib/apt/lists/*
