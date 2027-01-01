//! Read only completion metadata. Roots come from the host account and the
//! verified process cwd, never from a session transcript or a skill manifest.
use crate::Skill;
#[cfg(target_os = "linux")]
use rustix::fs::{openat2, ResolveFlags};
use rustix::fs::{statat, AtFlags, Dir, Mode, OFlags, CWD};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    fs::File,
    io::{BufRead, BufReader, Read},
    os::unix::fs::MetadataExt,
    path::{Component, Path, PathBuf},
};

const MAX_ENTRIES: usize = 512;
const MAX_HINTS: usize = 128;
const MAX_HEADER: u64 = 8192;

pub(super) fn discover(backend: &str, cwd: Option<&Path>) -> Vec<Skill> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let profile = match backend {
        "codex" => std::env::var_os("CODEX_HOME").map(PathBuf::from),
        "claude" => std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from),
        "opencode" => {
            std::env::var_os("XDG_CONFIG_HOME").map(|p| PathBuf::from(p).join("opencode"))
        }
        "agy" => None,
        _ => return vec![],
    };
    collect(backend, cwd, home.as_deref(), profile.as_deref())
}

fn collect(
    backend: &str,
    cwd: Option<&Path>,
    home: Option<&Path>,
    profile: Option<&Path>,
) -> Vec<Skill> {
    use Layout::*;
    let projects = project_dirs(cwd, home);
    let home = home.and_then(root);
    let config = |default: &str| match profile {
        Some(path) => root(path),
        None => directory(home.as_ref()?, default),
    };
    let mut scan = Scan::default();
    // Visit the preferred definition first. A token can only be inserted
    // once, even when two directories advertise it.
    match backend {
        "claude" => {
            let dirs = config(".claude")
                .into_iter()
                .map(|dir| (dir, false))
                .chain(
                    projects
                        .iter()
                        .filter_map(|dir| Some((directory(dir, ".claude")?, true))),
                )
                .collect::<Vec<_>>();
            for (path, layout) in [("skills", Claude), ("commands", Commands(':'))] {
                for (dir, project) in &dirs {
                    scan.source(dir, path, layout, *project);
                }
            }
        }
        "codex" => {
            for dir in &projects {
                scan.source(dir, ".agents/skills", Codex, true);
            }
            if let Some(dir) = &home {
                scan.source(dir, ".agents/skills", Codex, false);
            }
            if let Some(dir) = config(".codex") {
                scan.source(&dir, "skills", Codex, false);
                scan.source(&dir, "skills/.system", Codex, false);
                scan.source(&dir, "prompts", Prompts, false);
            }
        }
        "agy" => {
            for dir in &projects {
                scan.source(dir, ".agents/skills", Agy, true);
                scan.source(dir, ".agent/skills", Agy, true);
            }
            if let Some(dir) = &home {
                for path in [
                    ".gemini/config/skills",
                    ".gemini/antigravity-cli/skills",
                    ".gemini/skills",
                    ".agents/skills",
                ] {
                    scan.source(dir, path, Agy, false);
                }
            }
        }
        "opencode" => {
            let personal = config(".config/opencode");
            let dirs = projects
                .iter()
                .filter_map(|dir| Some((directory(dir, ".opencode")?, true)))
                .chain(personal.map(|dir| (dir, false)))
                .collect::<Vec<_>>();
            for (dir, project) in &dirs {
                scan.source(dir, "commands", Commands('/'), *project);
                scan.source(dir, "command", Commands('/'), *project);
            }
            for (dir, project) in &dirs {
                scan.source(dir, "skills", OpenCode, *project);
            }
            for dir in &projects {
                scan.source(dir, ".claude/skills", OpenCode, true);
                scan.source(dir, ".agents/skills", OpenCode, true);
            }
            if let Some(dir) = &home {
                scan.source(dir, ".claude/skills", OpenCode, false);
                scan.source(dir, ".agents/skills", OpenCode, false);
            }
        }
        _ => return vec![],
    }
    scan.hints.into_values().flatten().collect()
}

fn project_dirs(cwd: Option<&Path>, home: Option<&Path>) -> Vec<File> {
    let mut dirs = vec![];
    for path in cwd.into_iter().flat_map(Path::ancestors).take(8) {
        if Some(path) == home {
            break;
        }
        let Some(dir) = root(path) else { break };
        let repo = statat(&dir, ".git", AtFlags::SYMLINK_NOFOLLOW).is_ok();
        dirs.push(dir);
        if repo {
            return dirs;
        }
    }
    // Without a repository boundary only the cwd itself is in scope.
    dirs.truncate(1);
    dirs
}

