//! Immutable local archive backend for Ára Alert (JSONL index + raw snapshots).
//! Files are written atomically under `ARA_ARCHIVE_DIR` (default `datos/archive`)
//! ready to sync to Cloudflare R2 (`rclone sync` / `aws s3 sync`).

use serde::Serialize;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize)]
pub struct ArchiveEntry {
    pub timestamp_utc: String,
    pub epoch_sec: u64,
    pub source: String,
    pub rel_path: String,
    pub bytes: usize,
    pub status: String,
}

#[derive(Debug, Clone)]
pub struct ArchiveStore {
    pub root: PathBuf,
}

impl ArchiveStore {
    pub fn new(root: PathBuf) -> Self {
        let _ = fs::create_dir_all(root.join("surface"));
        let _ = fs::create_dir_all(root.join("snapshots"));
        Self { root }
    }

    pub fn from_env() -> Self {
        let dir = std::env::var("ARA_ARCHIVE_DIR").unwrap_or_else(|_| "datos/archive".into());
        Self::new(PathBuf::from(dir))
    }

    pub fn write_snapshot(
        &self,
        subdir: &str,
        filename: &str,
        source: &str,
        bytes: &[u8],
        status: &str,
    ) -> std::io::Result<ArchiveEntry> {
        let dir = self.root.join(subdir);
        fs::create_dir_all(&dir)?;
        let target = dir.join(filename);
        let tmp = dir.join(format!(".{filename}.tmp"));
        fs::write(&tmp, bytes)?;
        fs::rename(&tmp, &target)?;

        let epoch_sec = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let timestamp_utc = format_epoch_utc(epoch_sec);
        let rel_path = format!("{subdir}/{filename}");

        let entry = ArchiveEntry {
            timestamp_utc,
            epoch_sec,
            source: source.to_string(),
            rel_path,
            bytes: bytes.len(),
            status: status.to_string(),
        };

        self.append_index(&entry)?;
        Ok(entry)
    }

    fn append_index(&self, entry: &ArchiveEntry) -> std::io::Result<()> {
        let idx_path = self.root.join("archive_index.jsonl");
        let mut f = OpenOptions::new()
            .create(true)
            .append(true)
            .open(idx_path)?;
        let line = serde_json::to_string(entry).unwrap_or_default();
        writeln!(f, "{line}")?;
        Ok(())
    }

    pub fn list_recent(&self, limit: usize) -> Vec<serde_json::Value> {
        let idx_path = self.root.join("archive_index.jsonl");
        let Ok(content) = fs::read_to_string(idx_path) else {
            return Vec::new();
        };
        content
            .lines()
            .rev()
            .take(limit)
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .collect()
    }
}

/// Format UNIX epoch seconds as compact UTC ISO-8601 (`YYYY-MM-DDTHH:MM:SSZ`) without extra deps.
pub fn format_epoch_utc(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let h = rem / 3_600;
    let m = (rem % 3_600) / 60;
    let s = rem % 60;
    let (y, mo, d) = civil_from_days(days);
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{m:02}:{s:02}Z")
}

pub fn compact_utc_stamp(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let h = rem / 3_600;
    let m = (rem % 3_600) / 60;
    let s = rem % 60;
    let (y, mo, d) = civil_from_days(days);
    format!("{y:04}{mo:02}{d:02}_{h:02}{m:02}{s:02}Z")
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    (y + if m <= 2 { 1 } else { 0 }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_archive_write_and_list() {
        let tmp = std::env::temp_dir().join("ara_alert_archive_test");
        let _ = fs::remove_dir_all(&tmp);
        let store = ArchiveStore::new(tmp.clone());
        let entry = store
            .write_snapshot("surface", "test.json", "dmh_emas", b"{\"ok\":true}", "ok")
            .unwrap();
        assert_eq!(entry.source, "dmh_emas");
        assert_eq!(entry.bytes, 11);
        let list = store.list_recent(5);
        assert_eq!(list.len(), 1);
        let _ = fs::remove_dir_all(&tmp);
    }
}
