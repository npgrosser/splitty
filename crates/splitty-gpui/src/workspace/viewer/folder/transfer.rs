//! Files and folders between this computer and the machine of an explorer: the
//! questions before, the progress and what has become of it. Each belongs to
//! its explorer and ends with it (`splitty_client_core::transfers` does the
//! work).
use super::moves::{count, name_of, says_failed};
use super::view::whole;
use super::*;
use crate::workspace::file_transfer::format_bytes;
use futures::channel::oneshot;
use gpui_kit::component::progress::Progress as Bar;
use gpui_kit::PathPromptOptions;
use splitty_client_core::capability;
use splitty_client_core::transfers::{
    self, chosen, look, reason, upload, Chosen, Decision, Downloaded, Link, Progress, Uploaded,
    Wanted,
};
use std::future::Future;
use std::path::PathBuf;
use tokio::sync::{watch, Mutex};

/// What an upload takes without a question.
const MANY_FILES: usize = 500;
const MANY_BYTES: u64 = 500 * 1024 * 1024;
/// The names below a question: the height of one, and how many are in view.
const LISTED_ROW: f32 = 16.;
const LISTED_ROWS: usize = 6;
/// How often a running transfer is looked at.
const LOOKS: Duration = Duration::from_millis(100);
/// The user has given it up.
const CANCELLED: &str = "cancelled";

/// Uploads to a machine run one after the other, and so do downloads from it:
/// each takes most of what a connection may do at once.
#[derive(Default)]
pub(super) struct Lanes(HashMap<(SourceId, bool), Arc<Mutex<()>>>);

impl Lanes {
    fn of(&mut self, source: SourceId, is_upload: bool) -> Arc<Mutex<()>> {
        self.0.retain(|_, lane| Arc::strong_count(lane) > 1);
        self.0.entry((source, is_upload)).or_default().clone()
    }
}

pub(super) struct Transfer {
    id: Uuid,
    /// What is on its way, in a few words.
    what: String,
    way: Way,
    progress: Progress,
    asks: Option<Question>,
    _task: Task<()>,
}

/// Which way the files go.
pub(super) enum Way {
    /// Into this folder.
    Up(String),
    Down,
    /// To another program, which has taken them from a drag.
    Out,
}

/// It waits for the user.
struct Question {
    about: About,
    answers: &'static [(&'static str, Answer)],
    reply: oneshot::Sender<Answer>,
}

enum About {
    /// So much is to be uploaded.
    Much { files: usize, bytes: u64 },
    /// These of `all` files are there already.
    Taken { paths: Arc<[String]>, all: usize },
}

/// So many names are in the question itself. More are listed below it.
const NAMED: usize = 3;

impl About {
    /// `folder` is where they go, or none for the folder in view.
    fn says(&self, folder: Option<&str>) -> String {
        match self {
            Self::Much {
                files: count,
                bytes,
            } => {
                let (count, size) = (files(*count), format_bytes(*bytes));
                match folder {
                    Some(folder) => format!("Upload {count} ({size}) to {folder}?"),
                    None => format!("Upload {count} ({size}) here?"),
                }
            }
            Self::Taken { paths, all } => says_taken(paths, *all, folder),
        }
    }

    fn listed(&self) -> Option<Arc<[String]>> {
        match self {
            Self::Taken { paths, .. } if paths.len() > NAMED => Some(paths.clone()),
            _ => None,
        }
    }
}

