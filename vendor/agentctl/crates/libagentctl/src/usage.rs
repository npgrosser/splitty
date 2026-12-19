//! Experimental model token usage read from native session records.
//!
//! This is library-only presentation data, outside the stable v1 wire
//! protocol. Records come from what an agent already writes, e.g. Claude's
//! transcript `message.usage` or Codex's rollout `token_count` events. No
//! prompt, reply or tool text is retained. Backends without native usage
//! evidence return `Unsupported`.
//!
//! Token classes are normalized so the four counters never overlap:
//! `input + cache_read + cache_write` is the prompt sent with a model call,
//! and `output` includes any reasoning tokens.
use agentctl_protocol::Cursor;
use serde::Serialize;

/// Token counts of one native model call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct UsageRecord {
    /// Stable record key within its session. A later record with the same key
    /// supersedes an earlier one (a native call can be written incrementally).
    pub id: String,
    /// UTC RFC 3339 time, when the native record has one.
    pub at: Option<String>,
    /// Native model identifier, if reported.
    pub model: Option<String>,
    /// Uncached prompt tokens.
    pub input: u64,
    /// Prompt tokens served from a native prompt cache.
    pub cache_read: u64,
    /// Prompt tokens written to a native prompt cache.
    pub cache_write: u64,
    /// Generated tokens, including reasoning.
    pub output: u64,
    /// Reasoning share of `output`, when the backend reports it separately.
    pub reasoning: Option<u64>,
    /// Model context window, when the backend reports it.
    pub context_window: Option<u64>,
}
impl UsageRecord {
    /// Construct a record with all counters at zero.
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            at: None,
            model: None,
            input: 0,
            cache_read: 0,
            cache_write: 0,
            output: 0,
            reasoning: None,
            context_window: None,
        }
    }
    /// Prompt size of this call: everything the model read as input.
    pub fn context(&self) -> u64 {
        self.input
            .saturating_add(self.cache_read)
            .saturating_add(self.cache_write)
    }
    /// All tokens processed by this call.
    pub fn total(&self) -> u64 {
        self.context().saturating_add(self.output)
    }
}

/// Usage records after an exclusive cursor, in native order.
#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct UsagePage {
    /// Records found in the scanned range.
    pub records: Vec<UsageRecord>,
    /// Position after the scanned range. Usage cursors are distinct from
    /// conversation read cursors and are rejected by `read`.
    pub cursor: Cursor,
    /// The scan stopped early; call again with `cursor` to continue.
    pub has_more: bool,
}
impl UsagePage {
    /// Construct a page.
    pub fn new(records: Vec<UsageRecord>, cursor: Cursor, has_more: bool) -> Self {
        Self {
            records,
            cursor,
            has_more,
        }
    }
}

#[cfg(all(unix, feature = "codex"))]
pub(crate) use scan::Scan;
#[cfg(all(unix, any(feature = "claude", feature = "codex")))]
pub(crate) use scan::{count, scan};

#[cfg(all(unix, any(feature = "claude", feature = "codex")))]
mod scan {
    use super::*;
    use crate::{Error, Result};
    use agentctl_protocol::Address;
    use serde::Deserialize;
    use serde_json::Value;
    use std::{
        fs::File,
        io::{BufRead, BufReader, Read, Seek, SeekFrom},
        os::unix::fs::MetadataExt,
        path::Path,
    };

    /// Bytes examined per call, so a huge transcript is read in bounded steps.
    const SCAN_LIMIT: u64 = 32 * 1024 * 1024;

    #[derive(Serialize, Deserialize)]
    struct Position {
        v: u8,
        // Distinguishes usage cursors from conversation cursors of the same file.
        usage: bool,
        session: Address,
        device: u64,
        inode: u64,
        offset: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
    }

    /// Mutable scan context passed to a backend's line parser.
    pub(crate) struct Scan {
        /// Most recent native model, carried across pages in the cursor.
        pub model: Option<String>,
    }

