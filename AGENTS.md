# AGENTS.md — Ára Alert (`ara-meteo-py`)

Este repositorio es un proyecto independiente dentro de `Proyectos_PY` y hereda el
estándar del workspace (`../../AGENTS.md`), con las reglas específicas de un producto
operacional de alerta temprana.

## Reglas específicas

1. **No es un servicio oficial.** La DMH-DINAC es la autoridad. Todo mensaje público
   lleva “NO OFICIAL DMH” y enlace a `www.ara-alert.com`.
2. **`shadow_mode: true` por defecto.** Ningún aviso público hasta completar una
   temporada en sombra y la compuerta G2 de `docs/PLAN_REVIEW.md`.
3. **Dos disparadores independientes** para naranja/rojo. Sin excepciones.
4. **Datos crudos inmutables.** `datos/raw/` no se edita; se versiona por hash.
5. **Nada de números duros en mensajes.** Niveles, ventanas y magnitudes salen del
   motor y del `MANIFEST.json`, no se escriben a mano.
6. **Sin datos personales en el repositorio.** Suscriptores, teléfonos y correos viven
   en la base de datos de producción, nunca en Git.
7. **Blitzortung prohibido** para alertas (sus términos lo vedan). Usar GLM y la red
   de la DMH.
8. **Sin `.pkl`.** Modelos como ONNX o parámetros tabulares.
9. **R para verificación y calibración; Python para ingestión/API.** El pipeline
   operativo puede ser Python, pero la validación estadística se reproduce en R.
10. **SAP congelado** (`v0.1-sap-frozen`) antes de abrir el período de prueba.
11. **CAP 1.2** como formato de intercambio; el JSON propio es interno.
12. **Apagado probado** antes de cada temporada.

## Comandos

```bash
make check-env   # toolchain y paquetes
make freeze      # re-descarga fuentes livianas + GOES si falta
make analyze     # tablas, métricas y figuras
make manifest    # MANIFEST.json + HASHES.sha256
make audit       # tests + verificación de hashes
```

## Estructura

- `auditoria/fase0_linea_base/2026-12-08/` — expediente congelado.
- `docs/` — SAP, verificación, producto, gobernanza, fuentes.
- `docs/es/` — protocolo operativo y resumen ejecutivo.
- `scripts/` — congelamiento, parsing, análisis, manifiesto.
- `web/` — PWA Svelte 5 + MapLibre GL (build con `npm run build`; `web/dist` no se versiona).