fn root(path: &Path) -> Option<File> {
    if !path.is_absolute()
        || path.parent().is_none()
        || path.components().any(|c| c == Component::ParentDir)
    {
        return None;
    }
    #[cfg(target_os = "linux")]
    let fd = openat2(
        CWD,
        path,
        OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::NO_SYMLINKS,
    )
    .ok()?;
    #[cfg(target_os = "macos")]
    let fd = walk::root(path)?;
    owned(File::from(fd))
}

fn owned(file: File) -> Option<File> {
    let meta = file.metadata().ok()?;
    (meta.uid() == rustix::process::geteuid().as_raw() && meta.mode() & 0o022 == 0).then_some(file)
}

fn directory(dir: &File, path: &str) -> Option<File> {
    // Check ownership and write permissions at every step below each root.
    if let Some((head, tail)) = path.split_once('/') {
        return directory(&directory(dir, head)?, tail);
    }
    child(dir, path, OFlags::DIRECTORY)
}

#[cfg(target_os = "linux")]
fn child(dir: &File, path: &str, flags: OFlags) -> Option<File> {
    let fd = openat2(
        dir,
        path,
        flags | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_XDEV,
    )
    .ok()?;
    owned(File::from(fd))
}

#[cfg(target_os = "macos")]
use walk::child;

// macOS lacks openat2 and O_PATH. Keep each directory pinned and give
// openat only one component at a time, including on the way to the root.
#[cfg(any(target_os = "macos", test))]
mod walk {
    use super::*;
    use rustix::fs::{fstat, openat, FileType, Stat};
    use std::os::fd::OwnedFd;

    fn flags() -> OFlags {
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY
    }

    pub(super) fn root(path: &Path) -> Option<OwnedFd> {
        let flags = flags() | OFlags::DIRECTORY;
        let mut dir = openat(CWD, "/", flags, Mode::empty()).ok()?;
        for component in path.components().skip(1) {
            let Component::Normal(name) = component else {
                return None;
            };
            dir = openat(&dir, name, flags, Mode::empty()).ok()?;
        }
        Some(dir)
    }

    pub(super) fn child(dir: &File, name: &str, access: OFlags) -> Option<File> {
        if Path::new(name).file_name()?.to_str()? != name {
            return None;
        }
        let kind = if access == OFlags::DIRECTORY {
            FileType::Directory
        } else {
            FileType::RegularFile
        };
        let device = fstat(dir).ok()?.st_dev;
        let uid = rustix::process::geteuid().as_raw();
        let valid = |stat: &Stat| {
            FileType::from_raw_mode(stat.st_mode) == kind
                && stat.st_dev == device
                && stat.st_uid == uid
                && stat.st_mode & 0o022 == 0
                && (kind == FileType::Directory || stat.st_nlink == 1)
        };
        // Reject special files before opening. NONBLOCK and NOCTTY also
        // protect against a FIFO or terminal substituted during the lookup.
        let before = statat(dir, name, AtFlags::SYMLINK_NOFOLLOW).ok()?;
        if !valid(&before) {
            return None;
        }
        let file = openat(dir, name, flags() | access, Mode::empty()).ok()?;
        let opened = fstat(&file).ok()?;
        let after = statat(dir, name, AtFlags::SYMLINK_NOFOLLOW).ok()?;
        if !valid(&opened)
            || !valid(&after)
            || before.st_ino != opened.st_ino
            || before.st_ino != after.st_ino
        {
            return None;
        }
        Some(File::from(file))
    }
}

#[derive(Clone, Copy)]
enum Layout {
    Claude,
    Codex,
    Agy,
    OpenCode,
    Commands(char),
    Prompts,
}

#[derive(Default)]
struct Scan {
    visited: usize,
    // A hidden definition also masks less preferred sources of the same name.
    hints: BTreeMap<String, Option<Skill>>,
}

impl Scan {
    fn source(&mut self, root: &File, path: &str, layout: Layout, project: bool) {
        if let Some(dir) = directory(root, path) {
            let prefix = if matches!(layout, Layout::Prompts) {
                "/prompts:"
            } else {
                "/"
            };
            self.visit(&dir, layout, project, prefix, 0);
        }
    }

