//! Files and folders of this computer into a folder of the other machine.
//! Nothing there is replaced but the versions that the user was asked about.
use super::link::inspect;
use super::{each, local, Chosen, Item, Link, Report, PART_BYTES};
use crate::document::{Browse, FolderAnswer, FolderAsk, UploadHead, UploadPart, DOWNLOAD_BYTES};
use splitty_core::protocol::entries::{split, Action};
use splitty_core::protocol::folders::{child, file_version, Kind};
use splitty_core::protocol::rename::numbered;
use splitty_core::protocol::upload::Exact;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read as _;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

/// The files of an upload that are there already, by their path below the
/// destination.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Taken {
    /// With the version that can be replaced; without one something else has
    /// the name.
    pub files: HashMap<String, Option<String>>,
}

/// What happens with the files that are there already.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Replace,
    /// What was chosen and has one of them gets a name of its own, a folder as
    /// a whole.
    KeepBoth,
    Skip,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Uploaded {
    pub files: usize,
    /// What was chosen, by the names that it has got in the folder.
    pub names: Vec<String>,
    /// Left out as the user has decided.
    pub skipped: usize,
    /// What has not arrived, and why.
    pub failed: Vec<(String, String)>,
}

/// A failure of one entry leaves the others alone. Any other ends the upload.
fn is_of_one(code: &str) -> bool {
    matches!(
        code,
        "changed"
            | "exists"
            | "invalid"
            | "not_a_file"
            | "not_found"
            | "read_only"
            | "too_large"
            | "unreadable"
    )
}

/// Find out which files are in `directory` already.
pub async fn look(link: &Link, directory: &str, chosen: &Chosen) -> Result<Taken, String> {
    let taken = Mutex::new(Taken::default());
    let roots: Vec<_> = chosen
        .items
        .iter()
        .filter(|item| item.below.is_empty())
        .collect();
    each(&roots, |item| {
        let taken = &taken;
        async move {
            let found = match item.is_folder {
                true => below(link, directory, item, chosen).await?,
                false => of_file(link, directory, item).await?,
            };
            taken.lock().expect("taken").files.extend(found);
            Ok(())
        }
    })
    .await?;
    Ok(taken.into_inner().expect("taken"))
}

type Found = Vec<(String, Option<String>)>;

async fn of_file(link: &Link, directory: &str, item: &Item) -> Result<Found, String> {
    let file = Browse {
        directory: directory.into(),
        name: Some(item.root.clone()),
    };
    match inspect(link, &file).await {
        Ok(None) => Ok(Vec::new()),
        Ok(Some(version)) => Ok(vec![(item.root.clone(), Some(version))]),
        Err(code) if is_of_one(&code) => Ok(vec![(item.root.clone(), None)]),
        Err(code) => Err(code),
    }
}

async fn below(
    link: &Link,
    directory: &str,
    root: &Item,
    chosen: &Chosen,
) -> Result<Found, String> {
    let path = child(directory, &root.root).ok_or("invalid")?;
    let tree = match link.tree(&path).await {
        Ok(tree) => tree,
        Err(code) if code == "not_found" => return Ok(Vec::new()),
        // A file has the name of the folder.
        Err(code) if is_of_one(&code) => return Ok(vec![(root.root.clone(), None)]),
        Err(code) => return Err(code),
    };
    let there: HashMap<_, _> = tree
        .entries
        .iter()
        .map(|it| (it.path.as_str(), it))
        .collect();
    let items = chosen.items.iter().filter(|item| item.of == root.of);
    let found = items.filter_map(|item| {
        let entry = there.get(item.below.as_str())?;
        let is_folder = entry.kind == Kind::Folder;
        match item.is_folder {
            true if is_folder => None,
            true => Some((item.path(), None)),
            false => Some((item.path(), entry.version.clone().filter(|_| !is_folder))),
        }
    });
    Ok(found.collect())
}

