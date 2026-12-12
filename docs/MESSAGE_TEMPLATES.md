# Message templates — Ára Alert

**Status:** template. Spanish is the source of truth; Guaraní is a pilot and must be
reviewed by a native speaker before public use. Every message carries
**NO OFICIAL DMH-DINAC** until an MOU says otherwise.

## 1. Principles

1. **Action first:** say what to do, not only the hazard.
2. **One level, one hazard, one window, one area.**
3. **Uncertainty is explicit:** probability/confidence and what can change.
4. **No jargon:** “ráfaga” > “RIJ”; “calle anegada” > “flash flood proxy”.
5. **Short and testable:** SMS 155/355 GSM-7, push ≤ 180 chars.
6. **Never delete:** close or correct an alert; keep the audit trail.
7. **Authority:** “NO OFICIAL DMH-DINAC” + “En emergencia, seguí a la DMH/SEN.”

## 2. Channel limits

| Channel | Limit | Notes |
|---|---|---|
| CAP 1.2 | structured | headline/description/instruction/area; `status=Test` in shadow |
| SMS | 155 chars (1 part), 355 (2 parts) | GSM-7 only; no emojis/accents outside GSM-7 |
| Push | 180 chars | title + body; deep link to `/estado/` |
| Email | 600 words | subject + action + evidence + unsubscribe |
| WhatsApp | 300 chars | template approved; opt-in |
| RSS/JSON | structured | machine-readable; no PII |

## 3. Mandatory fields

- Level: informativo / amarillo / naranja / rojo.
- Hazard: viento / lluvia / granizo / raudal / compuesto.
- Area: department + locality/polygon.
- Window: start–end local (America/Asunción, UTC−3).
- Action: 1–3 concrete steps.
- Confidence: probability or “baja/media/alta” + why.
- Sources: GFS/GOES/estación/presión.
- Authority: **NO OFICIAL DMH-DINAC**.

## 4. SMS templates (GSM-7)

**Amarillo — viento**
```
[AMARILLO] Viento fuerte en {area}, {ventana}. Asegura techo y objetos. Evita arboles y cables. NO OFICIAL DMH.
```

**Naranja — viento**
```
[NARANJA] Rafagas {p50}-{p90} km/h en {area}, {ventana}. Guarda objetos, carga el telefono, no salgas si no es necesario. NO OFICIAL DMH.
```

**Rojo — viento**
```
[ROJO] Viento destructivo en {area}, {ventana}. Refugiate en un lugar solido, alejate de ventanas y arboles. NO OFICIAL DMH. Emergencia: 911.
```

**Naranja — lluvia/raudal**
```
[NARANJA] Lluvia intensa {mm} mm/h en {area}, {ventana}. No cruces calles anegadas; movete a un lugar alto. NO OFICIAL DMH.
```

**Granizo (proxy)**
```
[AMARILLO] Probable granizo en {area}, {ventana}. Guarda el auto y protege cultivos. Es proxy experimental sin radar. NO OFICIAL DMH.
```

**All-clear**
```
[CIERRE] El aviso por {peligro} en {area} finalizo a las {hora}. Mantene precaucion. NO OFICIAL DMH.
```

**Correction**
```
[CORRECCION] Aviso {id}: {que cambia}. Segui las indicaciones actualizadas. NO OFICIAL DMH.
```

**Test**
```
[PRUEBA] Mensaje de prueba del sistema. No es una alerta real. NO OFICIAL DMH.
```

## 5. Push templates

**Naranja — viento**
> **Naranja: viento severo en {area}**  
> Ráfagas {p50}–{p90} km/h entre {inicio} y {fin}. Guardá objetos, cargá el teléfono y evitá árboles. NO OFICIAL DMH.

**Rojo — viento**
> **Rojo: viento destructivo en {area}**  
> {inicio}–{fin}. Refugiate en un lugar sólido, lejos de ventanas y árboles. NO OFICIAL DMH. Emergencia: 911.

**Lluvia/raudal**
> **Naranja: lluvia intensa en {area}**  
> {mm} mm/h hasta {fin}. No cruces calles anegadas; buscá un lugar alto. NO OFICIAL DMH.

## 6. CAP 1.2 mapping

```xml
<info>
  <language>es-PY</language>
  <category>Met</category>
  <event>Viento severo</event>
  <urgency>Expected</urgency>
  <severity>Severe</severity>
  <certainty>Likely</certainty>
  <senderName>Ára Alert (Experimental - NO OFICIAL DMH)</senderName>
  <headline>Naranja: viento severo en Central</headline>
  <description>Ráfagas 90–110 km/h entre 21:00 y 23:00 PY. Probabilidad 70%.</description>
  <instruction>Asegurá el techo, guardá objetos y evitá árboles y cables.</instruction>
  <area><areaDesc>Central, Paraguay</areaDesc><polygon>...</polygon></area>
</info>
```

## 7. Guaraní (pilot — native review required)

Spanish remains authoritative. These are drafts:

| Spanish | Guaraní (draft) |
|---|---|
| Viento fuerte | Yvytu hatã |
| Lluvia intensa | Ama vai |
| Granizo | Amandau |
| Raudal / calle anegada | Y yvate / tape hye |
| Refugiate | Eñangareko / ekañy |
| No cruces | Ani rehasa |
| Cuidado | Eñangareko |
| Fin del aviso | Aviso opa |

**SMS Guaraní (draft):**
```
[NARANJA] Yvytu hatã {area}pe, {ventana}. Eñangareko nde róga ha ani reho yvytu guasupe. NO OFICIAL DMH.
```

Do not publish Guaraní until a native reviewer signs off. Keep the Spanish version
alongside it.

## 8. Before sending — checklist

- [ ] Correct level and hazard; two triggers for orange/red.
- [ ] Area and window in local time.
- [ ] Action is concrete and doable.
- [ ] Confidence and sources included.
- [ ] **NO OFICIAL DMH-DINAC** present.
- [ ] GSM-7 length verified (SMS) / ≤ 180 chars (push).
- [ ] No personal data, no exact addresses.
- [ ] Logged with `alert_id`, approver and timestamp.
- [ ] Correction/all-clear path defined.