    fn visit(&mut self, dir: &File, layout: Layout, project: bool, prefix: &str, depth: u8) {
        let Ok(entries) = Dir::read_from(dir) else {
            return;
        };
        for entry in entries.flatten() {
            if self.visited >= MAX_ENTRIES || self.hints.len() >= MAX_HINTS {
                break;
            }
            self.visited += 1;
            let Ok(name) = entry.file_name().to_str() else {
                continue;
            };
            if !valid_name(name) {
                continue;
            }
            if let Layout::Commands(separator) = layout {
                if depth < 3 && !name.ends_with(".md") {
                    if let Some(sub) = directory(dir, name) {
                        let prefix = format!("{prefix}{name}{separator}");
                        self.visit(&sub, layout, project, &prefix, depth + 1);
                    }
                    continue;
                }
            }
            if let Some((hint, visible)) = layout.read(dir, name, prefix, project) {
                self.hints
                    .entry(hint.token.clone())
                    .or_insert(visible.then_some(hint));
            }
        }
    }
}

impl Layout {
    fn read(self, dir: &File, name: &str, prefix: &str, project: bool) -> Option<(Skill, bool)> {
        use Layout::*;
        let (header, stem) = match self {
            Commands(_) | Prompts => {
                let stem = name.strip_suffix(".md")?;
                (header(dir, name)?, stem)
            }
            _ => (header(&directory(dir, name)?, "SKILL.md")?, name),
        };
        let skill = match self {
            Codex => codex(header.name.as_deref()?, &header.description, project),
            Claude | Agy => hint(
                "/",
                header.name.as_deref().unwrap_or(stem),
                &header.description,
                project,
            ),
            OpenCode | Commands(_) | Prompts => hint(prefix, stem, &header.description, project),
        }?;
        Some((skill, !header.hidden()))
    }
}