/// Upload everything into `directory`. `taken` is what the user was asked
/// about; what is taken beyond that fails.
pub async fn upload(
    link: &Link,
    directory: &str,
    chosen: &Chosen,
    taken: &Taken,
    decision: Decision,
    report: &Report,
) -> Result<Uploaded, String> {
    let is_taken = |item: &Item| taken.files.contains_key(&item.path());
    let conflicts: HashSet<usize> = chosen
        .items
        .iter()
        .filter(|item| decision == Decision::KeepBoth && is_taken(item))
        .map(|item| item.of)
        .collect();
    let all = Mutex::new(Uploaded::default());
    let fail = |path: String, code: String| {
        all.lock().expect("uploaded").failed.push((path, code));
    };
    let arrived = |item: &Item, path: &str| {
        if let Some((_, name)) = split(path).filter(|_| item.below.is_empty()) {
            all.lock().expect("uploaded").names.push(name.to_owned());
        }
    };
    let skips = |item: &Item| decision == Decision::Skip && is_taken(item);
    let files: Vec<_> = chosen.items.iter().filter(|item| !item.is_folder).collect();
    report.send_modify(|progress| {
        progress.files = files.len();
        progress.bytes = chosen.size();
    });

    // The folders first, one level after the other.
    let made = Mutex::new(Made::new());
    let mut folders: Vec<_> = chosen.items.iter().filter(|item| item.is_folder).collect();
    let depth = |item: &&Item| item.path().split('/').count();
    folders.sort_by_cached_key(|item| (depth(item), item.path()));
    for level in folders.chunk_by(|one, other| depth(one) == depth(other)) {
        each(level, |item| {
            let (made, fail, arrived) = (&made, &fail, &arrived);
            let is_new = item.below.is_empty() && conflicts.contains(&item.of);
            async move {
                let Some(within) = place(directory, item, made) else {
                    return Ok(());
                };
                match make_folder(link, &within, item, is_new).await {
                    Ok(path) => {
                        arrived(item, &path);
                        let of = (item.of, item.below.clone());
                        made.lock().expect("made").insert(of, path);
                    }
                    Err(code) if is_of_one(&code) => fail(item.path(), code),
                    Err(code) => return Err(code),
                }
                Ok(())
            }
        })
        .await?;
    }

    each(&files, |item| {
        let (made, fail, arrived, all) = (&made, &fail, &arrived, &all);
        let exact = Exact {
            mode: item.mode,
            number: item.below.is_empty() && conflicts.contains(&item.of),
            replaces: match decision {
                Decision::Replace => taken.files.get(&item.path()).cloned().flatten(),
                _ => None,
            },
        };
        let is_skipped = skips(item);
        async move {
            let mut done = 0;
            let sent = match place(directory, item, made) {
                _ if is_skipped => Ok(None),
                None => Err("not_found".to_owned()),
                Some(within) => {
                    let sent = send(link, &within, item, exact, &mut done, report);
                    sent.await.map(Some)
                }
            };
            match sent {
                Ok(Some(path)) => {
                    arrived(item, &path);
                    all.lock().expect("uploaded").files += 1;
                }
                Ok(None) => all.lock().expect("uploaded").skipped += 1,
                Err(code) if is_of_one(&code) => fail(item.path(), code),
                Err(code) => return Err(code),
            }
            // Nothing more comes of a file that is left out.
            report.send_modify(|progress| {
                progress.files_done += 1;
                progress.bytes_done += item.size.saturating_sub(done);
            });
            Ok(())
        }
    })
    .await?;
    let mut all = all.into_inner().expect("uploaded");
    all.failed.sort();
    all.names.sort();
    // Two folders of one name become one where nothing is in the way.
    all.names.dedup();
    Ok(all)
}

/// The folders there, by what was chosen and the path below that.
type Made = HashMap<(usize, String), String>;

