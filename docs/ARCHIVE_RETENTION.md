# Archive retention policy

**Scope:** derived snapshots and surface files under `datos/archive/`. Raw upstream
data (`datos/raw/`) is immutable and is never deleted by this policy.

## Policy

| Data | Retention | Action |
|---|---|---|
| `datos/raw/` | permanent | never delete; hash-verified |
| `snapshots/` (clima_server) | 365 days | cold storage, then delete |
| `surface/` (METAR, EMAs) | 365 days | cold storage, then delete |
| `web_push_shadow/` | 180 days | privacy retention; explicit approval |
| `citizen_eswd/` | 2 seasons | aggregate/anonymise, then delete |
| `archive_index.jsonl.bak-*` | 90 days | delete after verification |

## Tool

```bash
make archive-retention                 # dry run (default 365 days)
python3 scripts/archive_retention.py --days 180
python3 scripts/archive_retention.py --delete   # backs up the index first
```

- The tool only plans/applies retention for derived sources.
- `--delete` copies the index to `archive_index.jsonl.bak-<timestamp>` before deleting.
- `--all-sources` is required to touch `web_push_shadow` or `citizen_eswd`; those need
  the privacy review.
- After applying, run `make data-check` and `cargo test -p clima-server` (archive verify).

## Governance

- Retention changes are recorded in the audit log with date, approver and reason.
- Legal/privacy review before deleting any subscriber-related data.
- Cold storage must preserve the SHA-256 so the archive remains auditable.
- The public status page reports archive entries; a retention run should be noted there.
