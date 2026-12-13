# Public-alert gate — leave shadow mode only when every item is true

**Current mode:** `shadow_mode: true`. Public alerts are disabled.  
**Authority:** DMH-DINAC remains the sole competent meteorological authority.

## 1. Readiness file

`docs/GOVERNANCE_READINESS.json` is the machine-readable checklist:

```json
{
  "mou_signed": false,
  "institutional_host": false,
  "on_call_24_7": false,
  "slo_published": false,
  "sap_frozen": false,
  "guarani_reviewed": false,
  "legal_review": false,
  "privacy_review": false,
  "kill_switch_tested": false,
  "cap_authority_acknowledged": true
}
```

Every field except `cap_authority_acknowledged` is intentionally false. Do not
flip `shadow_mode` until all are true and documented.

## 2. Checks

```bash
make governance-test    # offline selftest
make governance-check   # strict: fails if shadow=false and readiness is incomplete
```

`make audit` runs the selftest only, because the project is still in shadow mode.

## 3. Runtime guard

The server fails closed:

- if `SHADOW_MODE=false` **and** `ARA_GOVERNANCE_READY` is not `1`, it exits
  before binding the port;
- the Python gate is the auditable checklist; the environment flag is the last
  line of defence against an accidental deployment.

## 4. What each item means

| Item | Evidence required |
|---|---|
| `mou_signed` | Signed MOU/agreement with DMH-DINAC or an institutional host. |
| `institutional_host` | Named university/NGO/municipality accountable for operations. |
| `on_call_24_7` | Staffed rota, escalation path, kill switch owner. |
| `slo_published` | Latency/availability SLO and a measured baseline. |
| `sap_frozen` | Git tag `v0.1-sap-frozen` and deviations log. |
| `guarani_reviewed` | Native-speaker review of Guaraní public copy. |
| `legal_review` | Liability, terms of use, disclaimers, data protection. |
| `privacy_review` | PIA completed; subscriber data minimisation and retention. |
| `kill_switch_tested` | Documented test of `ARA_KILL_SWITCH=1`. |
| `cap_authority_acknowledged` | DMH-DINAC is named as the authority in every CAP/JSON/RSS item. |

## 5. What we can say before the gate

We can say: “implemented”, “unit-tested”, “open”, “shadow mode”, “experimental”.
We cannot say: “validated”, “operational”, “calibrated”, “official”, or “10 km
resolution” without the display-grid qualifier.

A public launch without these items is a governance failure, not a technical
success.
