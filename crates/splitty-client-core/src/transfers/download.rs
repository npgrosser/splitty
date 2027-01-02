//! Files and folders of the other machine to a folder of this computer. They
//! appear there once all of them are complete.
use super::local::{self, Staging};
use super::{each, Link, Report, PART_BYTES};
use crate::document::{Browse, DOWNLOAD_BYTES};
use splitty_core::protocol::folders::Kind;
use splitty_core::protocol::tree::Tree;
use std::collections::HashMap;
use std::fs::File;
use std::io::{Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// An entry of a listing that is to be downloaded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wanted {
    pub directory: String,
    pub name: String,
    pub is_folder: bool,
    pub size: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Downloaded {
    /// Where each of the wanted entries is now.
    pub paths: Vec<PathBuf>,
    pub files: usize,
    /// What a folder holds and a download does not take.
    pub left_out: u64,
}

struct Fetch {
    from: Browse,
    into: PathBuf,
    size: u64,
}

pub async fn download(
    link: &Link,
    wanted: &[Wanted],
    into: &Path,
    report: &Report,
) -> Result<Downloaded, String> {
    let staging = Staging::new(into).map_err(|error| local::code(&error))?;
    let mut all = Downloaded::default();
    let mut files = Vec::new();
    // Where each of the wanted entries is until all are complete.
    let staged = Mutex::new(vec![PathBuf::new(); wanted.len()]);
    for (index, entry) in wanted.iter().enumerate() {
        // Each in a folder of its own: two from different places can have
        // the same name.
        let place = local::make_folder(staging.path(), &index.to_string())
            .map_err(|error| local::code(&error))?;
        let from = Browse {
            directory: entry.directory.clone(),
            name: Some(entry.name.clone()),
        };
        if !entry.is_folder {
            files.push((
                Some(index),
                Fetch {
                    from,
                    into: place,
                    size: entry.size,
                },
            ));
            continue;
        }
        let path = from.path().ok_or("invalid")?;
        let tree = link.tree(&path).await?;
        if tree.incomplete {
            return Err("incomplete".into());
        }
        all.left_out += tree.left_out;
        let folder =
            local::make_folder(&place, &entry.name).map_err(|error| local::code(&error))?;
        files.extend(
            folders(&path, &folder, &tree)?
                .into_iter()
                .map(|it| (None, it)),
        );
        staged.lock().expect("staged")[index] = folder;
    }
    if files.iter().any(|(_, file)| file.size > DOWNLOAD_BYTES) {
        return Err("too_large".into());
    }
    all.files = files.len();
    report.send_modify(|progress| {
        progress.files = files.len();
        progress.bytes = files.iter().map(|(_, file)| file.size).sum();
    });
    each(&files, |(index, file)| {
        let staged = &staged;
        async move {
            let name = file.from.name.as_deref().unwrap_or_default();
            let (path, mut local) =
                local::make_file(&file.into, name).map_err(|error| local::code(&error))?;
            fetch(link, file, &mut local, report).await?;
            report.send_modify(|progress| progress.files_done += 1);
            if let Some(index) = index {
                staged.lock().expect("staged")[*index] = path;
            }
            Ok(())
        }
    })
    .await?;
    for path in staged.into_inner().expect("staged") {
        let path = staging
            .publish(&path)
            .map_err(|error| local::code(&error))?;
        all.paths.push(path);
    }
    Ok(all)
}

/// Make the folders of a tree here, and say where each of its files goes.
fn folders(root: &str, folder: &Path, tree: &Tree) -> Result<Vec<Fetch>, String> {
    let mut made = HashMap::from([("", folder.to_owned())]);
    let mut files = Vec::new();
    for entry in &tree.entries {
        let (parent, name) = entry.path.rsplit_once('/').unwrap_or(("", &entry.path));
        let within = made.get(parent).ok_or("invalid")?;
        if entry.kind == Kind::Folder {
            let here = local::make_folder(within, name).map_err(|error| local::code(&error))?;
            made.insert(&entry.path, here);
        } else {
            files.push(Fetch {
                from: Tree::target(root, entry).ok_or("invalid")?,
                into: within.clone(),
                size: entry.size,
            });
        }
    }
    Ok(files)
}

/// Read a file, once more from its beginning where it changes meanwhile.
async fn fetch(link: &Link, file: &Fetch, local: &mut File, report: &Report) -> Result<(), String> {
    let mut done = 0;
    let first = read(link, file, local, &mut done, report).await;
    if first.as_ref().err().map(String::as_str) != Some("changed") {
        return first;
    }
    report.send_modify(|progress| progress.bytes_done -= done);
    local
        .set_len(0)
        .and_then(|()| local.seek(SeekFrom::Start(0)))
        .map_err(|error| local::code(&error))?;
    done = 0;
    read(link, file, local, &mut done, report).await
}

async fn read(
    link: &Link,
    file: &Fetch,
    local: &mut File,
    done: &mut u64,
    report: &Report,
) -> Result<(), String> {
    let mut at = 0;
    let mut known = None;
    loop {
        let (size, part) = link.part(&file.from, at, known.clone(), PART_BYTES).await?;
        if size as u64 > DOWNLOAD_BYTES {
            return Err("too_large".into());
        }
        known.get_or_insert_with(|| (size, part.version().to_owned()));
        let bytes = part.bytes();
        if bytes.is_empty() && at < size {
            return Err("invalid".into());
        }
        local
            .write_all(bytes)
            .map_err(|error| local::code(&error))?;
        at += bytes.len();
        *done += bytes.len() as u64;
        report.send_modify(|progress| progress.bytes_done += bytes.len() as u64);
        if at >= size {
            return Ok(());
        }
    }
}
