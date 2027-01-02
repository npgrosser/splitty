//! Give a file or folder another name where nothing has that name yet.
//!
//! The system's ordinary rename puts what it moves in the place of a file that
//! has the name. Here that is an error: whoever tidies up or uploads files
//! loses nothing by it.
use std::fs;
use std::io::{self, ErrorKind};
use std::path::Path;

/// Rename `from` to `to` on the same file system. Fails with `AlreadyExists`
/// where anything has that name, also a link that leads nowhere. A link is
/// moved itself, not what it leads to.
pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    match exclusive(from, to) {
        // File systems of the network and those of Windows do not know it.
        Err(error) if is_unsupported(&error) => after_a_look(from, to),
        result => result,
    }
}

/// The longest name that file systems take, in bytes.
const MAX_NAME: usize = 255;

/// `name (2).txt` for `name.txt` and `name (2)` for a folder. The start of a
/// hidden name is no ending. A long name loses its end for the number.
pub fn numbered(name: &str, number: u32, is_folder: bool) -> String {
    let ending = name.rfind('.').filter(|at| *at > 0 && !is_folder);
    let (stem, ending) = name.split_at(ending.unwrap_or(name.len()));
    let tail = format!(" ({number}){ending}");
    let mut end = stem.len().min(MAX_NAME.saturating_sub(tail.len()));
    while !stem.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{tail}", &stem[..end])
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn exclusive(from: &Path, to: &Path) -> io::Result<()> {
    use nix::libc;
    let (from, to) = (c_path(from)?, c_path(to)?);
    // The C library of a static build may lack a function for it.
    // SAFETY: both are strings that end with a NUL and outlive the call.
    let result = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    match result {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

#[cfg(target_os = "macos")]
fn exclusive(from: &Path, to: &Path) -> io::Result<()> {
    use nix::libc;
    let (from, to) = (c_path(from)?, c_path(to)?);
    // SAFETY: both are strings that end with a NUL and outlive the call.
    match unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

#[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos")))]
fn exclusive(_: &Path, _: &Path) -> io::Result<()> {
    Err(ErrorKind::Unsupported.into())
}

#[cfg(unix)]
fn c_path(path: &Path) -> io::Result<std::ffi::CString> {
    use std::os::unix::ffi::OsStrExt as _;
    std::ffi::CString::new(path.as_os_str().as_bytes()).map_err(|_| ErrorKind::InvalidInput.into())
}

/// An unknown flag is an invalid argument, and so is a folder that would go
/// into itself. The second way tells them apart.
fn is_unsupported(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::InvalidInput | ErrorKind::Unsupported
    )
}

/// What file managers do everywhere. A second name for the file and then the
/// end of the first would be safe for the target, but would take away what
/// another program puts in the place of the source in between.
fn after_a_look(from: &Path, to: &Path) -> io::Result<()> {
    match fs::symlink_metadata(to) {
        Ok(_) => Err(ErrorKind::AlreadyExists.into()),
        Err(error) if error.kind() == ErrorKind::NotFound => fs::rename(from, to),
        Err(error) => Err(error),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    /// Both ways, since most file systems of a test know the first.
    #[test]
    fn nothing_that_has_the_name_is_ever_replaced() {
        for rename in [rename_new, after_a_look] {
            let folder = tempfile::tempdir().unwrap();
            let at = |name: &str| folder.path().join(name);
            fs::write(at("file"), "moved").unwrap();
            fs::write(at("taken"), "kept").unwrap();
            fs::create_dir_all(at("folder/inside")).unwrap();
            fs::create_dir(at("empty")).unwrap();
            symlink("file", at("link")).unwrap();
            symlink("nowhere", at("dead")).unwrap();

            for from in ["file", "folder", "link"] {
                for to in ["taken", "empty", "dead"] {
                    let error = rename(&at(from), &at(to)).unwrap_err();
                    assert_eq!(error.kind(), ErrorKind::AlreadyExists, "{from} {to}");
                    assert!(at(from).symlink_metadata().is_ok(), "{from} {to}");
                }
            }
            assert_eq!(fs::read_to_string(at("taken")).unwrap(), "kept");
            assert_eq!(fs::read_dir(at("empty")).unwrap().count(), 0);

            rename(&at("link"), &at("empty/link")).unwrap();
            assert!(at("empty/link").is_symlink() && !at("link").is_symlink());
            rename(&at("file"), &at("empty/file")).unwrap();
            assert_eq!(fs::read_to_string(at("empty/file")).unwrap(), "moved");
            assert!(!at("file").exists());
            rename(&at("folder"), &at("empty/folder")).unwrap();
            assert!(at("empty/folder/inside").is_dir() && !at("folder").exists());

            let inside = rename(&at("empty"), &at("empty/folder/empty")).unwrap_err();
            assert_eq!(inside.kind(), ErrorKind::InvalidInput);
            let gone = rename(&at("gone"), &at("new")).unwrap_err();
            assert_eq!(gone.kind(), ErrorKind::NotFound);
        }
    }

    #[test]
    fn a_number_goes_before_the_ending() {
        for (name, is_folder, second) in [
            ("a.txt", false, "a (2).txt"),
            ("a.tar.gz", false, "a.tar (2).gz"),
            ("LICENSE", false, "LICENSE (2)"),
            (".env", false, ".env (2)"),
            ("v1.2", true, "v1.2 (2)"),
        ] {
            assert_eq!(numbered(name, 2, is_folder), second);
        }
        let long = format!("{}.txt", "ä".repeat(125));
        let second = numbered(&long, 2, false);
        assert_eq!(second, format!("{} (2).txt", "ä".repeat(123)));
        assert!(second.len() <= MAX_NAME);
    }
}