/// `directory` as it is called in an explorer that shows `shown`; none for that
/// folder itself.
fn called(directory: &str, shown: &str) -> Option<String> {
    if directory == shown {
        return None;
    }
    let below = directory.strip_prefix(shown.trim_end_matches('/'));
    let below = below.and_then(|rest| rest.strip_prefix('/'));
    Some(hosts::display(below.unwrap_or(directory)))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answer {
    Go,
    Files(Decision),
}

/// The one that loses nothing is the last, as everywhere.
const TAKEN: &[(&str, Answer)] = &[
    ("Replace", Answer::Files(Decision::Replace)),
    ("Skip", Answer::Files(Decision::Skip)),
    ("Keep Both", Answer::Files(Decision::KeepBoth)),
];

fn files(count: usize) -> String {
    match count {
        1 => "1 file".into(),
        count => format!("{count} files"),
    }
}

pub(super) fn says_left_out(count: u64) -> Option<String> {
    (count > 0).then(|| match count {
        1 => "1 link or special file left out".into(),
        count => format!("{count} links or special files left out"),
    })
}

pub(super) fn says_failure(what: &str, way: &Way) -> String {
    let way = match way {
        Way::Up(_) => "uploaded",
        Way::Down => "downloaded",
        Way::Out => "copied",
    };
    format!("{what} was not {way}")
}

/// Which of `all` files are in the folder already.
fn says_taken(taken: &[String], all: usize, folder: Option<&str>) -> String {
    let place = folder.map_or_else(|| "here".into(), |folder| format!("in {folder}"));
    let named = taken.iter().map(|path| hosts::display(path));
    let named = named.take(NAMED).collect::<Vec<_>>().join(", ");
    let says = match taken.len() {
        1 => return format!("{named} is already {place}"),
        taken if taken == all => format!("All {all} files are already {place}"),
        taken => format!("{taken} of {all} files are already {place}"),
    };
    match taken.len() > NAMED {
        true => says,
        false => format!("{says}: {named}"),
    }
}

/// The title of a notice about an upload, and what it says beside that.
fn says_uploaded(done: &Uploaded, what: &str, into: &str, left_out: u64) -> (String, String) {
    let title = match (done.files, done.names.is_empty()) {
        _ if !done.failed.is_empty() => format!("Not everything was uploaded to {into}"),
        (0, true) => format!("Nothing was uploaded to {into}"),
        (0, false) => format!("Uploaded {what} to {into}"),
        (count, _) => format!("Uploaded {} to {into}", files(count)),
    };
    let skipped = (done.skipped > 0).then(|| format!("{} skipped", files(done.skipped)));
    let failed = done.failed.iter();
    let failed = says_failed(failed.map(|(path, code)| (path.as_str(), code.as_str())));
    let failed = (!failed.is_empty()).then_some(failed);
    let lines = [skipped, says_left_out(left_out), failed];
    let lines: Vec<_> = lines.into_iter().flatten().collect();
    (title, lines.join("\n"))
}

impl Transfer {
    fn says(&self) -> String {
        let way = match self.way {
            Way::Up(_) => "Uploading",
            Way::Down => "Downloading",
            Way::Out => "Copying",
        };
        says_progress(&format!("{way} {}", self.what), &self.progress)
    }
}

fn says_progress(says: &str, now: &Progress) -> String {
    match now.files {
        0 => format!("{says}…"),
        1 => format!("{says} · {}%", now.percent()),
        all => {
            let at = (now.files_done + 1).min(all);
            format!("{says} · file {at} of {all} · {}%", now.percent())
        }
    }
}

impl Folder {
    /// What ends with the connection, to be told.
    pub(in crate::workspace::viewer) fn transfers_cut_off(
        &self,
    ) -> impl Iterator<Item = String> + '_ {
        let says = |it: &Transfer| says_failure(&it.what, &it.way);
        self.transfers.iter().map(says)
    }
}

impl Workspace {
    /// Uploads look for what is there, make folders and keep names.
    pub(super) fn can_upload(&self, key: &PaneKey) -> bool {
        [
            capability::VIEWER_FILES,
            capability::VIEWER_TREES,
            capability::UPLOAD_EXACT,
        ]
        .iter()
        .all(|needed| self.can(key, needed))
    }

    pub(in crate::workspace::viewer) fn note_cut_off(
        &mut self,
        source: SourceToken,
        title: String,
        cx: &mut Context<Self>,
    ) {
        self.note_unmoved(source, &title, reason("disconnected").to_owned(), cx);
    }

    fn transfer(&mut self, key: &PaneKey, id: Uuid) -> Option<&mut Transfer> {
        let folder = self.viewers.get_mut(key)?.folder.as_mut()?;
        folder.transfers.iter_mut().find(|it| it.id == id)
    }

    pub(super) fn end_transfer(&mut self, key: &PaneKey, id: Uuid, cx: &mut Context<Self>) {
        if let Some(folder) = self.viewers.get_mut(key).and_then(|it| it.folder.as_mut()) {
            folder.transfers.retain(|it| it.id != id);
            cx.notify();
        }
    }

    /// What has arrived until now stays, and shows.
    fn cancel_transfer(&mut self, key: &PaneKey, id: Uuid, cx: &mut Context<Self>) {
        let into = self.transfer(key, id).and_then(|it| match &it.way {
            Way::Up(into) => Some(into.clone()),
            _ => None,
        });
        self.end_transfer(key, id, cx);
        if let Some(into) = into {
            self.show_arrived(key, &into, Vec::new(), cx);
        }
    }

