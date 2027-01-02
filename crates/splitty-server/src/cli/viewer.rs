//! `splitty open <file>`: show a file of this machine, or several pictures, in a
//! viewer pane, as a tab of the caller's pane or beside it, without a confirmation (`cli`, Open
//! In A Viewer Pane). `splitty open <url>` does so with a web page (`cli`, Open
//! A Page In A Pane).
use super::{send_mux_op, CliError, ServerInfo};
use crate::client_session::viewer::MAX_FILE_BYTES;
use serde_json::{json, Value};
use splitty_core::mux::{
    is_picture, page_address_is_valid, page_of_this_machine, VIEWER_PICTURE_LIMIT,
};
use std::path::{Path, PathBuf};

/// The absolute path of the regular file at `path`, links followed, that a
/// viewer pane can show.
pub fn resolve(path: &Path) -> Result<String, CliError> {
    let resolved = path
        .canonicalize()
        .map_err(|e| CliError::Usage(format!("Cannot resolve {path:?}: {e}")))?;
    let metadata = resolved
        .metadata()
        .map_err(|e| CliError::Usage(e.to_string()))?;
    if !metadata.is_file() {
        return Err(CliError::Usage(
            "Only regular files can be shown in a viewer pane".into(),
        ));
    }
    let limit = if resolved
        .to_str()
        .and_then(splitty_core::mux::viewer_media_type)
        .is_some()
    {
        splitty_core::mux::VIEWER_MEDIA_LIMIT as u64
    } else {
        MAX_FILE_BYTES
    };
    if metadata.len() > limit {
        return Err(CliError::Usage(format!(
            "{} is larger than {} MiB, the most a viewer pane shows for this type",
            resolved.display(),
            limit / (1024 * 1024)
        )));
    }
    resolved
        .into_os_string()
        .into_string()
        .map_err(|_| CliError::Usage("The path must be valid UTF-8".into()))
}

/// The web address that `splitty open` was given in place of a path. A port of
/// this machine is one without `http://` too.
pub fn web_address(path: &Path) -> Option<String> {
    let path = path.to_str()?;
    if let Some((scheme, rest)) = path.split_once("://") {
        let scheme = scheme.to_ascii_lowercase();
        return matches!(scheme.as_str(), "http" | "https").then(|| format!("{scheme}://{rest}"));
    }
    let (_, port) = path.split(['/', '?', '#']).next()?.rsplit_once(':')?;
    port.parse::<u16>().ok()?;
    let address = format!("http://{path}");
    page_of_this_machine(&address).is_some().then_some(address)
}

/// A checked `splitty open`: the op and the screen it goes to.
#[derive(Debug)]
pub struct Request {
    pub(super) path: String,
    pub(super) screen: String,
    pub(super) op: Value,
}

/// Check the file at `path` and build the `open_viewer` op that shows it in
/// the group of `pane` of `screen` or, with `split`, beside it. Without a pane
/// it goes around the screen's layout.
pub fn prepare(path: &Path, screen: &str, pane: &str, split: bool) -> Result<Request, CliError> {
    let path = resolve(path)?;
    let source = json!({"kind": "file", "path": path});
    request(path, source, screen, pane, split)
}

/// [`prepare`] for several files, which have to be pictures: one pane shows them
/// all, each once and in this order.
pub fn prepare_pictures(
    paths: &[PathBuf],
    screen: &str,
    pane: &str,
    split: bool,
) -> Result<Request, CliError> {
    let mut pictures = Vec::<String>::new();
    for path in paths {
        if web_address(path).is_some() || !path.to_str().is_some_and(is_picture) {
            return Err(CliError::Usage(format!(
                "Several files open together only as pictures, and {} is none",
                path.display()
            )));
        }
        let path = resolve(path)?;
        if !is_picture(&path) {
            return Err(CliError::Usage(format!(
                "Several files open together only as pictures, and {path} is none"
            )));
        }
        if !pictures.contains(&path) {
            pictures.push(path);
        }
    }
    let first = match pictures.as_slice() {
        [] => return Err(CliError::Usage("Name the pictures to show".into())),
        [one] => return prepare(Path::new(one), screen, pane, split),
        several if several.len() > VIEWER_PICTURE_LIMIT => {
            return Err(CliError::Usage(format!(
                "One pane shows at most {VIEWER_PICTURE_LIMIT} pictures"
            )))
        }
        [first, others @ ..] => format!("{first} and {} more", others.len()),
    };
    let source = json!({"kind": "pictures", "paths": pictures});
    request(first, source, screen, pane, split)
}

