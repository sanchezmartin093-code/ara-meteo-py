# Accessibility and inclusion — checklist

**Goal:** WCAG 2.2 AA, usable on a 3G connection, in Spanish and Guaraní, by people with
low literacy, disabilities, and feature phones. Warnings that cannot be understood do not
protect anyone.

## 1. Perceivable

- [ ] Text contrast ≥ 4.5:1 (≥ 3:1 for large text); do not rely on colour alone.
- [ ] Colour-blind-safe palette (Okabe–Ito for categories, viridis/scico for continuous).
- [ ] All images have alt text or are marked decorative.
- [ ] Map information has a text/table alternative (bulletin, status page).
- [ ] Captions/transcripts for audio or video, if added.

## 2. Operable

- [ ] Full keyboard navigation; visible focus; no keyboard traps.
- [ ] Touch targets ≥ 44×44 px.
- [ ] No motion that cannot be paused (wind particles, animation).
- [ ] Skip link and landmark navigation.
- [ ] Time limits can be extended; alerts do not disappear without a close/correction.

## 3. Understandable

- [ ] `<html lang>` correct; language changes marked.
- [ ] Plain language, short sentences, action-first messages.
- [ ] Consistent levels and colours across web, CAP, SMS and push.
- [ ] Numbers with units and local time (America/Asunción, UTC−3).
- [ ] Guaraní reviewed by a native speaker (see `GUARANI_REVIEW.md`).
- [ ] Low-literacy version: icons + one action per line.

## 4. Robust

- [ ] Semantic HTML; one `<h1>` per page; headings in order.
- [ ] ARIA only where native HTML is insufficient.
- [ ] Works without JavaScript for the critical status and instructions.
- [ ] Tested with NVDA, VoiceOver and TalkBack.
- [ ] Tested at 200% zoom and 320 px width.

## 5. Low bandwidth and offline

- [ ] Initial page usable on 3G; critical status text is small.
- [ ] PWA caches the last status and the 5 content pages.
- [ ] SMS fallback for red alerts; radio/TV templates.
- [ ] No autoplay video or large images on the critical path.
- [ ] Works on feature phones via SMS/USSD where possible.

## 6. Public and authorities

- [ ] Schools, hospitals and municipalities have a one-page action card.
- [ ] Drills and tabletop exercises include accessibility scenarios.
- [ ] Feedback channel for people with disabilities and native Guaraní speakers.
- [ ] Public accessibility statement with contact and review date.

## 7. Testing protocol

1. Automated: Lighthouse (accessibility 100), axe DevTools, HTML validation.
2. Manual: keyboard-only, screen reader, 200% zoom, 320 px, reduced motion.
3. User testing: 5–8 people including a Guaraní speaker, a person with low vision and a
   person with low literacy.
4. Record findings and fixes in the issue tracker; re-test before each season.

## 8. Public statement

See `/accesibilidad/` on the public site for the user-facing declaration and feedback
channel. Keep it consistent with this checklist.

## 9. Current status

- Automated Lighthouse: 100 on `/`, `/estado/`, `/verificacion/`, `/impacto/`.
- Keyboard/focus: implemented in the static pages and the app; needs a manual audit.
- Guaraní: pilot only; native review pending.
- User testing: not yet done. This is a **gap for 95–100%**.