    /// Save what is chosen in the download folder of this computer.
    pub(super) fn download_entries(&mut self, key: &PaneKey, cx: &mut Context<Self>) {
        let Some(folder) = self.viewers.get(key).and_then(|it| it.folder.as_deref()) else {
            return;
        };
        let marked = folder.marked();
        let here = marked.iter().filter(|(index, entry)| {
            // Nobody knows how long it takes to read anything else.
            entry.kind != ItemKind::Other && !folder.is_deleted(*index)
        });
        let wanted: Vec<Wanted> = here
            .filter_map(|(_, entry)| {
                let target = row_target(&folder.directory, &entry.name)?;
                Some(Wanted {
                    directory: target.directory,
                    name: target.name?,
                    is_folder: entry.kind == ItemKind::Folder,
                    size: entry.size,
                })
            })
            .collect();
        if wanted.is_empty() {
            return;
        }
        let others = u64::try_from(marked.len() - wanted.len()).unwrap_or(u64::MAX);
        self.download(key, wanted, others, cx);
    }

    /// The same for entries of any folder there. So many `others` are left out.
    pub(super) fn download(
        &mut self,
        key: &PaneKey,
        wanted: Vec<Wanted>,
        others: u64,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.folder_link(key, cx) else {
            return;
        };
        let what = count(wanted.iter().map(|it| it.name.as_str()), "items");
        let source = self.viewers[key].source;
        let lane = self.explorers.lanes.of(key.source_id(), false);
        let into = self.explorers.download_dir();
        let (id, pane, title) = (Uuid::new_v4(), key.clone(), what.clone());
        let task = cx.spawn(async move |this, cx| {
            let (report, progress) = watch::channel(Progress::default());
            let job = cx.background_spawn(async move {
                let _turn = lane.lock().await;
                let into = into().map_err(|_| "not_found".to_owned())?;
                transfers::download(&link, &wanted, &into, &report).await
            });
            let result = watched(&this, &pane, id, job, progress, cx).await;
            let _ = this.update(cx, |this, cx| {
                this.end_transfer(&pane, id, cx);
                match result {
                    Ok(mut done) => {
                        done.left_out += others;
                        this.note_downloaded(source, &title, done, cx);
                    }
                    Err(code) => {
                        let title = says_failure(&title, &Way::Down);
                        this.note_unmoved(source, &title, reason(&code).to_owned(), cx);
                    }
                }
            });
        });
        self.begin_transfer(key, id, what, Way::Down, task, cx);
    }

    pub(super) fn begin_transfer(
        &mut self,
        key: &PaneKey,
        id: Uuid,
        what: String,
        way: Way,
        task: Task<()>,
        cx: &mut Context<Self>,
    ) {
        if let Some(folder) = self.viewers.get_mut(key).and_then(|it| it.folder.as_mut()) {
            folder.transfers.push(Transfer {
                id,
                what,
                way,
                progress: Progress::default(),
                asks: None,
                _task: task,
            });
            cx.notify();
        }
    }

    fn note_downloaded(
        &mut self,
        source: SourceToken,
        what: &str,
        done: Downloaded,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = done.paths.first().cloned() else {
            return;
        };
        let title = match done.paths.as_slice() {
            // It can have got another name here.
            [one] => format!(
                "Saved {}",
                name_of(&one.file_name().unwrap_or_default().to_string_lossy())
            ),
            _ => format!("Saved {what}"),
        };
        let folder = path.parent().map(|it| it.to_string_lossy().into_owned());
        let lines = [folder, says_left_out(done.left_out)];
        let lines: Vec<_> = lines.into_iter().flatten().collect();
        self.note_saved(source, title, lines.join("\n"), path, cx);
    }

