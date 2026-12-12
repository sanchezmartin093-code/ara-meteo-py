# Capability comparison — current DMH vs Ára Alert (experimental)

**Question:** what would this system let me do that the current one does not?

Short answer: it does not replace the DMH's broad, early, official warning. It fills the
**0–2 hour mesoscale gap** with a local, probabilistic, traceable alert — and it is
honest about what it cannot do.

> **Regional context:** this page compares Ára Alert with the DMH only. For the wider
> picture — SEN/SAT-SEN, health alerts, and the official systems of Argentina, Brazil,
> Chile, Colombia, Ecuador, Peru and Uruguay — see
> [`REGIONAL_LANDSCAPE.md`](REGIONAL_LANDSCAPE.md). The conclusion is the same:
> complement, never substitute.

## 1. Side-by-side

| Dimension | Current (DMH) | Ára Alert (proposed) | Delta |
|---|---|---|---|
| Authority | Official | Experimental, no legal mandate | **worse** |
| Lead, synoptic | 6–48 h | 6–18 h (environment layer) | similar |
| Lead, organised MCS | hours, areal | **60 min**, polygon | **better at the mesoscale** |
| Lead, wake low | not explicitly forecast | **30–45 min** if PWS/EMAs dense | **new** |
| Lead, isolated cell | not explicitly forecast | **20–30 min** | **new, limited** |
| Spatial unit | department / zone | 10 km cell / object polygon | **much finer** |
| Probability | no (deterministic text) | calibrated 0–1 | **new** |
| Update | hours | 10 min (satellite), 10 min (surface) | **faster** |
| Evidence trail | narrative | BT, GLM, pressure, wind, NWP | **traceable** |
| Verification | not public | pre-registered, published | **new** |
| Channels | press, CAP, social | web, email, Telegram | **narrower** |
| Cost | public budget | ~USD 0–5/month | **cheaper** |
| 24/7 | institutional | best-effort | **worse** |
| Rural coverage | national | organised systems only | **worse** |

## 2. What it would let you do

1. **Decide a school closure with 60 minutes of evidence** for an organised system,
   not a departmental warning issued the day before.
2. **Move vehicles and secure roofs with 30–60 minutes** of lead, with a polygon that
   says *where*.
3. **Pre-position ANDE crews** before the outage, not after.
4. **Say "no alert" with confidence** when the environment is favourable but no storm is
   organising — the current system has no way to express that.
5. **Show your work:** every alert carries the triggers (cloud-top cooling, GLM flash
   density, pressure fall, wind veer) and the sources. A grid-cell flash-rate change
   proxy exists as a research diagnostic; it is not yet a storm-cell lightning jump and
   does not trigger alerts.
6. **Verify and publish** POD/FAR/lead time; the current system has no public verification.
7. **Learn from every event** because the archive is yours.
8. **Cover the whole country read-only** at near-zero cost.

## 3. What it would not let you do

1. **60 minutes for isolated cells.** Physics says 20–30 minutes; promising more is a
   false claim.
2. **Official alerts.** Without a sponsor/DMH agreement, it is experimental.
3. **24/7 life-safety.** Free tiers and one person cannot guarantee it.
4. **Exact gust magnitude.** It gives a range (P50/P90) and a probability, not "120 km/h".
5. **See the low-level rear-inflow jet.** Without a local radar, the wake-low branch
   relies on surface pressure and satellite top.
6. **Rural coverage.** The network is urban/central; organised systems are visible
   everywhere, isolated cells are not.

## 4. The 8 December 2026 walkthrough

| Time (HOP) | What happened | What the current system did | What Ára Alert would have done |
|---|---|---|---|
| 7 Dec 15:10 | Special bulletin | 60–90 mm, gusts ~90 km/h, Asunción/Central | same, plus environment probability |
| 8 Dec 19:00 | MCS in Chaco moves north | areal warning | satellite + upstream radar: organisation detected, 2–6 h window |
| 20:00–21:00 | QNH 1010 → 1009, wind veers | no mesoscale update | PWS/EMA pressure network flags the wake-low precursor |
| 21:56 | 998 hPa, 070°, 74 km/h at SGAS | no 1-h nowcast | **wake-low alert 30–45 min before the peak**, polygon Asunción/Central |
| 22:00 | SGAS NIL for 12 h | station outage | PWS fill the gap; confidence drops if they fail |

It would **not** have predicted the exact 120 km/h or the 12-hour outage. It would have
said: *"Naranja/Rojo: viento 90–110 km/h, Asunción/Central, 21:10–22:10, confianza media;
asegurar techos, mover vehículos, preparar cuadrillas."* That is the difference between a
departmental warning and an actionable polygon.

## 5. The honest value proposition

The current system is **broad, early and official**. Ára Alert is **local, short and
probabilistic**. It does not replace the first; it fills the gap the first cannot cover:
the last two hours before impact.

If the shadow season does not show a measurable gain in lead time at a fixed FAR, the
project should not launch. That is the decision rule.

## 6. What "better" means here

Not "more hours of lead" — the DMH already gives days. It means:

- **more specific** (10 km vs department),
- **more frequent** (10 min vs hours),
- **more honest** (probability + evidence vs deterministic text),
- **verifiable** (published POD/FAR vs none),
- **actionable** (school closure, vehicles, crews at 60 min).

That is the only defensible claim.