/// [`prepare`] for the page at `address`, in which `localhost` stands for every
/// name of this machine. Whether anything answers there is seen by the window
/// that shows it, and one elsewhere waits there for the user's word.
pub fn prepare_page(
    address: &str,
    screen: &str,
    pane: &str,
    split: bool,
) -> Result<Request, CliError> {
    let own = page_of_this_machine(address);
    let elsewhere = || page_address_is_valid(address).then(|| address.to_owned());
    let address = own.or_else(elsewhere).ok_or_else(|| {
        CliError::Usage(
            "This is not an address that opens in a pane. It names a server, such as https://example.com/docs, and no user name or password."
                .into(),
        )
    })?;
    let source = json!({"kind": "page", "address": address});
    request(address, source, screen, pane, split)
}

/// As for files, the service reads only when a window asks. With `branch` the
/// base names a branch, and without one the service finds it.
pub fn prepare_diff(
    directory: &Path,
    base: Option<String>,
    staged: bool,
    branch: bool,
    screen: &str,
    pane: &str,
    split: bool,
) -> Result<Request, CliError> {
    let directory = directory
        .to_str()
        .ok_or_else(|| CliError::Usage("The folder must be valid UTF-8".into()))?
        .to_owned();
    // As the service names it too, which the user reads.
    let top = crate::git::top(&directory).filter(|_| branch);
    let directory = top.unwrap_or(directory);
    let diff = splitty_core::mux::diff::Comparison {
        directory,
        base,
        staged,
        branch,
    };
    if !diff.is_valid() {
        return Err(CliError::Usage(
            "Expected a working directory and either --staged, --branch with the name of a branch, or a Git commit such as HEAD~1"
                .into(),
        ));
    }
    let mut source =
        json!({"kind":"diff","directory":diff.directory,"base":diff.base,"staged":diff.staged});
    if branch {
        source["branch"] = json!(true);
    }
    request(diff.title(), source, screen, pane, split)
}

fn request(
    path: String,
    source: Value,
    screen: &str,
    pane: &str,
    split: bool,
) -> Result<Request, CliError> {
    if screen.is_empty() && pane.is_empty() {
        return Err(CliError::Usage(
            "Run this command in a Splitty terminal, or supply --screen <id> and --pane <id>"
                .into(),
        ));
    }
    let mut op = json!({
        "type": "open_viewer",
        "placement": if split { "right" } else { "tab" },
        "source": source,
    });
    if !pane.is_empty() {
        op["paneId"] = json!(pane);
    }
    Ok(Request {
        path,
        screen: screen.to_owned(),
        op,
    })
}

/// Submit `request`: the server shows the file in a new viewer pane, or again
/// in the viewer pane that already shows it.
pub async fn submit(server: &ServerInfo, request: &Request) -> Result<(), CliError> {
    let answer = send_mux_op(server, &request.screen, request.op.clone())
        .await
        .map_err(|error| match error {
            CliError::Api(400, message)
                if message.starts_with("invalid op:")
                    && message.contains("unknown variant `open_viewer`") =>
            {
                CliError::Failed(
                    "This Splitty server cannot show files in viewer panes. Update it, or use --editor."
                        .into(),
                )
            }
            CliError::Api(400, message) if message.contains("unknown variant `pictures`") => {
                CliError::Failed(
                    "This Splitty server cannot show several pictures in one pane. Update it, or open them one by one."
                        .into(),
                )
            }
            CliError::Api(400, message) if message.contains("unknown variant `diff`") => {
                CliError::Failed("Update this Splitty server to show Git changes".into())
            }
            CliError::Api(400, message) if message.contains("unknown field `branch`") => {
                CliError::Failed(
                    "This Splitty server cannot compare a branch with where it began. Update it, or name a commit: splitty diff <commit>"
                        .into(),
                )
            }
            CliError::Api(400, message) if message.contains("unknown variant `page`") => {
                CliError::Failed(
                    "This Splitty server cannot show web pages in panes. Update it, or open the page in the browser."
                        .into(),
                )
            }
            other => other,
        })?;
    println!("{}", outcome(&request.path, &answer));
    Ok(())
}

