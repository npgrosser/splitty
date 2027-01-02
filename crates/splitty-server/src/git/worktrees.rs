//! The worktrees of a repository, as its files list them. Git is run on private
//! metadata and would name only that one.
use super::repository::{branch_of, small_file, Layout};
use splitty_core::mux::diff::branch_name_is_valid;
use splitty_core::mux::viewer_path_is_valid;
use splitty_core::protocol::checkout::{Worktree, MAX_CHOICES};
use std::path::Path;

/// The worktrees of the repository apart from this one, the main one first.
pub(super) fn others(layout: &Layout) -> Vec<Worktree> {
    let mut found = Vec::new();
    // A bare repository has no index.
    if layout.is_linked() && layout.common.join("index").exists() {
        let root = layout.common.canonicalize().ok();
        let root = root.as_deref().filter(|path| path.ends_with(".git"));
        found.extend((root.and_then(Path::parent)).and_then(|root| worktree(root, &layout.common)));
    }
    let linked = std::fs::read_dir(layout.common.join("worktrees"));
    let linked = linked.into_iter().flatten().flatten();
    let mut linked: Vec<_> = linked
        .take(MAX_CHOICES)
        .filter_map(|entry| {
            let git = entry.path();
            // Git can write the path relative to this folder.
            let dot = git.join(small_file(&git.join("gitdir")).ok()?.trim_end());
            worktree(dot.parent()?, &git)
        })
        .collect();
    linked.sort_by(|one, other| one.path.cmp(&other.path));
    found.append(&mut linked);
    found.retain(|worktree| Path::new(&worktree.path) != layout.root);
    found.truncate(MAX_CHOICES);
    found
}

/// The worktree at `root`, whose files are in `git`, if it is still there and no
/// other repository in its place.
fn worktree(root: &Path, git: &Path) -> Option<Worktree> {
    let root = root.canonicalize().ok()?;
    let found = Layout::find(&root).ok()?.git.canonicalize().ok()?;
    if found != git.canonicalize().ok()? {
        return None;
    }
    let path = root.to_str()?.to_owned();
    let head = small_file(&git.join("HEAD")).ok()?;
    let branch = branch_of(&head).filter(|name| branch_name_is_valid(name));
    viewer_path_is_valid(&path).then(|| Worktree {
        path,
        branch: branch.map(str::to_owned),
    })
}
