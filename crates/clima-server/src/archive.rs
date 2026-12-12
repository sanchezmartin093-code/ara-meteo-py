//! Immutable local archive backend for Ára Alert (JSONL index + raw snapshots).
//! Files are written atomically under `ARA_ARCHIVE_DIR` (default `datos/archive`)
//! ready to sync to Cloudflare R2 (`rclone sync` / `aws s3 sync`).

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchiveEntry {
    pub timestamp_utc: String,
    pub epoch_sec: u64,
    pub source: String,
    pub rel_path: String,
    pub bytes: usize,
    pub status: String,
    /// SHA-256 of the stored bytes. Absent in legacy entries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct SourceStats {
    pub entries: usize,
    pub bytes: u64,
    pub last_utc: Option<String>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct ArchiveStats {
    pub entries: usize,
    pub bytes: u64,
    pub last_utc: Option<String>,
    pub sources: BTreeMap<String, SourceStats>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct ArchiveVerification {
    pub checked: usize,
    pub missing_files: usize,
    pub size_mismatch: usize,
    pub hash_mismatch: usize,
    pub without_hash: usize,
    pub ok: bool,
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

        let mut file = File::create(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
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
            sha256: Some(sha256_hex(bytes)),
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
        f.sync_all()?;
        Ok(())
    }

    fn read_index(&self) -> std::io::Result<Vec<ArchiveEntry>> {
        let idx_path = self.root.join("archive_index.jsonl");
        let Ok(content) = fs::read_to_string(idx_path) else {
            return Ok(Vec::new());
        };
        Ok(content
            .lines()
            .filter_map(|line| serde_json::from_str::<ArchiveEntry>(line).ok())
            .collect())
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

    pub fn stats(&self) -> std::io::Result<ArchiveStats> {
        let entries = self.read_index()?;
        let mut stats = ArchiveStats::default();
        for entry in entries {
            stats.entries += 1;
            stats.bytes += entry.bytes as u64;
            match &stats.last_utc {
                Some(last) if entry.timestamp_utc.as_str() <= last.as_str() => {}
                _ => stats.last_utc = Some(entry.timestamp_utc.clone()),
            }
            let source = stats.sources.entry(entry.source).or_default();
            source.entries += 1;
            source.bytes += entry.bytes as u64;
            match &source.last_utc {
                Some(last) if entry.timestamp_utc.as_str() <= last.as_str() => {}
                _ => source.last_utc = Some(entry.timestamp_utc),
            }
        }
        Ok(stats)
    }

    pub fn verify(&self) -> std::io::Result<ArchiveVerification> {
        let entries = self.read_index()?;
        let mut out = ArchiveVerification::default();
        for entry in entries {
            out.checked += 1;
            let path = self.root.join(&entry.rel_path);
            let Ok(metadata) = fs::metadata(&path) else {
                out.missing_files += 1;
                continue;
            };
            if metadata.len() != entry.bytes as u64 {
                out.size_mismatch += 1;
            }
            match &entry.sha256 {
                Some(expected) => match fs::read(&path) {
                    Ok(bytes) if sha256_hex(&bytes) == expected.as_str() => {}
                    Ok(_) => out.hash_mismatch += 1,
                    Err(_) => out.missing_files += 1,
                },
                None => out.without_hash += 1,
            }
        }
        out.ok = out.missing_files == 0 && out.size_mismatch == 0 && out.hash_mismatch == 0;
        Ok(out)
    }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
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

    fn unique_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "ara_alert_archive_{tag}_{}_{nanos}",
            std::process::id()
        ))
    }

    #[test]
    fn test_archive_write_hash_and_stats() {
        let tmp = unique_dir("hash");
        let store = ArchiveStore::new(tmp.clone());
        let entry = store
            .write_snapshot("surface", "test.json", "dmh_emas", b"{\"ok\":true}", "ok")
            .unwrap();
        assert_eq!(entry.source, "dmh_emas");
        assert_eq!(entry.bytes, 11);
        assert_eq!(entry.sha256.as_deref().map(str::len), Some(64));

        let list = store.list_recent(5);
        assert_eq!(list.len(), 1);

        let stats = store.stats().unwrap();
        assert_eq!(stats.entries, 1);
        assert_eq!(stats.bytes, 11);
        assert!(stats.last_utc.is_some());

        let verification = store.verify().unwrap();
        assert!(verification.ok);
        assert_eq!(verification.checked, 1);
        assert_eq!(verification.hash_mismatch, 0);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_archive_detects_tampering() {
        let tmp = unique_dir("tamper");
        let store = ArchiveStore::new(tmp.clone());
        let entry = store
            .write_snapshot("surface", "test.json", "metar", b"original", "ok")
            .unwrap();
        fs::write(tmp.join(&entry.rel_path), b"tampered").unwrap();
        let verification = store.verify().unwrap();
        assert!(!verification.ok);
        assert!(verification.size_mismatch > 0 || verification.hash_mismatch > 0);
        let _ = fs::remove_dir_all(&tmp);
    }
}
