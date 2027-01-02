//! Files and folders between this computer and the machine of a folder pane:
//! what is asked for, what is written here and under which names.
//!
//! Each job is a future that its caller runs and drops to cancel it. It shows
//! nothing, asks nothing and reports how far it is over a channel.
mod download;
mod link;
mod local;
mod promise;
mod upload;

pub use download::{download, Downloaded, Wanted};
pub use link::{inspect, Link};
pub use local::{chosen, local_name, Chosen, Item};
pub use promise::{Promise, Promised};
pub use upload::{look, upload, Decision, Taken, Uploaded};

use std::future::Future;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::watch;

/// The most bytes of one part.
const PART_BYTES: usize = 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    pub files: usize,
    pub files_done: usize,
    pub bytes: u64,
    pub bytes_done: u64,
}

impl Progress {
    /// From 0 to 100. Files count as well, since empty ones have no bytes.
    pub fn percent(&self) -> u8 {
        let part = |done: u64, all: u64| {
            if all == 0 {
                1.
            } else {
                done as f64 / all as f64
            }
        };
        let bytes = part(self.bytes_done, self.bytes);
        let files = part(self.files_done as u64, self.files as u64);
        (100. * bytes.min(1.) * 0.9 + 100. * files.min(1.) * 0.1) as u8
    }
}

/// Where a job says how far it is.
pub type Report = watch::Sender<Progress>;

/// Run `work` for each of `items`, three at a time. The first failure ends all.
/// The service reads four documents of a connection at once, and one is left
/// for what the window shows.
async fn each<'a, T, F>(items: &'a [T], work: impl Fn(&'a T) -> F) -> Result<(), String>
where
    F: Future<Output = Result<(), String>>,
{
    let next = AtomicUsize::new(0);
    let worker = || async {
        while let Some(item) = items.get(next.fetch_add(1, Ordering::Relaxed)) {
            work(item).await?;
        }
        Ok(())
    };
    tokio::try_join!(worker(), worker(), worker()).map(drop)
}

/// What a user is told where a job has ended.
pub fn reason(code: &str) -> &'static str {
    match code {
        "changed" => "A file changed during the transfer",
        "exists" => "Something else has this name",
        "incomplete" => "There are too many files for one transfer",
        "invalid" => "The name cannot be used there",
        "no_space" => "There is no room left",
        "not_a_file" => "It is neither a file nor a folder",
        "not_found" => "It is no longer there",
        "other_disk" => "The folder is on another file system",
        "read_only" => "Writing is not allowed there",
        "too_large" => "Files above 512 MiB are not transferred",
        "unreadable" => "It cannot be read",
        _ => "The connection was interrupted",
    }
}