/// The line `splitty open` prints for the server's answer.
fn outcome(path: &str, answer: &Value) -> String {
    let verb = if answer["reused"] == true {
        "Showing"
    } else {
        "Opened"
    };
    match answer["paneId"].as_str() {
        Some(pane) => format!("{verb} {path} in pane {pane}"),
        None => format!("{verb} {path}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_uses_file_placement_and_a_validated_comparison() {
        let prepare = |base: Option<&str>, staged, branch| {
            let base = base.map(str::to_owned);
            prepare_diff(Path::new("/work"), base, staged, branch, "s", "p", staged)
        };
        let staged = prepare(None, true, false).unwrap();
        assert_eq!(staged.op["placement"], "right");
        assert_eq!(staged.op["source"]["staged"], true);
        let base = prepare(Some("HEAD~1"), false, false).unwrap();
        assert_eq!(base.op["source"]["base"], "HEAD~1");
        assert_eq!(base.op["placement"], "tab");
        // Servers without the field refuse it, so others are not asked for it.
        assert!(base.op["source"].get("branch").is_none());
        assert!(prepare(Some("--help"), false, false).is_err());

        let branch = prepare(None, false, true).unwrap();
        assert_eq!(branch.path, "Branch changes (work)");
        let repo = crate::git::testing::Repo::new();
        repo.write("src/file", "1\n");
        let inside = repo.root.join("src");
        let inside = prepare_diff(&inside, None, false, true, "s", "p", false).unwrap();
        assert_eq!(inside.path, "Branch changes (repo)");
        assert_eq!(
            branch.op["source"],
            json!({"kind": "diff", "directory": "/work", "base": null, "staged": false,
                "branch": true})
        );
        let named = prepare(Some("fix/#1"), false, true).unwrap();
        assert_eq!(named.op["source"]["base"], "fix/#1");
        assert!(prepare(Some("--exec=x"), false, true).is_err());
    }

    /// cli, Open A Page In A Pane: every name of this machine becomes one, and
    /// an address elsewhere stays as it is.
    #[test]
    fn a_page_opens_by_its_address() {
        let address = web_address(Path::new("HTTP://127.0.0.1:5173/admin?tab=2")).expect("web");
        let request = prepare_page(&address, "s1", "p1", false).expect("request");
        assert_eq!(request.path, "http://localhost:5173/admin?tab=2");
        assert_eq!(
            request.op,
            json!({
                "type": "open_viewer", "paneId": "p1", "placement": "tab",
                "source": {"kind": "page", "address": "http://localhost:5173/admin?tab=2"},
            })
        );
        for path in [
            "localhost:5173",
            "127.0.0.1:80/a?b",
            "[::1]:3000",
            "shop.localhost:1#a",
        ] {
            let address = web_address(Path::new(path));
            assert_eq!(address, Some(format!("http://{path}")), "{path}");
        }
        for path in [
            "PLAN.md",
            "file:///etc/passwd",
            "http:/localhost",
            "a://b",
            "localhost",
            "localhost/a:1",
            "localhost:",
            "localhost:a",
            "notes:12",
            "example.com:80",
            "./localhost:5173",
        ] {
            assert_eq!(web_address(Path::new(path)), None, "{path}");
        }
        for elsewhere in ["https://example.com/a?b#c", "http://192.168.0.1:5173/"] {
            let request = prepare_page(elsewhere, "s1", "p1", false).expect("request");
            assert_eq!(request.path, elsewhere);
            assert_eq!(request.op["source"]["address"], elsewhere);
        }
        for refused in [
            "https://me:secret@example.com/",
            "https:///docs",
            "https://a b",
        ] {
            let answer = prepare_page(refused, "s1", "p1", false);
            assert!(matches!(answer, Err(CliError::Usage(_))), "{refused}");
        }
        assert!(matches!(
            prepare_page("http://localhost", "", "", false),
            Err(CliError::Usage(message)) if message.contains("--pane")
        ));
    }

    /// cli, Open In A Viewer Pane (Several pictures, Pictures and a text).
    #[test]
    fn several_pictures_make_one_request() {
        let dir = tempfile::tempdir().expect("fixture");
        let [a, b, notes] = ["a.png", "b.JPG", "notes.md"].map(|name| {
            let path = dir.path().canonicalize().expect("fixture").join(name);
            std::fs::write(&path, name).expect("file");
            path
        });
        let paths = [a.clone(), b.clone(), a.clone()];
        let request = prepare_pictures(&paths, "s1", "p1", true).expect("request");
        let first = a.to_str().expect("UTF-8");
        assert_eq!(request.path, format!("{first} and 1 more"));
        assert_eq!(request.op["placement"], "right");
        assert_eq!(
            request.op["source"],
            json!({"kind": "pictures", "paths": [first, b.to_str().expect("UTF-8")]})
        );
        let twice = prepare_pictures(&[a.clone(), a.clone()], "s1", "p1", false);
        assert_eq!(
            twice.expect("one file").op["source"],
            json!({"kind": "file", "path": first})
        );
        let address = PathBuf::from("https://example.com/c.png");
        let missing = dir.path().join("missing.png");
        for (other, named) in [
            (&notes, "notes.md"),
            (&address, "c.png"),
            (&missing, "missing.png"),
        ] {
            let paths = [a.clone(), other.clone(), notes.clone()];
            match prepare_pictures(&paths, "s1", "p1", false) {
                Err(CliError::Usage(message)) => assert!(message.contains(named), "{message}"),
                other => panic!("not refused: {other:?}"),
            }
        }
    }

    /// cli, Open In A Viewer Pane (Too large) and the files it refuses.
    #[test]
    fn only_regular_files_up_to_the_limit_resolve() {
        let dir = tempfile::tempdir().expect("fixture");
        let file = dir.path().join("PLAN 界.md");
        std::fs::write(&file, "# Plan").expect("file");
        let canonical = file.canonicalize().expect("canonical");
        let expected = canonical.to_str().expect("UTF-8");
        assert_eq!(
            resolve(&dir.path().join("./PLAN 界.md")).expect("file"),
            expected
        );
        #[cfg(unix)]
        {
            let link = dir.path().join("link.md");
            std::os::unix::fs::symlink(&file, &link).expect("link");
            assert_eq!(resolve(&link).expect("link"), expected);
            assert!(matches!(
                resolve(Path::new("/dev/null")),
                Err(CliError::Usage(_))
            ));
        }
        assert!(matches!(resolve(dir.path()), Err(CliError::Usage(_))));
        assert!(matches!(
            resolve(&dir.path().join("missing.md")),
            Err(CliError::Usage(_))
        ));

        let large = dir.path().join("app.log");
        std::fs::File::create(&large)
            .and_then(|file| file.set_len(20 * 1024 * 1024))
            .expect("sparse file");
        match resolve(&large) {
            Err(CliError::Usage(message)) => assert!(message.contains("8 MiB"), "{message}"),
            other => panic!("not refused: {other:?}"),
        }
        let at_limit = dir.path().join("limit.log");
        std::fs::File::create(&at_limit)
            .and_then(|file| file.set_len(MAX_FILE_BYTES))
            .expect("sparse file");
        assert!(resolve(&at_limit).is_ok());
        let movie = dir.path().join("demo.mp4");
        let file = std::fs::File::create(&movie).unwrap();
        file.set_len(56 * 1024 * 1024).unwrap();
        assert!(resolve(&movie).is_ok());
        file.set_len(97 * 1024 * 1024).unwrap();
        assert!(resolve(&movie).is_err());
    }

    /// cli, Open In A Viewer Pane: the op for the implicit or explicit pane
    /// and screen, `--split`, and both output lines.
    #[test]
    fn the_op_names_the_pane_and_the_placement_and_the_outcome_the_pane() {
        let dir = tempfile::tempdir().expect("fixture");
        let file = dir.path().join("PLAN.md");
        std::fs::write(&file, "# Plan").expect("file");
        let path = resolve(&file).expect("file");
        let request = prepare(&file, "s1", "p1", false).expect("request");
        assert_eq!(request.screen, "s1");
        assert_eq!(
            request.op,
            json!({
                "type": "open_viewer", "paneId": "p1", "placement": "tab",
                "source": {"kind": "file", "path": path},
            })
        );
        let request = prepare(&file, "s1", "", true).expect("request");
        assert_eq!(request.op["placement"], "right");
        assert!(request.op.get("paneId").is_none());
        assert!(
            prepare(&file, "", "p1", false).is_ok(),
            "the server finds the pane's screen"
        );
        assert!(matches!(
            prepare(&file, "", "", false),
            Err(CliError::Usage(message)) if message.contains("--screen")
        ));
        assert_eq!(
            outcome(
                "/home/me/app/PLAN.md",
                &json!({"ok": true, "paneId": "pane-1", "reused": false})
            ),
            "Opened /home/me/app/PLAN.md in pane pane-1"
        );
        assert_eq!(
            outcome(
                "/home/me/app/PLAN.md",
                &json!({"ok": true, "paneId": "pane-1", "reused": true})
            ),
            "Showing /home/me/app/PLAN.md in pane pane-1"
        );
    }
}