    /// Ask for files or folders of this computer, and upload them.
    pub(super) fn choose_uploads(
        &mut self,
        key: &PaneKey,
        directory: String,
        are_folders: bool,
        cx: &mut Context<Self>,
    ) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: !are_folders,
            directories: are_folders,
            multiple: true,
            prompt: Some("Upload".into()),
        });
        let key = key.clone();
        cx.spawn(async move |this, cx| {
            let paths = match chosen.await {
                Ok(Ok(Some(paths))) => paths,
                Ok(Err(error)) => {
                    let _ = this.update(cx, |this, cx| {
                        this.status = format!("The dialog for files did not open: {error}");
                        cx.notify();
                    });
                    return;
                }
                _ => return,
            };
            let _ = this.update(cx, |this, cx| {
                this.upload_files(&key, directory, paths, cx);
            });
        })
        .detach();
    }

    /// Upload the files that were copied in another program. False without any.
    pub(in crate::workspace::viewer) fn paste_into_folder(
        &mut self,
        key: &PaneKey,
        cx: &mut Context<Self>,
    ) -> bool {
        let directory = self.folder_path(key).map(str::to_owned);
        let Some(directory) = directory.filter(|_| self.can_upload(key)) else {
            return false;
        };
        let item = cx.read_from_clipboard();
        let entries = item.iter().flat_map(ClipboardItem::entries);
        let paths: Vec<PathBuf> = entries
            .filter_map(|entry| match entry {
                ClipboardEntry::ExternalPaths(paths) => Some(paths.paths().to_vec()),
                _ => None,
            })
            .flatten()
            .collect();
        if paths.is_empty() {
            return false;
        }
        self.upload_files(key, directory, paths, cx);
        true
    }

    /// Upload files and folders of this computer into `directory`.
    pub(super) fn upload_files(
        &mut self,
        key: &PaneKey,
        directory: String,
        paths: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.folder_link(key, cx).filter(|_| self.can_upload(key)) else {
            return;
        };
        let names = paths.iter().filter_map(|path| path.file_name());
        let names: Vec<_> = names.map(|name| name.to_string_lossy()).collect();
        if names.is_empty() {
            return;
        }
        let what = count(names.iter().map(|name| name.as_ref()), "items");
        let source = self.viewers[key].source;
        let lane = self.explorers.lanes.of(key.source_id(), true);
        let (id, pane, title) = (Uuid::new_v4(), key.clone(), what.clone());
        let folder = directory.clone();
        let task = cx.spawn(async move |this, cx| {
            let line = Line {
                owner: this.clone(),
                key: pane.clone(),
                id,
            };
            let result = carry_out(&line, link, lane, &folder, paths, cx).await;
            let _ = this.update(cx, |this, cx| {
                this.end_transfer(&pane, id, cx);
                let names = result.as_ref().map(|(done, _)| done.names.clone());
                this.show_arrived(&pane, &folder, names.unwrap_or_default(), cx);
                match result {
                    Ok((done, left_out)) => {
                        let into = name_of(&folder);
                        let (title, detail) = says_uploaded(&done, &title, &into, left_out);
                        match done.failed.is_empty() {
                            true => this.note_done(source, title, detail, cx),
                            false => this.note_unmoved(source, &title, detail, cx),
                        }
                    }
                    Err(code) if code == CANCELLED => {}
                    Err(code) => {
                        let title = says_failure(&title, &Way::Up(folder));
                        this.note_unmoved(source, &title, reason(&code).to_owned(), cx);
                    }
                }
            });
        });
        self.begin_transfer(key, id, what, Way::Up(directory), task, cx);
    }

    /// Show a folder as it is now wherever it is on display, and choose what
    /// has just come where the user has asked for it.
    fn show_arrived(
        &mut self,
        key: &PaneKey,
        directory: &str,
        names: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        for other in self.explorers_beside(key) {
            let folder = self.viewers.get_mut(&other);
            let folder = folder.and_then(|it| it.folder.as_mut());
            let Some(folder) = folder.filter(|folder| folder.directory == directory) else {
                continue;
            };
            if other == *key {
                folder.awaited = names.clone();
            }
            folder.refresh();
        }
        self.sync_viewers(cx);
        cx.notify();
    }

    fn answer_transfer(&mut self, key: &PaneKey, id: Uuid, answer: Answer, cx: &mut Context<Self>) {
        if let Some(question) = self.transfer(key, id).and_then(|it| it.asks.take()) {
            let _ = question.reply.send(answer);
        }
        cx.notify();
    }

    /// A line for each transfer of the explorer.
    pub(super) fn render_transfers(
        &self,
        key: &PaneKey,
        folder: &Folder,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let colors = &self.appearance;
        let line = |transfer: &Transfer| {
            let id = transfer.id;
            let button = |label: &'static str, name: String| {
                Button::new(SharedString::from(format!("{name}-{id}")))
                    .debug_selector(move || format!("folder-transfer-{name}"))
                    .xsmall()
                    .label(label)
            };
            let cancel = {
                let key = key.clone();
                let button = button("Cancel", "cancel".into()).ghost();
                button.on_click(cx.listener(move |this, _, _, cx| {
                    this.cancel_transfer(&key, id, cx);
                }))
            };
            let (says, answers) = match &transfer.asks {
                Some(question) => {
                    let into = match &transfer.way {
                        Way::Up(into) => called(into, &folder.directory),
                        _ => None,
                    };
                    (question.about.says(into.as_deref()), question.answers)
                }
                None => (transfer.says(), &[][..]),
            };
            let listed = transfer.asks.as_ref().and_then(|it| it.about.listed());
            let answers = answers.iter().enumerate().map(|(index, (label, answer))| {
                let (key, answer) = (key.clone(), *answer);
                let name = label.to_lowercase().replace(' ', "-");
                let is_last = index + 1 == answers.len();
                button(label, name)
                    .when(is_last, |button| button.primary())
                    .when(!is_last, |button| button.outline())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.answer_transfer(&key, id, answer, cx);
                    }))
            });
            div()
                .debug_selector(|| "folder-transfer".into())
                .flex()
                .flex_none()
                .flex_col()
                .gap_1()
                .px_2()
                .py_1()
                .text_size(chrome_rems(11.))
                .text_color(rgb(colors.text))
                .edged_subtle(colors, Relief::Etched, Sides::TOP)
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .child(div().flex_1().min_w(chrome_rems(140.)).child(says))
                        .child(cancel)
                        .children(answers),
                )
                .children(listed.map(|paths| {
                    let rows = paths.len();
                    // Long ones often differ only at their ends.
                    let row = move |at: usize| {
                        let name = hosts::display(&paths[at]);
                        div()
                            .id(at)
                            .debug_selector(move || format!("folder-transfer-taken-{at}"))
                            .h(chrome_rems(LISTED_ROW))
                            .truncate()
                            .text_ellipsis_start()
                            .child(name.clone())
                            .tooltip(whole(name))
                    };
                    let list = uniform_list(
                        SharedString::from(format!("taken-{id}")),
                        rows,
                        move |range, _, _| range.map(&row).collect(),
                    );
                    div()
                        .debug_selector(|| "folder-transfer-taken".into())
                        .w_full()
                        .h(chrome_rems(LISTED_ROW * rows.min(LISTED_ROWS) as f32))
                        .text_color(rgb(colors.secondary))
                        .child(list.size_full())
                }))
                .when(transfer.asks.is_none(), |line| {
                    let bar = Bar::new(SharedString::from(format!("progress-{id}")));
                    line.child(bar.h(px(3.)).value(f32::from(transfer.progress.percent())))
                })
                .into_any_element()
        };
        folder.transfers.iter().map(line).collect()
    }
}

