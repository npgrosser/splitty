//! The paths that lead to one place.
use std::path::{Component, Path, PathBuf};

/// No system follows more links than that.
const MAX_LINKS: usize = 40;

/// Each path of this place: as it is given, then after every link on the way
/// there, and at last without any. What does not exist yet is no link. Whoever
/// takes one of these links or folders away takes the place away.
pub fn ways_to(place: &Path) -> Vec<PathBuf> {
    let mut ways = vec![place.to_owned()];
    let (mut there, mut rest) = (PathBuf::new(), place.to_owned());
    loop {
        let mut parts = rest.components();
        let Some(part) = parts.next() else { break };
        let after = parts.as_path().to_owned();
        match part {
            Component::ParentDir => _ = there.pop(),
            part => there.push(part),
        }
        rest = match there.read_link() {
            Ok(_) if ways.len() > MAX_LINKS => return ways,
            Ok(target) => {
                there.pop();
                let rest = match after.as_os_str().is_empty() {
                    true => target,
                    false => target.join(after),
                };
                ways.push(there.join(&rest));
                rest
            }
            Err(_) => after,
        };
    }
    // Also where only a `/` at its end is too much.
    let last = ways.last().map(|last| last.as_os_str());
    if last != Some(there.as_os_str()) {
        ways.push(there);
    }
    ways
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn a_place_has_a_path_after_each_link_on_the_way() {
        let directory = tempfile::tempdir().unwrap();
        let directory = directory.path().canonicalize().unwrap();
        let at = |path: &str| directory.join(path);
        std::fs::create_dir_all(at("code/dotfiles/splitty")).unwrap();
        // The folder of the settings, as somebody has it who keeps it elsewhere.
        symlink("current", at("config")).unwrap();
        symlink(at("code/dotfiles"), at("current")).unwrap();
        symlink("round", at("round")).unwrap();
        for (place, others) in [
            ("code/dotfiles", &[][..]),
            ("code/dotfiles/", &["code/dotfiles"]),
            ("code/../code/dotfiles", &["code/dotfiles"]),
            ("current", &["code/dotfiles"]),
            (
                "config/splitty",
                &["current/splitty", "code/dotfiles/splitty"],
            ),
            // Also below what does not exist yet.
            ("config/a/b", &["current/a/b", "code/dotfiles/a/b"]),
            // `..` is around the folder that a link leads to.
            ("current/..", &["code/dotfiles/..", "code"]),
        ] {
            let ways = ways_to(&at(place));
            let all = std::iter::once(&place).chain(others);
            let all: Vec<_> = all.map(|path| at(path).into_os_string()).collect();
            let ways: Vec<_> = ways.into_iter().map(PathBuf::into_os_string).collect();
            assert_eq!(ways, all, "{place}");
        }
        assert_eq!(ways_to(&at("round/a")).len(), MAX_LINKS + 1);
        assert_eq!(ways_to(Path::new("/")), [Path::new("/")]);
    }
}
