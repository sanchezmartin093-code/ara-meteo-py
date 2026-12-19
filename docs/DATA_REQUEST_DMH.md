# Solicitud formal de datos a la DMH-DINAC (Ley 5282/2014)

**Estado:** plantilla lista para enviar. No es asesoría legal.
**Objeto:** obtener la historia y los metadatos que hoy no existen como API pública,
para poder verificar el sistema sin inventar verdad.

> **Nota operativa (2026-12-19):** la nota formal en español para DMH, SEN y
> municipalidades de Gran Asunción está en
> [`SOLICITUD_DATOS_RAUDAL_2026-12-19.md`](SOLICITUD_DATOS_RAUDAL_2026-12-19.md).
>
> La DMH ya expone un histórico público de **precipitación acumulada diaria**
> por estación (`/precipitacion-automatica/data.php?fecha=YYYY-MM-DD` y
> `exportar.php?fecha=...`), que Ára Alert consume y documenta en
> [`RAUDAL_CALIBRATION.md`](RAUDAL_CALIBRATION.md) §6. Sigue siendo necesario
> pedir la **serie cada 10 minutos** y el **archivo histórico de radar** (el
> radar de San Lorenzo está fuera de servicio desde mayo de 2026).

---

## 1. Datos solicitados

| # | Dataset | Periodo | Cadencia | Formato deseado | Uso |
|---|---|---|---|---|---|
| 1 | EMAs — observaciones de superficie | 2019-01-01 → presente | **10 min** (no solo acumulado diario) | CSV UTF-8 o JSON | Verificación W1/R1/R2, control de calidad |
| 2 | EMAs — metadatos de estación | actual | — | CSV | Coordenadas, altura, tipo, estado, historial |
| 3 | CAP — avisos oficiales | 2018 → presente | por evento | XML CAP 1.2 + índice | Baseline oficial y comparación de lead time |
| 4 | Radar San Lorenzo — archivo histórico (si existe) y operación futura | desde operación → presente | 5–10 min | NetCDF/GeoTIFF + volumen | Validación de reflectividad, Z–R y QPE |
| 5 | WRF-DMH | si es público | por ciclo | GRIB2/NetCDF | Entorno de alta resolución |
| 6 | Registro de impactos (DMH/SEN/municipios) | 2019 → presente | por evento | CSV | IBF y verificación por impacto |

Variables mínimas de superficie: temperatura, humedad relativa, presión QNH,
precipitación, velocidad y dirección del viento, ráfaga, radiación (si existe),
y marca de tiempo UTC + local.

## 2. Condiciones de uso

- Los datos se usan para **verificación y análisis**, no para emitir avisos
  oficiales ni para reemplazar a la DMH.
- Se preserva la atribución a la DMH-DINAC en cada tabla, figura y publicación.
- No se solicitan datos personales; las estaciones son infraestructura pública.
- Los datos crudos se archivan con hash SHA-256 y no se modifican.
- La publicación de derivados se coordina con la DMH antes de su difusión.
- Se acepta cualquier licencia o acuerdo de uso que la DMH defina.

## 3. Formato de entrega

- Preferido: CSV/JSON con codificación UTF-8, coma decimal punto, timestamps ISO 8601
  en UTC y columnas documentadas.
- Alternativa: NetCDF/Parquet con diccionario de variables.
- Se solicita un diccionario de datos y una nota de latencia/control de calidad.

## 4. Texto de la nota

> **Asunto:** Solicitud de acceso a información pública — datos meteorológicos
> históricos y metadatos de la DMH-DINAC.
>
> Estimados señores:
>
> En el marco de la Ley 5282/2014 de libre acceso a la información pública,
> solicito acceso a los datos históricos de las estaciones meteorológicas
> automáticas (EMAs), al archivo de avisos CAP y a los metadatos de estación,
> con el detalle del punto 1. El uso previsto es la verificación independiente
> de un prototipo experimental de nowcasting (Ára Alert), sin sustituir ni
> contradecir los avisos oficiales de la DMH-DINAC.
>
> Los datos se conservarán con atribución, hash de integridad y sin datos
> personales. Quedo a disposición para firmar un acuerdo de uso, un MOU de
> cooperación o cualquier condición que la DMH considere necesaria.
>
> Se solicita indicar el formato, la vía de entrega, el costo si existiera y el
> plazo estimado. Agradezco de antemano la atención.
>
> **[Nombre, institución, correo, teléfono]**

## 5. Seguimiento

- Registrar número de expediente y fecha de presentación.
- Si no hay respuesta en el plazo legal, insistir por escrito y documentar.
- Con los datos recibidos: `make manifest`, `make verify-dataset-test` y
  `make hindcast` para incorporarlos al archivo.
- Actualizar `docs/GOVERNANCE_READINESS.json` solo cuando exista evidencia
  verificable, no por una promesa verbal.
