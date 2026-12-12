# Resumen ejecutivo — Ára Alert (fase 0)

## Qué es

Ára Alert (`www.ara-alert.com`) es un prototipo de aviso temprano de viento destructivo y
lluvia torrencial para **todo el Paraguay** (17 departamentos y Asunción). Combina modelos globales abiertos, satélite
GOES-19, radar regional (cuando esté disponible) y una red de barómetros de superficie.
No es un servicio oficial: la DMH-DINAC sigue siendo la autoridad.

## Qué encontramos en el temporal del 8 de diciembre de 2026

- La DMH **sí avisó**: boletín especial del 7/12 con 60–90 mm y ráfagas ~90 km/h
  "puntualmente superiores" para Asunción/Central.
- El avión meteorológico registró **40 kt (74 km/h)** a las 21:56, con **998 hPa**
  (caída de 12 hPa) y viento del **070°**. Después la estación quedó **12 h sin reportar**.
- El mecanismo no fue un microburst clásico: la evidencia apunta a una **baja de estela
  (wake low)** detrás del sistema, con componente de onda de gravedad.
- El único radar del país está **fuera de servicio desde mayo de 2026**. Los radares
  argentinos son públicos pero sin archivo histórico accesible.
- La cifra de "37 km/h" del diagnóstico preliminar corresponde a las 20:00, una hora
  antes del pico. No es un problema de ventana de muestreo del METAR.

## Qué cambia en el plan

1. El motor de viento debe girar alrededor de **presión**, no solo de rayos y DCAPE.
2. La promesa de "15–35 min" se reemplaza por "0–18 h, con nowcast de 10–30 min cuya
   base depende de la red de barómetros".
3. Se elimina Blitzortung: sus términos **prohíben** el uso en sistemas de alerta.
4. Se elimina la tabla de POD/FAR sin fuente; se reemplaza por un protocolo de
   verificación pre-registrado.
5. Se agrega lo que faltaba: **red de barómetros**, radar SINARAME, CAP de la DMH,
   WRF de la DMH y radiosondeo.

## Fases

| Fase | Tiempo | Producto |
|---|---|---|
| 0 | ahora | expediente congelado, mecanismo, SAP, protocolo |
| 1 | 3 meses | 5 barómetros, grabador, modelo v0 |
| 2 | 6 meses | temporada en sombra (sin avisos públicos) |
| 3 | 12 meses | web pública + email |
| 4 | 18 meses | push + SMS, expansión |

## Costos (orden de magnitud)

- 10 barómetros instalados: USD 3.000–8.000.
- Nube: USD 1.000/año.
- SMS crítico: USD 1.000–3.000/temporada.
- Legal/privacidad: USD 2.000–5.000.
- Personas: 0,5–1 FTE + guardia.

## Dónde encaja frente a los sistemas oficiales

La región ya tiene servicios meteorológicos con mandato legal y avisos oficiales de
6–48 h. Paraguay suma la DMH-DINAC (avisos numerados, boletines especiales) y la SEN
(SAT-SEN: app, SMS y dispositivos SAT/SATITO). Lo que no existe es una capa local,
sub-horaria, probabilística y verificable para las tormentas de Paraguay. Ára Alert
ocupa ese hueco: no reemplaza a la DMH ni a la SEN, y no cubre calor, sequía ni
inundación fluvial. La comparación completa —país por país, con niveles,
canales y brechas— está en [`REGIONAL_LANDSCAPE.md`](../REGIONAL_LANDSCAPE.md) y en
<https://www.ara-alert.com/comparativa/>.

## Riesgos principales

- Sin archivo histórico no hay modelo validable.
- Sin radar no se ve el jet de entrada trasera (RIJ).
- Sin acuerdo con la DMH no hay legitimidad ni CAP.
- Sin guardia 24/7 no hay servicio operativo.
- Sin red de barómetros no hay nowcast de 20–30 min.

## Decisión recomendada

No construir la app todavía. Congelar el expediente, instalar la red de barómetros,
firmar el acuerdo con la DMH y correr una temporada en sombra. La app se construye
cuando existan datos, verificación y gobernanza.
