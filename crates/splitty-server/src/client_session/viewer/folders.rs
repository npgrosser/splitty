//! One bounded scan or an ordinary versioned file read, off the session loop.
use super::{chunk, read_file, Answer, Browse, Code, ConnectionBudget, Position};
use sha2::{Digest, Sha256};
use splitty_core::protocol::folders::{child, Entry, Kind, Listing, MAX_ENTRIES, MAX_NAMES};
use splitty_core::protocol::upload::is_unfinished;
use std::fs;

pub(super) fn read(
    root: &str,
    request: &Browse,
    at: &Position,
    budget: &ConnectionBudget,
) -> Answer {
    let Some(path) = request.path() else {
        return Answer::Failed(Code::Invalid);
    };
    if !super::viewer_path_is_valid(root) || !std::path::Path::new(root).is_dir() {
        return Answer::Failed(Code::NotAFile);
    }
    if request.name.is_some() {
        return read_file(at, &path, budget);
    }
    if at.offset != 0 {
        return Answer::Failed(Code::Invalid);
    }
    let Ok(_scan) = budget.reserve(2 * 1024 * 1024, false) else {
        return Answer::Failed(Code::Busy);
    };
    let bytes = match list(&path)
        .and_then(|list| serde_json::to_vec(&list).map_err(|_| Code::Unreadable))
    {
        Ok(bytes) if bytes.len() <= 1024 * 1024 => bytes,
        Ok(_) => return Answer::Failed(Code::TooLarge),
        Err(code) => return Answer::Failed(code),
    };
    let version = format!("l-{}", hex::encode(Sha256::digest(&bytes)));
    chunk(at, bytes.len() as u64, version, budget, |_, _| Ok(bytes))
}

/// The home of the user here, named as the working directory of a shell in it.
fn home() -> Option<String> {
    let home = dirs::home_dir()?;
    let home = home.canonicalize().unwrap_or(home);
    let home = home.into_os_string().into_string().ok()?;
    super::viewer_path_is_valid(&home).then_some(home)
}

fn list(path: &str) -> Result<Listing, Code> {
    let mut list = Listing {
        home: home(),
        ..Listing::default()
    };
    let mut remaining = MAX_NAMES;
    let entries = fs::read_dir(path).map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => Code::NotFound,
        std::io::ErrorKind::NotADirectory => Code::NotAFile,
        _ => Code::Unreadable,
    })?;
    for (index, item) in entries.enumerate() {
        if index == MAX_ENTRIES {
            list.incomplete = true;
            break;
        }
        let Ok(item) = item else {
            list.incomplete = true;
            continue;
        };
        let Ok(name) = item.file_name().into_string() else {
            list.incomplete = true;
            continue;
        };
        if is_unfinished(&name) {
            continue;
        }
        if name.len() > remaining || child(path, &name).is_none() {
            list.incomplete = true;
            continue;
        }
        remaining -= name.len();
        let link = item.file_type().is_ok_and(|t| t.is_symlink());
        let meta = if link {
            fs::metadata(item.path())
        } else {
            item.metadata()
        };
        let (kind, size) = match meta {
            Ok(m) if m.is_dir() => (Kind::Folder, 0),
            Ok(m) if m.is_file() => (Kind::File, m.len()),
            _ => (Kind::Other, 0),
        };
        list.entries.push(Entry {
            name,
            kind,
            size,
            link,
        });
    }
    list.entries
        .sort_by_cached_key(|e| (e.kind, e.name.to_lowercase(), e.name.clone()));
    Ok(list)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_has_an_entry_limit_and_reports_truncation() {
        let dir = tempfile::tempdir().unwrap();
        for index in 0..=MAX_ENTRIES {
            fs::write(dir.path().join(index.to_string()), []).unwrap();
        }
        let path = dir.path().to_str().unwrap();
        let listing = list(path).ok().unwrap();
        assert!(listing.incomplete);
        assert!(listing.valid_for(path));
        assert_eq!(listing.entries.len(), MAX_ENTRIES);
    }
}