/// The line of a transfer, where it asks and shows how far it is.
struct Line {
    owner: WeakEntity<Workspace>,
    key: PaneKey,
    id: Uuid,
}

/// Look at what is to be uploaded and at what is there, ask what needs to be
/// asked, and upload it. Returns what was left out as well.
async fn carry_out(
    line: &Line,
    link: Link,
    lane: Arc<Mutex<()>>,
    directory: &str,
    paths: Vec<PathBuf>,
    cx: &mut AsyncApp,
) -> Result<(Uploaded, u64), String> {
    let all: Chosen = cx.background_spawn(async move { chosen(&paths) }).await;
    if all.incomplete {
        return Err("incomplete".into());
    }
    if all.files() > MANY_FILES || all.size() > MANY_BYTES {
        let about = About::Much {
            files: all.files(),
            bytes: all.size(),
        };
        line.ask(about, &[("Upload", Answer::Go)], cx).await?;
    }
    let (all, directory) = (Arc::new(all), Arc::<str>::from(directory));
    let taken = {
        let (link, directory, all) = (link.clone(), directory.clone(), all.clone());
        let job = async move { look(&link, &directory, &all).await };
        cx.background_spawn(job).await?
    };
    let mut there: Vec<_> = taken.files.keys().cloned().collect();
    there.sort();
    let mut decision = Decision::Skip;
    if !there.is_empty() {
        let about = About::Taken {
            paths: there.into(),
            all: all.files(),
        };
        if let Answer::Files(answer) = line.ask(about, TAKEN, cx).await? {
            decision = answer;
        }
    }
    let (report, progress) = watch::channel(Progress::default());
    let left_out = all.left_out;
    let job = cx.background_spawn(async move {
        let _turn = lane.lock().await;
        upload(&link, &directory, &all, &taken, decision, &report).await
    });
    let done = watched(&line.owner, &line.key, line.id, job, progress, cx).await?;
    Ok((done, left_out))
}