fn valid_name(name: &str) -> bool {
    name.len() <= 96
        && name
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && !name.contains("..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
}

pub(super) fn codex(name: &str, description: &str, project: bool) -> Option<Skill> {
    hint("$", name, description, project)
}

/// A command as its CLI names it. OpenCode names one in a folder with a path.
pub(super) fn slash(native: &libagentctl::NativeSkill) -> Option<Skill> {
    let (folder, name) = match native.name.rsplit_once('/') {
        Some((folder, name)) if folder.split('/').all(valid_name) => (format!("/{folder}/"), name),
        Some(_) => return None,
        None => ("/".into(), native.name.as_str()),
    };
    hint(&folder, name, &native.description, native.project)
}

fn hint(prefix: &str, name: &str, description: &str, project: bool) -> Option<Skill> {
    if !valid_name(name) || prefix.len() + name.len() > 96 {
        return None;
    }
    let mut text = String::new();
    for c in description.chars().take(192) {
        if c.is_whitespace() {
            if !text.is_empty() && !text.ends_with(' ') {
                text.push(' ');
            }
        } else if !c.is_control()
            && !matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}')
        {
            if text.len() + c.len_utf8() > 192 {
                break;
            }
            text.push(c);
        }
    }
    Some(Skill {
        token: format!("{prefix}{name}"),
        description: text.trim_end().to_owned(),
        project,
    })
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
struct Header {
    name: Option<String>,
    description: String,
    user_invocable: Option<bool>,
    disable_slash_command: bool,
}

impl Header {
    fn hidden(&self) -> bool {
        self.user_invocable == Some(false) || self.disable_slash_command
    }
}

#[cfg(target_os = "linux")]
fn header_file(dir: &File, name: &str) -> Option<File> {
    use std::os::fd::AsRawFd;
    // Pin the object before inspecting it. O_PATH never opens a device or
    // blocks on a FIFO. Reopen only a checked single-link regular file.
    let pin = child(dir, name, OFlags::PATH)?;
    let meta = pin.metadata().ok()?;
    if !meta.is_file() || meta.nlink() != 1 {
        return None;
    }
    File::open(format!("/proc/self/fd/{}", pin.as_raw_fd())).ok()
}

fn header(dir: &File, name: &str) -> Option<Header> {
    #[cfg(target_os = "linux")]
    let file = header_file(dir, name)?;
    #[cfg(target_os = "macos")]
    let file = child(dir, name, OFlags::RDONLY)?;
    let mut lines = BufReader::new(file.take(MAX_HEADER)).lines();
    if lines.next()?.ok()?.trim_end() != "---" {
        return Some(Header::default());
    }
    let mut yaml = String::new();
    for line in lines {
        let line = line.ok()?;
        if line.trim_end() == "---" {
            // Exclude anchor/alias pairs so another property cannot become
            // a description. A standalone ampersand in prose is harmless.
            if yaml.contains('*')
                && yaml
                    .split('&')
                    .skip(1)
                    .any(|tail| !tail.starts_with(char::is_whitespace))
            {
                return None;
            }
            return serde_yaml::from_str(&yaml).ok();
        }
        yaml.push_str(&line);
        yaml.push('\n');
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        os::unix::fs::{symlink, DirBuilderExt, PermissionsExt},
    };

    fn tempdir() -> tempfile::TempDir {
        tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in(std::env::temp_dir().canonicalize().unwrap())
            .unwrap()
    }

    fn write(base: &Path, path: &str, body: &str) -> PathBuf {
        let file = base.join(path);
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(file.parent().unwrap())
            .unwrap();
        fs::write(&file, body).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        file
    }

    fn expected(token: &str, description: &str, project: bool) -> Skill {
        Skill {
            token: token.into(),
            description: description.into(),
            project,
        }
    }

    #[test]
    fn providers_use_their_own_tokens_and_only_explicit_descriptions() {
        let tmp = tempdir();
        let home = tmp.path();
        let project = home.join("repo");
        for path in [
            ".claude/skills/folder",
            ".agents/skills/folder",
            ".opencode/skills/folder",
        ] {
            let body = "---\r\nname: build\r\ndescription: >-\r\n  Build a\r\n  local package\r\n\
                        metadata:\r\n  description: private\r\n---\r\nPrivate body";
            write(&project, &format!("{path}/SKILL.md"), body);
        }
        write(
            &project,
            ".claude/commands/team/review.md",
            "---\nname: 'Team: Review'\ndescription: 'Check: code & tests'\nallowed-tools: Bash(test:*)\n---\nPrivate template",
        );
        write(
            &project,
            ".opencode/commands/team/review.md",
            "description: private",
        );
        write(home, ".codex/prompts/demo.md", "Private template");
        write(home, ".codex/prompts/nested/other.md", "Not a prompt");
        write(
            home,
            ".gemini/config/skills/personal/SKILL.md",
            "---\nname: personal\ndescription: My work\n---",
        );
        let scan = |backend| collect(backend, Some(&project), Some(home), None);
        assert_eq!(
            scan("claude"),
            [
                expected("/build", "Build a local package", true),
                expected("/team:review", "Check: code & tests", true),
            ]
        );
        assert_eq!(
            scan("codex"),
            [
                expected("$build", "Build a local package", true),
                expected("/prompts:demo", "", false),
            ]
        );
        assert_eq!(
            scan("agy"),
            [
                expected("/build", "Build a local package", true),
                expected("/personal", "My work", false),
            ]
        );
        assert_eq!(
            scan("opencode"),
            [
                expected("/folder", "Build a local package", true),
                expected("/team/review", "", true),
            ]
        );
        assert!(discover("unknown", None).is_empty());
    }

    #[test]
    fn scope_stops_at_the_repository_and_respects_the_host_profile() {
        let tmp = tempdir();
        let base = tmp.path();
        let repo = base.join("repo");
        let cwd = repo.join("nested");
        let profile = base.join("profile");
        write(&repo, ".git", "gitdir: ../outside");
        write(base, ".claude/commands/outside.md", "private");
        write(&repo, ".claude/commands/shared.md", "private");
        write(
            &repo,
            ".claude/skills/example/SKILL.md",
            "---\ndescription: Project\n---",
        );
        write(&cwd, ".claude/commands/local.md", "private");
        write(
            &profile,
            "skills/example/SKILL.md",
            "---\ndescription: Personal\n---",
        );
        let scan = || collect("claude", Some(&cwd), Some(base), Some(&profile));
        assert_eq!(
            scan(),
            [
                expected("/example", "Personal", false),
                expected("/local", "", true),
                expected("/shared", "", true),
            ]
        );
        fs::remove_file(repo.join(".git")).unwrap();
        assert_eq!(
            scan(),
            [
                expected("/example", "Personal", false),
                expected("/local", "", true)
            ]
        );
        assert!(collect("claude", Some(&repo.join("../repo")), None, None).is_empty());
        assert!(collect("claude", None, None, Some(Path::new("profile"))).is_empty());
    }

    #[test]
    fn never_open_special_files_or_follow_links_in_the_lookup_path() {
        let tmp = tempdir();
        let base = tmp.path();
        let project = base.join("repo");
        let commands = project.join(".claude/commands");
        let target = write(base, "private", "---\ndescription: secret\n---");
        let unsafe_file = write(&commands, "unsafe.md", "private");
        fs::set_permissions(unsafe_file, fs::Permissions::from_mode(0o666)).unwrap();
        fs::hard_link(&target, commands.join("hard.md")).unwrap();
        let secret = write(base, "private.md", "secret");
        symlink(secret, commands.join("soft.md")).unwrap();
        symlink(base, commands.join("sub")).unwrap();
        symlink(&project, base.join("link")).unwrap();
        #[cfg(target_os = "linux")]
        rustix::fs::mkfifoat(CWD, commands.join("pipe.md"), Mode::RUSR | Mode::WUSR).unwrap();
        #[cfg(target_os = "macos")]
        assert!(std::process::Command::new("/usr/bin/mkfifo")
            .arg(commands.join("pipe.md"))
            .status()
            .unwrap()
            .success());
        write(&project, ".claude/skills/shared/SKILL.md", "private");
        fs::set_permissions(
            project.join(".claude/skills/shared"),
            fs::Permissions::from_mode(0o777),
        )
        .unwrap();
        assert!(collect("claude", Some(&project), None, None).is_empty());
        write(&commands, "safe.md", "private");
        assert!(collect("claude", Some(&base.join("link")), None, None).is_empty());
        // Exercise the descriptor walk on Linux as well as native macOS.
        assert!(walk::root(&base.join("link/.claude")).is_none());
        let dir = File::from(walk::root(&commands).unwrap());
        for name in [
            "unsafe.md",
            "hard.md",
            "soft.md",
            "pipe.md",
            "../private.md",
        ] {
            assert!(walk::child(&dir, name, OFlags::RDONLY).is_none());
        }
        assert!(walk::child(&dir, "sub", OFlags::DIRECTORY).is_none());
        assert!(walk::child(&dir, "safe.md", OFlags::RDONLY).is_some());
    }

    #[test]
    fn malformed_hidden_and_unsafe_metadata_cannot_supply_a_token() {
        let tmp = tempdir();
        let dir = tmp.path();
        for (i, body) in [
            "user-invocable: false",
            "disable-slash-command: true",
            "name: ../bad",
            "name: 'bad name'",
            "name: \"bad\\nnext\"",
            "other: &secret private\ndescription: *secret",
            "description: [1,2]",
            &format!("description: {}", "x".repeat(8192)),
        ]
        .iter()
        .enumerate()
        {
            write(
                dir,
                &format!(".claude/skills/bad{i}/SKILL.md"),
                &format!("---\n{body}\n---\nprivate"),
            );
        }
        write(dir, ".claude/commands/open.md", "---\ndescription: secret");
        write(dir, ".claude/commands/bad0.md", "masked by a hidden skill");
        write(dir, ".claude/commands/a!b.md", "private");
        write(dir, ".claude/commands/a/b/c/d/deep.md", "private");
        assert!(collect("claude", Some(dir), None, None).is_empty());
        assert_eq!(
            codex("good", " A\nB\t\u{202e}C\u{1b}", true),
            Some(expected("$good", "A B C", true))
        );
        assert!(codex("bad|name", "", false).is_none());
        assert!(codex(&"a".repeat(96), "", false).is_none());
        assert!(
            codex("ok", &"€".repeat(1000), false)
                .unwrap()
                .description
                .len()
                <= 192
        );
    }

    #[test]
    fn scan_budget_applies_across_sources() {
        let tmp = tempdir();
        for n in 0..MAX_HINTS + 5 {
            write(
                tmp.path(),
                &format!(".claude/commands/task{n}.md"),
                "private",
            );
        }
        assert_eq!(
            collect("claude", Some(tmp.path()), None, None).len(),
            MAX_HINTS
        );
        let mut scan = Scan {
            visited: MAX_ENTRIES - 1,
            ..Default::default()
        };
        let dir = root(tmp.path()).unwrap();
        scan.source(&dir, ".claude/commands", Layout::Commands(':'), true);
        scan.source(&dir, ".claude/commands", Layout::Commands(':'), true);
        assert_eq!(scan.visited, MAX_ENTRIES);
        assert!(scan.hints.len() <= 1);
    }
}
