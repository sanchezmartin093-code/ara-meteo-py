# Security Policy

## Reporting a Vulnerability

If you discover a security vulnerability in **Ára Alert** (e.g., API abuse, XSS in the PWA, unauthorized data exposure, or alert spoofing), please **do not** open a public issue.

Instead, report it privately to the lead maintainer:
- **Email:** `sanchez.martin093@gmail.com`
- **Subject:** `[SECURITY] ara-meteo-py: <short description>`

Please include steps to reproduce and potential impact. We will acknowledge receipt within 72 hours and coordinate a fix before public disclosure.

## Scope Notes

- Citizen reports (`/api/reports`) and shadow alert preferences (`/api/alerts/subscribe`) are designed to avoid storing personal identifiers or exact GPS coordinates (aligned with Paraguay's Ley 7593/2025 principles).
- Official alert authority rests solely with DMH / DINAC; spoofed alert payloads are treated as high-priority security issues.