impl Line {
    /// Put a question into the line, and wait for the answer.
    async fn ask(
        &self,
        about: About,
        answers: &'static [(&'static str, Answer)],
        cx: &mut AsyncApp,
    ) -> Result<Answer, String> {
        let (reply, answer) = oneshot::channel();
        let _ = self.owner.update(cx, |this, cx| {
            if let Some(transfer) = this.transfer(&self.key, self.id) {
                transfer.asks = Some(Question {
                    about,
                    answers,
                    reply,
                });
                cx.notify();
            }
        });
        answer.await.map_err(|_| CANCELLED.to_owned())
    }
}

/// Wait for a job, and show how far it is.
pub(super) async fn watched<T>(
    owner: &WeakEntity<Workspace>,
    key: &PaneKey,
    id: Uuid,
    job: impl Future<Output = T>,
    progress: watch::Receiver<Progress>,
    cx: &mut AsyncApp,
) -> T {
    let mut job = std::pin::pin!(job);
    loop {
        let look = cx.background_executor().timer(LOOKS);
        tokio::select! {
            biased;
            result = job.as_mut() => return result,
            _ = look => {}
        }
        let now = *progress.borrow();
        let _ = owner.update(cx, |this, cx| {
            if let Some(transfer) = this.transfer(key, id).filter(|it| it.progress != now) {
                transfer.progress = now;
                cx.notify();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{called, says_progress, says_uploaded, About, Progress, Uploaded};

    #[test]
    fn a_question_names_the_files_and_the_folder() {
        for (taken, all, folder, expected) in [
            (1, 4, None, "1 is already here"),
            (2, 2, Some("docs"), "All 2 files are already in docs: 1, 2"),
            (5, 9, Some("docs"), "5 of 9 files are already in docs"),
        ] {
            let paths: Vec<_> = (1..=taken).map(|n| format!("{n}")).collect();
            let about = About::Taken {
                paths: paths.into(),
                all,
            };
            assert_eq!(about.says(folder), expected);
            // All of them are to be seen before one is replaced.
            assert_eq!(about.listed().map_or(0, |it| it.len()) == taken, taken > 3);
        }
        let about = About::Much {
            files: 700,
            bytes: 2048,
        };
        assert_eq!(about.says(None), "Upload 700 files (2.0 KB) here?");
        for (directory, shown, name) in [
            ("/srv/app", "/srv/app", None),
            ("/srv/app/docs", "/srv/app", Some("docs")),
            ("/srv/app/docs", "/", Some("srv/app/docs")),
            ("/srv/app/docs", "/srv/application", Some("/srv/app/docs")),
            ("/srv", "/srv/app", Some("/srv")),
        ] {
            assert_eq!(called(directory, shown).as_deref(), name);
        }
    }

    #[test]
    fn the_end_of_an_upload_says_what_is_missing() {
        let says = |done: &Uploaded, left_out| {
            let (title, detail) = says_uploaded(done, "docs", "srv", left_out);
            format!("{title}|{detail}")
        };
        let mut done = Uploaded {
            skipped: 2,
            ..Default::default()
        };
        assert_eq!(
            says(&done, 0),
            "Nothing was uploaded to srv|2 files skipped"
        );
        done = Uploaded {
            names: vec!["docs".into()],
            ..Default::default()
        };
        assert_eq!(says(&done, 0), "Uploaded docs to srv|");
        done.files = 3;
        assert_eq!(says(&done, 0), "Uploaded 3 files to srv|");
        done.skipped = 1;
        done.failed = vec![("docs/a".into(), "exists".into())];
        assert_eq!(
            says(&done, 2),
            "Not everything was uploaded to srv|1 file skipped\n\
             2 links or special files left out\ndocs/a: Something else has this name"
        );
    }

    #[test]
    fn a_line_counts_files_once_it_knows_them() {
        let mut now = Progress::default();
        assert_eq!(says_progress("Uploading a", &now), "Uploading a…");
        now.files = 1;
        now.bytes = 200;
        now.bytes_done = 100;
        assert_eq!(says_progress("Uploading a", &now), "Uploading a · 45%");
        now.files = 4;
        now.files_done = 4;
        now.bytes_done = 200;
        assert_eq!(
            says_progress("Uploading a", &now),
            "Uploading a · file 4 of 4 · 100%"
        );
    }
}
