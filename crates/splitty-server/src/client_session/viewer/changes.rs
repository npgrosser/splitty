//! What a pane's file, or the files below its folder, changed since the last
//! commit or since the branch began, off the session loop.
use super::{
    chunk, file_version, Answer, Browse, Code, ConnectionBudget, Lease, Position, MAX_FILE_BYTES,
};
use crate::git;
use serde::Serialize;
use sha2::{Digest, Sha256};
use splitty_core::protocol::changes::{FileChange, Fork, Request, Status};
use std::path::Path;

/// Git's output, held while it runs. That can take seconds, so the rest of the
/// connection keeps nearly all of its budget. The JSON is charged by its size.
const OUTPUT: usize = git::OUTPUT_BYTES as usize;
/// The names of the branches beside the entries of a folder.
const NAMES: usize = 2048;

pub(super) fn read(
    root: &str,
    browse: Option<&Browse>,
    request: &Request,
    at: &Position,
    budget: &ConnectionBudget,
) -> Answer {
    let is_folder = std::path::Path::new(root).is_dir();
    let path = match browse {
        Some(browse) if is_folder => browse.path(),
        Some(_) => return Answer::Failed(Code::NotAFile),
        None => Some(root.to_owned()).filter(|path| super::viewer_path_is_valid(path)),
    };
    let Some(path) = path.filter(|_| request.since.as_ref().is_none_or(Fork::is_valid)) else {
        return Answer::Failed(Code::Invalid);
    };
    let Ok(_output) = budget.reserve(OUTPUT, false) else {
        return Answer::Failed(Code::Busy);
    };
    let result = if browse.is_some_and(|browse| browse.name.is_none()) {
        if request.document_version.is_some() {
            return Answer::Failed(Code::Invalid);
        }
        let changes = git::folder_changes(&path, request.since.as_ref());
        changes.map_err(Code::from).and_then(|changes| {
            let text: usize = changes.entries.iter().map(|e| e.path.len() + 64).sum();
            let (bytes, lease) = json(&changes, text + NAMES, budget)?;
            Ok(Some((format!("g-{}", digest(&bytes)), bytes, lease)))
        })
    } else {
        file(&path, request, at, budget)
    };
    match result {
        Ok(None) => Answer::Unchanged {
            version: at.if_version.clone().unwrap_or_default(),
        },
        Ok(Some((version, bytes, _lease))) => {
            let size = bytes.len() as u64;
            chunk(at, size, version, budget, |offset, len| {
                let start = usize::try_from(offset).map_err(|_| Code::Invalid)?;
                let len = usize::try_from(len).map_err(|_| Code::Invalid)?;
                Ok(bytes[start..start + len].to_vec())
            })
        }
        Err(code) => Answer::Failed(code),
    }
}

type Found = (String, Vec<u8>, Lease);

/// The version is `g-<stamp>-<digest>`. Its stamp tells without running Git
/// that nothing changed; then there is no answer.
fn file(
    path: &str,
    request: &Request,
    at: &Position,
    budget: &ConnectionBudget,
) -> Result<Option<Found>, Code> {
    let path = git::real_path(Path::new(path))?;
    let version = || match std::fs::metadata(&path) {
        Ok(meta) if meta.is_file() => Ok(Some(file_version(&meta))),
        Ok(_) => Err(Code::NotAFile),
        Err(error) if git::is_absent(&error) => Ok(None),
        Err(_) => Err(Code::Unreadable),
    };
    let before = version()?;
    if request.document_version.is_some() && request.document_version != before {
        return Err(Code::Changed);
    }
    let known = at.if_version.as_deref().filter(|_| at.offset == 0);
    let stamp = known
        .and_then(|version| version.strip_prefix("g-"))
        .and_then(|version| version.split_once('-'))
        .map(|(stamp, _)| stamp);
    let Some((stamp, change)) = git::file_change(&path, request.since.as_ref(), stamp)? else {
        return Ok(None);
    };
    if version()? != before {
        return Err(Code::Changed);
    }
    if before.is_none() && change.status == Status::Unchanged {
        return Err(Code::NotFound);
    }
    let text = change.patch.as_ref().map_or(0, String::len);
    let (mut bytes, mut lease) = json(&change, text, budget)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        // Control characters take six bytes each.
        let without = FileChange {
            patch: None,
            ..change
        };
        (bytes, lease) = json(&without, 0, budget)?;
    }
    let version = format!("g-{stamp}-{}", digest(&bytes));
    Ok(Some((version, bytes, lease)))
}

/// The JSON of `value`, whose text has this many bytes.
fn json(
    value: &impl Serialize,
    text: usize,
    budget: &ConnectionBudget,
) -> Result<(Vec<u8>, Lease), Code> {
    let lease = budget
        .reserve(2 * text + 1024, false)
        .map_err(|_| Code::Busy)?;
    let bytes = serde_json::to_vec(value).map_err(|_| Code::Unreadable)?;
    Ok((bytes, lease))
}

fn digest(bytes: &[u8]) -> String {
    hex::encode(&Sha256::digest(bytes)[..16])
}