/// The folder that `item` goes into, unless that could not be made.
fn place(directory: &str, item: &Item, made: &Mutex<Made>) -> Option<String> {
    if item.below.is_empty() {
        return Some(directory.to_owned());
    }
    let parent = item.below.rsplit_once('/').map_or("", |(parent, _)| parent);
    let parent = (item.of, parent.to_owned());
    made.lock().expect("made").get(&parent).cloned()
}

fn name(item: &Item) -> String {
    let path = item.path();
    path.rsplit('/').next().unwrap_or_default().to_owned()
}

/// Make the folder of `item`, or find it there. A new one has no other's name.
async fn make_folder(
    link: &Link,
    within: &str,
    item: &Item,
    is_new: bool,
) -> Result<String, String> {
    let wanted = name(item);
    for number in 2..1000 {
        let name = match is_new {
            true => numbered(&wanted, number, true),
            false => wanted.clone(),
        };
        let outcome = link
            .arrange(Action::CreateFolder {
                directory: within.to_owned(),
                name,
                existing: !is_new,
            })
            .await?;
        match (outcome.done.first(), outcome.failed.first()) {
            (Some(step), _) => return Ok(step.to.clone()),
            (_, Some(refused)) if is_new && refused.code == "exists" => {}
            (_, Some(refused)) => return Err(refused.code.clone()),
            _ => return Err("invalid".into()),
        }
    }
    Err("exists".into())
}

/// An upload that has begun. The other side forgets it unless it is complete.
struct Begun<'a> {
    link: &'a Link,
    id: Uuid,
    is_open: bool,
}

impl Drop for Begun<'_> {
    fn drop(&mut self) {
        if self.is_open {
            self.link.tell(FolderAsk::CancelUpload(self.id));
        }
    }
}

/// Send a file, and return its path there.
async fn send(
    link: &Link,
    within: &str,
    item: &Item,
    exact: Exact,
    done: &mut u64,
    report: &Report,
) -> Result<String, String> {
    // Opening something else could wait for ever.
    let is_file = std::fs::metadata(&item.from).map(|it| it.is_file());
    if !is_file.map_err(|error| local::code(&error))? {
        return Err("not_a_file".into());
    }
    let mut file = File::open(&item.from).map_err(|error| local::code(&error))?;
    let first = file.metadata().map_err(|error| local::code(&error))?;
    let size = first.len();
    if size > DOWNLOAD_BYTES {
        return Err("too_large".into());
    }
    let mut upload = Begun {
        link,
        id: Uuid::new_v4(),
        is_open: false,
    };
    let mut offset = 0;
    let mut head = Some(Arc::new(UploadHead {
        directory: within.to_owned(),
        name: name(item),
        size,
        exact,
    }));
    loop {
        let length = (size - offset).min(PART_BYTES as u64);
        let mut bytes = vec![0; usize::try_from(length).unwrap_or(PART_BYTES)];
        file.read_exact(&mut bytes).map_err(|_| "changed")?;
        if offset + length == size {
            // The parts of two versions would be a file that there never was.
            let now = file.metadata().map_err(|error| local::code(&error))?;
            if file_version(&now) != file_version(&first) {
                return Err("changed".into());
            }
        }
        let part = UploadPart {
            id: upload.id,
            offset,
            bytes: bytes.into(),
            head: head.take(),
        };
        upload.is_open = true;
        let answer = link.ask(FolderAsk::Upload(part)).await;
        offset += length;
        if answer.is_ok() {
            *done = offset;
            report.send_modify(|progress| progress.bytes_done += length);
        }
        match answer {
            Ok(FolderAnswer::Stored(path)) if offset == size => {
                upload.is_open = false;
                return Ok(path);
            }
            Ok(FolderAnswer::Received(received)) if received == offset && offset < size => {}
            Ok(_) => return Err("invalid".into()),
            Err(code) => {
                // A refusal has ended it there as well.
                upload.is_open = !is_of_one(&code);
                return Err(code);
            }
        }
    }
}
