---
layout: default
title: Ára Alert
---

# Ára Alert

**Nowcasting experimental de viento destructivo y lluvia torrencial para Paraguay.**

**Sitio público / app:** [https://www.ara-alert.com/](https://www.ara-alert.com/) ·
**Código:** [GitHub](https://github.com/sanchezmartin093-code/ara-meteo-py)

> **Estado: Fase 0.** La app pública experimental ya está disponible en
> [ara-alert.com](https://www.ara-alert.com/); el modelo operativo y el envío de alertas
> siguen en desarrollo. **No hay avisos públicos** (`shadow_mode = true`).
> Ára Alert **no es un servicio oficial**: la Dirección de Meteorología e Hidrología
> (DMH-DINAC) es la autoridad competente.

## Qué es

Un prototipo de interés público, sin fines de lucro, para llenar el hueco de las últimas
dos horas antes del impacto: un aviso local, probabilístico y trazable, complementario al
aviso oficial.

## Qué se congeló

- 5 estaciones METAR/SPECI del 7–9 de diciembre de 2026.
- Observatorio de San Lorenzo (OMBG).
- GOES-19: 4 frames ABI 10.3 µm + 360 archivos GLM.
- Registro de prensa e impactos.
- Manifiesto y hashes SHA-256.

## Hallazgo principal

El temporal del 8-D fue una **baja de estela (wake low)**, no un microburst: 998 hPa,
caída de 11,8 hPa/h, viento del 070° y 74 km/h en el aeropuerto a las 21:56, seguido de
12 horas sin reporte. La cifra de "37 km/h" correspondía a una hora antes del pico.

## Documentos

- [Guía de la interfaz y tutorial rápido](UI_GUIDE.html)
- [Estado de capacidades (matriz de madurez)](CAPABILITY_MATURITY.html)
- [Arquitectura del modelo (nota histórica)](ARCHITECTURE_V1.html)
- [Dos capas: peligro meteorológico vs. nivel de protección civil](HAZARD_ACTION_LAYERS.html)
- [Pronóstico basado en impactos (IBF)](IBF.html)
- [Raudal: cadena, límites y verificación](RAUDAL.html)
- [WRF-SMN 4 km: sonda y plan de integración](WRF_SMN.html)
- [Temporada en sombra: archivo y compuerta](SHADOW_SEASON.html)
- [Verdad independiente: IMERG, SINARAME y EMAs](INDEPENDENT_TRUTH.html)
- [Verificación de estación en vivo (ASOS): primer ciclo](LIVE_STATION_VERIFICATION.html)
- [Compuerta de alertas públicas](PUBLIC_ALERT_GATE.html)
- [Solicitud formal de datos a la DMH](DATA_REQUEST_DMH.html)
- [Solicitud de datos de raudal a DMH, SEN y municipalidades (2026-12-19)](SOLICITUD_DATOS_RAUDAL_2026-12-19.html)
- [Objetivos de servicio (SLO)](SLO.html)
- [Flujo de datos y privacidad](PRIVACY_DATA_FLOW.html)
- [Hindcast sin presupuesto: catálogo, archivos y verificación](HINDCAST.html)
- [Red PWS/barómetros sin presupuesto: registro, QC y calibración](PWS_NETWORK.html)
- [Decisión de stack: Rust + Contabo + Cloudflare R2](STACK_RUST_CONTABO.html)
- [Plan sin presupuesto y sin radar](ZERO_BUDGET_PLAN.html)
- [Comparación con el servicio actual](CAPABILITY_COMPARISON.html)
- [Panorama regional: Paraguay y América Latina](REGIONAL_LANDSCAPE.html)
- [Diagnóstico del mecanismo](MECHANISM_2026-12-08.html)
- [Auditoría científica 2026-12-11](SCIENTIFIC_AUDIT_2026-12-11.html)
- [Movimiento de nowcast: Corfidi y blending](NOWCAST_MOTION.html)
- [Flujo óptico GOES para nowcasting](NOWCAST_OPTICAL_FLOW.html)
- [Plan de evolución verificado: nowcast físico, probabilidades e impacto sectorial](NOWCAST_EVOLUTION_PLAN_2026-12-13.html)
- [Entradas de nowcast: QC multisensor y máscara de sensores](NOWCAST_INPUTS.html)
- [Nowcast determinista: advección C13/GLM y compuertas físicas](DETERMINISTIC_NOWCAST.html)
- [Ablación de nowcast: persistencia, NE fijo y flujo óptico](NOWCAST_ABLATION.html)
- [Ensamble de corto plazo: perturbación de movimiento 0–60 min](SHORT_RANGE_ENSEMBLE.html)
- [Verificación del ensamble: CRPS, Brier y rank histogram](ENSEMBLE_VERIFICATION.html)
- [Impacto sectorial conservador: raudales, red eléctrica, movilidad y aire libre](SECTORAL_IMPACTS.html)
- [CAP certainty: mapeo opcional por probabilidad](CAP_CERTAINTY.html)
- [Catálogo de verificación: celdas de 10 km y anclas de subcuenca](VERIFICATION_CATALOG.html)
- [Reporte de línea base (hindcast descriptivo)](BASELINE_REPORT.html)
- [Calibración de umbrales](CALIBRATION.html)
- [Constructor de datasets de verificación](VERIFICATION_DATASET.html)
- [Monitoreo externo](MONITORING.html)
- [Worker de ingesta y servidor web puro](INGEST_WORKER.html)
- [ECMWF Open Data: sonda y estado](ECMWF_OPEN_DATA.html)
- [Validación ECMWF contra estaciones](ECMWF_STATION_VALIDATION.html)
- [Productos GOES-19 cuantitativos](GOES_PRODUCTS.html)
- [Expediente congelado](CASE_FREEZE_2026-12-08.html)
- [Plan de análisis (SAP)](SAP.html)
- [Protocolo de verificación](VERIFICATION_PROTOCOL.html)
- [Gobernanza, legal y ética](GOVERNANCE_LEGAL_ETHICS.html)
- [Fuentes y licencias](DATA_SOURCES_LICENSES.html)
- [Costos](COST_MODEL.html)
- [Preguntas abiertas](OPEN_QUESTIONS.html)
- [Revisión del plan](PLAN_REVIEW.html)
- [Runbook operativo y kill switch](RUNBOOK.html)
- [Plantillas de mensajes (es/gn)](MESSAGE_TEMPLATES.html)
- [Evaluación de impacto en privacidad (PIA)](PIA_TEMPLATE.html)
- [Plantilla de MOU con la DMH](MOU_DMH_TEMPLATE.html)
- [Accesibilidad e inclusión](ACCESSIBILITY.html)
- [Política de retención de archivo](ARCHIVE_RETENTION.html)
- [Flujo de revisión en guaraní](GUARANI_REVIEW.html)
- [Checklist de congelamiento del SAP](SAP_FREEZE_CHECKLIST.html)
- [Arquitectura de entrega de alertas](ALERT_DELIVERY_ARCHITECTURE.html)
- [Verificación y reporte](https://www.ara-alert.com/verificacion/)
- [Qué hacer según el nivel](https://www.ara-alert.com/impacto/)
- [Accesibilidad](https://www.ara-alert.com/accesibilidad/)
- [Estado del servicio en vivo](https://www.ara-alert.com/estado/)
- [Protocolo operativo (es)](es/PROTOCOLO_OPERATIVO.html)
- [Resumen ejecutivo (es)](es/RESUMEN_EJECUTIVO.html)

## Repositorio

Código, datos y reproducibilidad: [github.com/sanchezmartin093-code/ara-meteo-py](https://github.com/sanchezmartin093-code/ara-meteo-py).

## Aviso

Los avisos son probabilísticos y pueden fallar. Este sitio no reemplaza las instrucciones
oficiales. No usar para decisiones de vida o muerte.
