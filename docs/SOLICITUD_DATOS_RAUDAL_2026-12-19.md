# Solicitud de datos públicos para verificación y mejora del mapa de raudales

**Fecha:** 19 de diciembre de 2026
**Solicitante:** [Nombre y apellido], [institución / Universidad Nacional de Asunción], [correo], [teléfono]
**Destinatario principal:** Dirección de Meteorología e Hidrología (DMH-DINAC)
**Con copia a:** Secretaría de Emergencia Nacional (SEN); Municipalidad de Asunción; municipalidades de Gran Asunción (Luque, San Lorenzo, Lambaré, Fernando de la Mora, Ñemby, Villa Elisa, Mariano Roque Alonso, Capiatá, Itauguá, Areguá, Limpio, San Antonio, J. Augusto Saldívar)

**Referencia:** Ley N.º 5282/2014 de libre acceso a la información pública y
transparencia gubernamental.

---

## 1. Objeto

Solicito acceso a datos históricos y metadatos públicos necesarios para
verificar, documentar y mejorar un prototipo experimental de monitoreo de
lluvia intensa y raudales urbanos denominado **Ára Alert**, desarrollado sin
fines de lucro y con carácter **no oficial**. El objetivo es comparar el
desempeño del prototipo contra observaciones de superficie, registros
históricos de precipitación y reportes de impacto, sin sustituir ni
contradecir los avisos oficiales de la DMH-DINAC.

Ára Alert ya utiliza datos públicos de la DMH (estaciones automáticas en
tiempo real e histórico diario de precipitación acumulada), datos satelitales
GOES-19/GLM, modelos GFS/GEFS/ECMWF de acceso abierto, OpenStreetMap, SRTM y
ESA WorldCover. Para calibrar umbrales y mejorar la exactitud del mapa de
raudales falta la información detallada que se detalla a continuación.

## 2. Datos solicitados

### 2.1 Dirección de Meteorología e Hidrología (DMH-DINAC)

| # | Dataset | Periodo mínimo | Cadencia | Formato preferido | Uso |
|---|---|---|---|---|---|
| 1 | Precipitación de estaciones automáticas (EMAs) | 2019-01-01 → presente | **cada 10 minutos** | CSV UTF-8 o Parquet | Ráfagas de lluvia, calibración de umbrales de raudal |
| 2 | Metadatos e historial de estaciones EMA | 2019 → presente | por cambio | CSV | Coordenadas, altura, tipo, fechas de alta/baja, estado |
| 3 | Precipitación acumulada diaria (si existe versión estructurada) | 2019 → presente | diaria | CSV/JSON | Antecedente y control de calidad; ya se consulta el visor público diario |
| 4 | Archivo histórico de radar de San Lorenzo (si existe) | 2019 → presente | 5–10 minutos | NetCDF/GeoTIFF + metadatos | Reflectividad/dBZ, calibración radar–pluviómetro, QPE |
| 5 | Metadatos y estado del radar | última década | por evento/cambio | JSON/CSV/PDF | Fechas de operación/mantenimiento, calibración, cobertura, algoritmo Z–R |
| 6 | Avisos CAP oficiales históricos | 2019 → presente | por evento | XML CAP 1.2 + índice | Línea base oficial y comparación de tiempos de aviso |
| 7 | Salidas WRF-DMH u otro modelo de alta resolución (si son públicas) | 2019 → presente o disponible | por ciclo | GRIB2/NetCDF | Mejorar forzante de lluvia intensa |

Variables mínimas deseadas para las EMAs: código de estación, nombre,
latitud, longitud, departamento, fecha/hora UTC y local, precipitación del
intervalo en mm, temperatura, humedad relativa, presión QNH, dirección y
velocidad del viento, ráfaga y estado/calidad del dato (`ok`, `sospechoso`,
`faltante`, `mantenimiento`).

### 2.2 Secretaría de Emergencia Nacional (SEN)

| # | Dataset | Periodo | Formato | Uso |
|---|---|---|---|---|
| 1 | Registro histórico de incidentes por raudal o inundación urbana | 2019 → presente | CSV/GeoJSON | Verdad observada de impacto (R2a/b/c) |
| 2 | Puntos críticos / cruces con historial de raudal | última versión | GeoJSON/CSV | Validar capa de puntos críticos |
| 3 | Informes de respuesta o asistencia por eventos severos (sin datos personales) | 2019 → presente | PDF/CSV | Contexto y controles de impacto |

Campos mínimos: identificador, fecha y hora (UTC/local), intersección o
coordenadas (o barrio/municipio), municipio, departamento, tipo de evento,
profundidad aproximada del agua (cm), si el cruce fue intransitable, vehículos
o personas arrastradas/afectadas, fuente y nivel de verificación.

### 2.3 Municipalidad de Asunción y municipalidades de Gran Asunción

| # | Dataset | Periodo | Formato | Uso |
|---|---|---|---|---|
| 1 | Registro de anegamientos/raudales urbanos y reclamos consolidados (sin datos personales) | 2019 → presente | CSV/GeoJSON | Verdad de impacto local y controles negativos |
| 2 | Inventario de puntos críticos, sumideros, bocas de tormenta y obras de drenaje | última versión | GeoJSON/CSV | Mejorar susceptibilidad y validación de calles |
| 3 | Capacidad o mantenimiento de drenaje pluvial por zona (si es público) | disponible | CSV/GeoJSON | Reducir incertidumbre del modelo 1D de calles |

## 3. Formato, licencia y tratamiento

- Preferentemente CSV UTF-8 sin BOM, delimitador coma, punto decimal,
  timestamps ISO 8601 en UTC y columnas documentadas; alternativamente
  Parquet, GeoJSON, NetCDF o GRIB2 con diccionario de variables.
- Se solicita indicar licencia o condiciones de uso, atribución requerida y
  si existen costos de entrega. Se acepta firmar un acuerdo de uso o MOU con
  la DMH-DINAC y las instituciones que correspondan.
- Los datos se usarán exclusivamente para verificación, investigación y
  mejora de un producto experimental sin fines de lucro. No se publicarán
  datos personales ni se redistribuirán datos cuya licencia lo impida.
- Ára Alert mantiene la leyenda **NO OFICIAL DMH-DINAC** y no emite avisos
  oficiales. Los datos crudos se preservarán con atribución y hash SHA-256.

## 4. Pedido concreto

Se solicita indicar:

1. disponibilidad de los datasets enumerados, especialmente la serie de
   **precipitación cada 10 minutos (2019–presente)** y el **archivo histórico
   de radar**;
2. formato, vía de entrega, plazo estimado y costo, si correspondiera;
3. referencia o número de expediente asignado a esta solicitud.

Quedo a disposición para ampliar detalles técnicos, firmar los acuerdos de
uso necesarios o coordinar una reunión técnica.

Atentamente,

**[Nombre y apellido]**
[Institución / cargo]
[Correo electrónico] · [Teléfono]
[Localidad], Paraguay
