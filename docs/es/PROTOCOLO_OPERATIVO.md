# Protocolo operativo — Ára Alert (borrador)

> **Ára Alert no es un servicio oficial.** La Dirección de Meteorología e Hidrología
> (DMH-DINAC) es la autoridad competente. Todo mensaje debe decirlo.

## 1. Objetivo

Emitir, de forma automática y trazable, avisos de viento destructivo y lluvia torrencial
para **todo el Paraguay** (17 departamentos y Asunción), con una ventana temporal explícita y el nivel de confianza.

## 2. Roles

| Rol | Responsabilidad |
|---|---|
| Operador de turno | vigilar el panel, aprobar `rojo`, activar el apagado |
| Responsable científico | calibración, revisión de umbrales, informe post-evento |
| Responsable de datos | ingestión, frescura, calidad, archivo |
| Responsable de comunicación | mensajes es/gn, prensa, correcciones |
| Enlace DMH | validación institucional y escalamiento |

## 3. Niveles

| Nivel | Significado | Acción pública |
|---|---|---|
| Informativo | señal interna, sin impacto esperado | no |
| Amarillo | condiciones favorables; vigilancia | web, push opcional |
| Naranja | tormenta severa probable en 1–6 h | push + email |
| Rojo | viento destructivo o lluvia extrema inminente (0–60 min) | push + email + SMS |

## 4. Umbrales (borrador, a calibrar)

- Ráfaga: amarillo 70 km/h · naranja 90 km/h · rojo 110 km/h.
- Lluvia: amarillo 15 mm/h · naranja 30 mm/h · rojo 50 mm/h.
- Wake low: caída ≥ 3 hPa/h en ≥ 2 estaciones + amplitud ≥ 8 hPa + giro del viento ≥ 30°.
- Se exigen **dos disparadores independientes** para naranja y rojo.
- Hiséresis: 20 min. Sin desescalada sin mensaje de "fin de alerta".

## 5. Flujo de decisión

1. Ingesta y control de frescura (si un dato está `stale`, no dispara).
2. Cálculo de features (presión, viento, IR, GLM, radar si hay).
3. Motor de reglas → nivel propuesto + disparadores.
4. Verificación de dos fuentes y de límites de frecuencia.
5. Composición del mensaje (es/gn) + CAP.
6. Envío y registro.
7. Cierre o extensión.

## 6. Plantillas

**SMS rojo (≤ 160 caracteres):**

```
ARA ALERT ROJO 21:40. Viento destructivo en Asuncion/Central en 20-40 min.
Guarda objetos, alejate de arboles y cables. NO OFICIAL DMH. www.ara-alert.com
```

**Push naranja:**

```
Ára Alert · Naranja
Tormenta severa probable en Asunción/Central entre 22:00 y 23:30.
Ráfagas estimadas 90-110 km/h. Evitá espacios abiertos.
Confianza: media. No oficial DMH.
```

**Email (instituciones):** incluye nivel, ventana, P50/P90, disparadores, fuentes,
confianza y enlace al detalle. Adjunta el CAP.

**Guaraní:** pendiente de revisión por hablante nativo. No usar traducción automática.

## 7. Reglas de seguridad

- Máximo 4 mensajes por día y por suscriptor.
- SMS solo para `rojo`.
- Sin alertas sin dos disparadores.
- Sin mensajes entre 00:00 y 06:00 salvo `rojo`.
- Todo mensaje incluye `NO OFICIAL DMH` y el enlace a `www.ara-alert.com`.
- Si la red de presión tiene > 30% de estaciones caídas: `datos_insuficientes`, no
  "sin alerta".

## 8. Apagado (kill switch)

Un operador debe poder, en < 60 s:
- detener la cola de envíos;
- marcar el servicio como degradado en la web;
- purgar un aviso en cola antes de que salga.

Se prueba antes de cada temporada.

## 9. Post-evento

- Informe en 48 h: acierto/fallo, latencia, disparadores, qué cambió.
- Revisión semanal en temporada.
- Informe público anual con tablas de contingencia y curvas de anticipación.
- Los errores se publican; la credibilidad depende de eso.

## 10. Auditoría

Cada aviso guarda: `alert_id`, emisión, nivel, ventana, polígono, disparadores, fuentes,
confianza, versión del modelo, umbrales, resultado observado y latencia. El registro es
inmutable y no contiene datos personales.
