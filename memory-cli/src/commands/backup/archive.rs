//! Archive envelope, encoders and decoders for `memory-cli backup`.
//!
//! An archive is an envelope plus typed records:
//!
//! ```json
//! {"version":1,"backup_id":"…","created_at":"…","format":"json",
//!  "compressed":false,"episode_count":1,"pattern_count":1,
//!  "episodes":[…],"patterns":[…]}
//! ```
//!
//! Legacy archives (`{"episodes":[…]}` with no envelope) stay readable: they
//! carry no identity or counts, so callers report what the file actually
//! holds rather than inventing metadata.
//!
//! Only formats this module can decode are offered by the CLI. `jsonl` writes
//! the envelope as its first line and one `{"episode":…}` / `{"pattern":…}`
//! record per following line, so a reader can stream it and still resolve the
//! archive identity.

use std::io::Write;

use anyhow::{Context, bail};
use chrono::{DateTime, Utc};
use do_memory_core::{Episode, Pattern};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::types::BackupFormat;

/// Envelope version written by this build.
pub const ARCHIVE_VERSION: u32 = 1;

/// Metadata every archive written by this build carries.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchiveHeader {
    pub version: u32,
    pub backup_id: Uuid,
    pub created_at: DateTime<Utc>,
    pub format: String,
    pub compressed: bool,
    pub episode_count: usize,
    pub pattern_count: usize,
}

/// A decoded archive: optional envelope plus the records it holds.
#[derive(Debug, Clone)]
pub struct Archive {
    pub header: Option<ArchiveHeader>,
    pub episodes: Vec<Episode>,
    pub patterns: Vec<Pattern>,
}

impl Archive {
    /// Build an archive with a fresh envelope.
    #[must_use]
    pub fn new(
        backup_id: Uuid,
        format: BackupFormat,
        compressed: bool,
        episodes: Vec<Episode>,
        patterns: Vec<Pattern>,
    ) -> Self {
        let header = ArchiveHeader {
            version: ARCHIVE_VERSION,
            backup_id,
            created_at: Utc::now(),
            format: format.label().to_string(),
            compressed,
            episode_count: episodes.len(),
            pattern_count: patterns.len(),
        };
        Self {
            header: Some(header),
            episodes,
            patterns,
        }
    }

    /// Identity the archive claims, if it carries an envelope.
    #[must_use]
    pub fn backup_id(&self) -> Option<Uuid> {
        self.header.as_ref().map(|header| header.backup_id)
    }

    /// Encode the archive in `format`, optionally gzip-compressed.
    pub fn encode(&self, format: BackupFormat, compressed: bool) -> anyhow::Result<Vec<u8>> {
        let payload = match format {
            BackupFormat::Json => self.encode_json()?,
            BackupFormat::Jsonl => self.encode_jsonl()?,
        };
        if compressed {
            gzip(&payload)
        } else {
            Ok(payload)
        }
    }

    fn header_json(&self) -> serde_json::Value {
        match &self.header {
            Some(header) => serde_json::json!({
                "version": header.version,
                "backup_id": header.backup_id,
                "created_at": header.created_at,
                "format": header.format,
                "compressed": header.compressed,
                "episode_count": header.episode_count,
                "pattern_count": header.pattern_count,
            }),
            None => serde_json::json!({}),
        }
    }

    fn encode_json(&self) -> anyhow::Result<Vec<u8>> {
        let mut envelope = self.header_json();
        let object = envelope
            .as_object_mut()
            .expect("header is always a JSON object");
        object.insert(
            "episodes".to_string(),
            serde_json::to_value(&self.episodes).context("serialize episodes")?,
        );
        object.insert(
            "patterns".to_string(),
            serde_json::to_value(&self.patterns).context("serialize patterns")?,
        );
        Ok(serde_json::to_vec_pretty(&envelope)?)
    }

    fn encode_jsonl(&self) -> anyhow::Result<Vec<u8>> {
        let mut out = Vec::new();
        serde_json::to_writer(&mut out, &self.header_json())?;
        out.push(b'\n');
        for episode in &self.episodes {
            serde_json::to_writer(&mut out, &serde_json::json!({ "episode": episode }))?;
            out.push(b'\n');
        }
        for pattern in &self.patterns {
            serde_json::to_writer(&mut out, &serde_json::json!({ "pattern": pattern }))?;
            out.push(b'\n');
        }
        Ok(out)
    }