    /// Scan complete JSONL rows after `since`. Only rows containing one of
    /// `needles` are parsed, which skips large tool output cheaply.
    pub(crate) fn scan(
        path: &Path,
        session: &Address,
        since: Option<&Cursor>,
        backend: &str,
        needles: &[&[u8]],
        mut parse: impl FnMut(&Value, &mut Scan) -> Option<UsageRecord>,
    ) -> Result<UsagePage> {
        let mut file = File::open(path).map_err(|_| Error::unavailable(backend))?;
        let metadata = file.metadata().map_err(|_| Error::unavailable(backend))?;
        let length = metadata.len();
        let mut start = 0;
        let mut state = Scan { model: None };
        if let Some(cursor) = since {
            let p: Position = crate::backends::decode_cursor(cursor)?;
            if p.v != 2
                || !p.usage
                || &p.session != session
                || p.device != metadata.dev()
                || p.inode != metadata.ino()
                || p.offset > length
            {
                return Err(Error::cursor());
            }
            start = p.offset;
            state.model = p.model;
        }
        file.seek(SeekFrom::Start(start))
            .map_err(|_| Error::unavailable(backend))?;
        let mut reader = BufReader::new(file.take(length - start));
        let mut offset = start;
        let mut bytes = Vec::new();
        let mut records = Vec::new();
        let mut has_more = false;
        loop {
            if offset - start >= SCAN_LIMIT {
                has_more = offset < length;
                break;
            }
            bytes.clear();
            let read = reader
                .read_until(b'\n', &mut bytes)
                .map_err(|_| Error::unavailable(backend))?;
            // A row still being written is consumed on a later call.
            if read == 0 || bytes.last() != Some(&b'\n') {
                break;
            }
            offset += read as u64;
            if !needles.iter().any(|needle| contains(&bytes, needle)) {
                continue;
            }
            // Skip unparseable rows instead of failing the whole usage view.
            let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
                continue;
            };
            if let Some(record) = parse(&value, &mut state) {
                records.push(record);
            }
        }
        let cursor = crate::backends::encode_cursor(&Position {
            // Version 2 keeps conversation readers (which require 1) from
            // accepting this cursor.
            v: 2,
            usage: true,
            session: session.clone(),
            device: metadata.dev(),
            inode: metadata.ino(),
            offset,
            model: state.model,
        })?;
        Ok(UsagePage::new(records, cursor, has_more))
    }

    fn contains(haystack: &[u8], needle: &[u8]) -> bool {
        !needle.is_empty()
            && haystack.len() >= needle.len()
            && haystack.windows(needle.len()).any(|w| w == needle)
    }

    /// Read a nonnegative integer counter.
    pub(crate) fn count(value: &Value) -> u64 {
        value.as_u64().unwrap_or(0)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::io::Write;

        #[test]
        fn pages_complete_rows_and_rejects_foreign_cursors() {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("t.jsonl");
            let mut file = File::create(&path).unwrap();
            writeln!(file, r#"{{"n":1,"usage":true}}"#).unwrap();
            writeln!(file, r#"{{"n":2}}"#).unwrap();
            write!(file, r#"{{"n":3,"usage":tr"#).unwrap();
            let address: Address = "claude:abc".parse().unwrap();
            let parse = |v: &Value, _: &mut Scan| Some(UsageRecord::new(v["n"].to_string()));
            let page = scan(&path, &address, None, "claude", &[b"usage"], parse).unwrap();
            assert_eq!(page.records.len(), 1);
            assert!(!page.has_more);
            writeln!(file, "ue}}").unwrap();
            let next = scan(
                &path,
                &address,
                Some(&page.cursor),
                "claude",
                &[b"usage"],
                parse,
            )
            .unwrap();
            assert_eq!(next.records[0].id, "3");
            let other: Address = "claude:other".parse().unwrap();
            assert!(
                scan(
                    &path,
                    &other,
                    Some(&page.cursor),
                    "claude",
                    &[b"usage"],
                    parse
                )
                .is_err()
            );
        }
    }
}
