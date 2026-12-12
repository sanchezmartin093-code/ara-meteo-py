# Guaraní review workflow

**Status:** pilot. Spanish is the source of truth. Guaraní must be reviewed by a native
speaker before any public alert or page uses it.

## 1. Scope

- Public messages: SMS, push, CAP, email, WhatsApp.
- Web/status/impact/verification pages.
- App labels and empty states.
- Legal/privacy notices (higher bar: legal review + native review).

## 2. Principles

1. **Action first:** the Guaraní version must say what to do, not only translate the noun.
2. **Short and spoken:** prefer everyday Guaraní; avoid literal Spanish syntax.
3. **One term, one meaning:** keep a glossary and use it everywhere.
4. **Numbers and place names:** keep them unchanged; do not translate department names.
5. **No machine translation without review:** MT can draft, never publish.
6. **Both languages together** until native review is signed off.

## 3. Glossary (draft — native review required)

| Spanish | Guaraní (draft) | Notes |
|---|---|---|
| tiempo / clima | ára | brand root |
| viento fuerte | yvytu hatã | |
| viento destructivo | yvytu vai | confirm intensity |
| lluvia intensa | ama vai | |
| granizo | amandau | confirm regional use |
| raudal / calle anegada | y yvate / tape hye | confirm |
| tormenta | ara vai | |
| refugiate | eñangareko / ekañy | confirm imperative |
| no cruces | ani rehasa | |
| cuidate | eñangareko | |
| emergencia | jehasa asy | confirm official use |
| aviso | marandu | |
| fin del aviso | aviso opa | |

Do not publish a term marked “confirm” until a native reviewer approves it.

## 4. Review checklist

- [ ] A native Guaraní speaker reviewed the full string in context (SMS, push, page).
- [ ] The action is clear without the Spanish version.
- [ ] Hazard, level, area and window are unambiguous.
- [ ] Numbers, units and local time are correct.
- [ ] No personal data or place names translated incorrectly.
- [ ] GSM-7 length is respected for SMS (155/355).
- [ ] The reviewer signed off in the PR (`gn-review` label).
- [ ] The glossary was updated with any new term.

## 5. Publication gate

1. Draft in a PR with the `gn-review` label.
2. Native reviewer comments and approves.
3. Update `docs/GUARANI_REVIEW.md` glossary and the public string.
4. Keep the Spanish version available; do not replace it.
5. For alerts, test the full path (CAP/SMS/push) in shadow mode before public use.

## 6. Current strings to review

- `docs/MESSAGE_TEMPLATES.md` (SMS/push/CAP drafts).
- `web/src/lib/ScienceModal.svelte` (pilot labels).
- `web/public/impacto/index.html` (actions).
- `web/public/estado/index.html` (status labels).
- Future `/gn/` pages.

## 7. Contact

Open an issue with the `gn-review` label or contact the maintainer listed in `AUTHORS.md`.