    /// Summary used by `verify` and `restore` after decoding.
    #[must_use]
    pub fn validate(&self) -> Vec<String> {
        let mut issues = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for episode in &self.episodes {
            if !seen.insert(episode.episode_id) {
                issues.push(format!(
                    "episode {} appears more than once",
                    episode.episode_id
                ));
            }
        }
        let mut seen_patterns = std::collections::HashSet::new();
        for pattern in &self.patterns {
            if !seen_patterns.insert(pattern.id()) {
                issues.push(format!("pattern {} appears more than once", pattern.id()));
            }
        }
        if let Some(header) = &self.header {
            if header.version != ARCHIVE_VERSION {
                issues.push(format!(
                    "archive version {} is not supported (expected {ARCHIVE_VERSION})",
                    header.version
                ));
            }
            if header.episode_count != self.episodes.len() {
                issues.push(format!(
                    "envelope advertises {} episodes but the archive holds {}",
                    header.episode_count,
                    self.episodes.len()
                ));
            }
            if header.pattern_count != self.patterns.len() {
                issues.push(format!(
                    "envelope advertises {} patterns but the archive holds {}",
                    header.pattern_count,
                    self.patterns.len()
                ));
            }
        }
        issues
    }
}

/// Decode an archive written by this build or by an earlier release.
///
/// Gzip is detected from the payload magic, so a `.json.gz` file decodes even
/// when it is handed over without the extension.
pub fn decode(bytes: &[u8]) -> anyhow::Result<Archive> {
    let payload = if bytes.starts_with(&[0x1f, 0x8b]) {
        gunzip(bytes)?
    } else {
        bytes.to_vec()
    };

    if let Ok(value) = serde_json::from_slice::<serde_json::Value>(&payload) {
        return from_value(value);
    }

    // Line-delimited: an envelope line followed by typed records.
    let text = std::str::from_utf8(&payload).context("archive is not valid UTF-8")?;
    let mut header = None;
    let mut episodes = Vec::new();
    let mut patterns = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let value: serde_json::Value = serde_json::from_str(line)
            .with_context(|| format!("line {} is not valid JSON", index + 1))?;
        if index == 0 && value.get("episode").is_none() && value.get("pattern").is_none() {
            header = parse_header(&value)?;
            continue;
        }
        push_record(&value, &mut episodes, &mut patterns)
            .with_context(|| format!("line {}", index + 1))?;
    }
    Ok(Archive {
        header,
        episodes,
        patterns,
    })
}

fn from_value(value: serde_json::Value) -> anyhow::Result<Archive> {
    let header = parse_header(&value)?;
    let raw_episodes = value
        .get("episodes")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| anyhow::anyhow!("archive has no `episodes` array"))?;
    let mut episodes = Vec::with_capacity(raw_episodes.len());
    for (index, raw) in raw_episodes.iter().enumerate() {
        episodes.push(
            serde_json::from_value::<Episode>(raw.clone()).with_context(|| {
                format!("archive contains an invalid episode record: record {index}")
            })?,
        );
    }
    let mut patterns = Vec::new();
    if let Some(raw_patterns) = value.get("patterns").and_then(serde_json::Value::as_array) {
        for (index, raw) in raw_patterns.iter().enumerate() {
            patterns.push(
                serde_json::from_value::<Pattern>(raw.clone()).with_context(|| {
                    format!("archive contains an invalid pattern record: record {index}")
                })?,
            );
        }
    }
    Ok(Archive {
        header,
        episodes,
        patterns,
    })
}

fn parse_header(value: &serde_json::Value) -> anyhow::Result<Option<ArchiveHeader>> {
    let Some(object) = value.as_object() else {
        bail!("archive is not a JSON object");
    };
    if !object.contains_key("backup_id") && !object.contains_key("version") {
        return Ok(None);
    }
    let header: ArchiveHeader = serde_json::from_value(value.clone())
        .context("archive envelope is malformed (backup_id, created_at, counts)")?;
    Ok(Some(header))
}

fn push_record(
    value: &serde_json::Value,
    episodes: &mut Vec<Episode>,
    patterns: &mut Vec<Pattern>,
) -> anyhow::Result<()> {
    if let Some(raw) = value.get("episode") {
        episodes.push(serde_json::from_value(raw.clone()).context("invalid episode record")?);
        return Ok(());
    }
    if let Some(raw) = value.get("pattern") {
        patterns.push(serde_json::from_value(raw.clone()).context("invalid pattern record")?);
        return Ok(());
    }
    bail!("record is neither an episode nor a pattern")
}

fn gzip(payload: &[u8]) -> anyhow::Result<Vec<u8>> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(payload).context("gzip payload")?;
    encoder.finish().context("finish gzip payload")
}

fn gunzip(payload: &[u8]) -> anyhow::Result<Vec<u8>> {
    use std::io::Read;
    let mut decoder = flate2::read::GzDecoder::new(payload);
    let mut out = Vec::new();
    decoder
        .read_to_end(&mut out)
        .context("archive is gzip-compressed but cannot be inflated")?;
    Ok(out)
}
