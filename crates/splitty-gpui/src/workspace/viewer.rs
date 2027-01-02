//! Viewer panes: a file of the pane's host or a text the service keeps, shown
//! in place of a terminal. The document is read while its pane is shown and
//! read again when it changes. Nothing in it is run or loaded, except in a
//! trusted HTML document, which runs apart from the window ([`running`]), and a
//! link is followed only by a click of the user ([`links`]).
mod changes;
mod checkout;
pub(super) use checkout::{no_branches, Asked, Start, Starts};
mod diff;
pub(super) use diff::line_counts;
mod edit;
pub(super) mod find;
mod folder;
mod links;
pub(super) use edit::{save_all, Edits, SaveAt, Unsaved, SAVE_ANSWERS};
pub(crate) use folder::EntryDrag;
pub(super) use folder::{into_folder, Ended, Explorers};
pub(super) use links::AwaitedPlace;
mod trust;
pub(super) use trust::HtmlTrust;
mod notes;
mod page;
mod pictures;
mod preview;
mod ranges;
mod running;
mod selection;
mod syntax;
use super::picture::{natural, take, take_menu, File, Shows, Take, Taken, Viewer};
use super::*;
use changes::Mode;
use gpui_kit::base::text::{TextView, TextViewState, TextViewStyle};
use gpui_kit::component::menu::ContextMenuExt as _;
pub(super) use page::{allow_pages_through, PagePane};
use splitty_client_core::document::changes::Fork;
use splitty_client_core::external_links::{LinkedFile, Place};
use splitty_client_core::native_workspace::{ViewerContent, ViewerUpdate};
use splitty_client_core::workspace::{diff::Standing, ViewerSource};

/// How often a shown file is asked whether it changed.
const REREAD: Duration = Duration::from_secs(2);
/// After this long without an answer a read is asked again.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(30);
/// The largest document that is rendered instead of shown as its source.
const RENDER_LIMIT: usize = 2 * 1024 * 1024;
/// A document whose first bytes hold a NUL is not shown as text.
const TEXT_PROBE: usize = 8 * 1024;
const HEADER_HEIGHT: f32 = 26.;
const SOURCE_TEXT: f32 = 12.;
const SOURCE_LINE: f32 = 18.;

enum Shown {
    Pdf(preview::PdfPage),
    Media(usize),
    /// Rendered Markdown, with its source lines for the other view.
    Markdown {
        view: Entity<TextViewState>,
        lines: Arc<Vec<SharedString>>,
    },
    Text(Arc<Vec<SharedString>>),
    Image(Arc<Image>),
    /// Neither text nor a known image: its size only.
    Binary(usize),
}

pub(super) struct ViewerPane {
    folder: Option<Box<folder::Folder>>,
    /// A device or FIFO must not flip into a folder on every file poll.
    folder_rejected: bool,
    /// Raw bytes of the version in view, including encodings lost on display.
    original: Option<Arc<[u8]>>,
    download: Option<folder::Download>,
    source: SourceToken,
    /// The record's revision the last read was asked for.
    revision: u64,
    version: Option<String>,
    shown: Option<Shown>,
    diff: Option<diff::View>,
    seen: diff::Seen,
    changes: changes::FileChanges,
    /// What the marks of a folder begin with, if it is not the last commit.
    start: Option<Fork>,
    /// Where the checkout of the shown folder stands, as last heard.
    standing: Option<Standing>,
    /// The user prefers to see what has changed, where something has.
    show_changes: bool,
    assets: trust::Assets,
    trust_folder: Option<String>,
    failure: Option<String>,
    reading: bool,
    last_read: Option<Instant>,
    show_source: bool,
    scroll: UniformListScrollHandle,
    /// The document's text, when it is one: what annotations are anchored in.
    text: Option<Arc<str>>,
    notes_open: bool,
    input: Option<Entity<gpui_kit::component::input::TextareaState>>,
    /// The text a suggested change puts in place of its passage.
    replacement: Option<Entity<gpui_kit::component::input::TextareaState>>,
    suggesting: bool,
    /// The thread chosen in the list or by its mark.
    chosen: Option<String>,
    _input_events: Vec<Subscription>,
    _view_events: Option<Subscription>,
    /// The syntax colors of the source lines, once they are worked out.
    syntax: Option<Arc<Vec<syntax::LineSpans>>>,
    syntax_task: Option<gpui::Task<()>>,
    /// The longest source line: it gives the source view its width.
    widest: usize,
    /// What the button was pressed on in the rendered view.
    press: Option<links::Press>,
    /// The pending read of the selection the rendered view has painted.
    passage_task: Option<gpui::Task<()>>,
    /// The thread the field replies to.
    reply_to: Option<String>,
    /// The chosen lines of the source view, from 0, both included.
    lines: Option<(usize, usize)>,
    selection: selection::Selection,
    /// The passage last selected in the rendered view.
    passage: Option<splitty_client_core::annotations::AnnotationTarget>,
    /// Why what is selected there is no passage.
    unplaced: Option<splitty_client_core::annotations::html::NoPassage>,
    anchors: Option<notes::AnchorCache>,
    /// The service's anchors for a version of the document, and what they
    /// were last asked for.
    answered: Option<notes::Answered>,
    asked: Option<notes::Asked>,
    /// A review asked of the service, for what it is to do.
    reviewing: Option<(u64, notes::ReviewPurpose)>,
    marks_dirty: bool,
    /// The marks in the document are off, but for the chosen thread.
    marks_hidden: bool,
    /// Resolved threads are marked too.
    resolved_marks: bool,
    /// The ways to hand the review over are listed.
    sending: bool,
    /// The wait for a review seen first, with the document version shown then.
    wait_seen: Option<(String, Option<String>)>,
    answering: Option<notes::Answering>,
    /// The document that the pane has read last. Its record can name another
    /// one already.
    name: Option<String>,
    /// It is HTML, which may have scripts, whether or not it is rendered.
    html: bool,
    /// The document with its scripts running.
    running: Option<running::Running>,
    choice: running::Choice,
    pictures: pictures::Pictures,
}
impl ViewerPane {
    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn fixture_text(&self) -> Option<&str> {
        self.text.as_deref()
    }

    /// The document whose content is shown, also in the preview of a folder.
    pub(super) fn shown_name(&self) -> Option<&str> {
        self.shown.as_ref().and(self.name.as_deref())
    }

    /// The same document on another connection of its host. It is read again
    /// and changes only if the file has. The lost one answers nothing more.
    fn rejoin(&mut self, source: SourceToken) {
        self.revoke_html();
        self.source = source;
        self.download = None;
        self.folder_rejected = false;
        if matches!(self.shown, Some(Shown::Media(_))) {
            self.running = None;
            self.shown = None;
            self.choice = Default::default();
            self.version = None;
        }
        self.changes.reset();
        self.reading = false;
        self.last_read = None;
        self.asked = None;
        self.reviewing = None;
        self.answering = None;
    }

    /// The pane with its document still to be read. What the user has chosen
    /// for its marks stays.
    fn renewed(&mut self, source: SourceToken) -> Self {
        Self {
            start: self.start.take(),
            ..Self::new(source)
        }
    }

    fn new(source: SourceToken) -> Self {
        Self {
            source,
            folder: None,
            folder_rejected: false,
            original: None,
            download: None,
            revision: 0,
            version: None,
            shown: None,
            diff: None,
            seen: Default::default(),
            changes: Default::default(),
            start: None,
            standing: None,
            show_changes: false,
            assets: Default::default(),
            trust_folder: None,
            failure: None,
            reading: false,
            last_read: None,
            show_source: false,
            scroll: UniformListScrollHandle::new(),
            text: None,
            notes_open: false,
            input: None,
            replacement: None,
            suggesting: false,
            chosen: None,
            _input_events: Vec::new(),
            _view_events: None,
            syntax: None,
            syntax_task: None,
            widest: 0,
            press: None,
            passage_task: None,
            reply_to: None,
            lines: None,
            selection: Default::default(),
            passage: None,
            unplaced: None,
            anchors: None,
            answered: None,
            asked: None,
            reviewing: None,
            marks_dirty: false,
            marks_hidden: false,
            resolved_marks: false,
            sending: false,
            wait_seen: None,
            answering: None,
            name: None,
            html: false,
            running: None,
            choice: Default::default(),
            pictures: Default::default(),
        }
    }
}

/// What a document is named and how its record asks to show it.
struct Described {
    name: String,
    file: bool,
    markdown_text: bool,
}

/// `picture` is the place of the file in view among several.
fn describe(source: &ViewerSource, picture: usize) -> Described {
    match source {
        ViewerSource::File { path, .. } => Described {
            name: source.files().nth(picture).unwrap_or(path).to_owned(),
            file: true,
            markdown_text: false,
        },
        ViewerSource::Text { title, format, .. } => Described {
            name: title.clone(),
            file: false,
            // Markdown is the only format a text names.
            markdown_text: format.is_some(),
        },
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Kind {
    Markdown,
    /// HTML, rendered as inertly as Markdown.
    Html,
    Text,
    Image(ImageFormat),
    Binary,
}

fn extension(name: &str) -> String {
    name.rsplit(['/', '\\'])
        .next()
        .and_then(|name| name.rsplit_once('.'))
        .map(|(_, extension)| extension.to_ascii_lowercase())
        .unwrap_or_default()
}

fn is_html(name: &str) -> bool {
    matches!(extension(name).as_str(), "html" | "htm")
}

/// An HTML document without the words of its titles, which a browser does not
/// show in it either. All others keep their place and their line.
fn without_titles(html: &str) -> String {
    const TITLE: &str = "<title";
    let lower = html.to_ascii_lowercase();
    let mut shown = String::with_capacity(html.len());
    for (start, _) in lower.match_indices(TITLE) {
        let rest = &lower[start + TITLE.len()..];
        if !rest.starts_with(['>', ' ', '\t', '\r', '\n']) {
            continue;
        }
        let after = |from: usize, end| lower[from..].find(end).map(|at| from + at);
        let Some(words) = after(start, '>').map(|at| at + 1) else {
            break;
        };
        let Some(end) = after(words, '<').filter(|end| lower[*end..].starts_with("</title")) else {
            continue;
        };
        shown.push_str(&html[shown.len()..words]);
        let blank = |byte| if byte == b'\n' { '\n' } else { ' ' };
        shown.extend(html[words..end].bytes().map(blank));
    }
    shown.push_str(&html[shown.len()..]);
    shown
}

/// How a document is shown, by its name and its first bytes.
fn classify(name: &str, file: bool, markdown_text: bool, bytes: &[u8]) -> Kind {
    let extension = extension(name);
    if file {
        let image = match extension.as_str() {
            "png" => Some(ImageFormat::Png),
            "jpg" | "jpeg" => Some(ImageFormat::Jpeg),
            "gif" => Some(ImageFormat::Gif),
            "webp" => Some(ImageFormat::Webp),
            "svg" => Some(ImageFormat::Svg),
            _ => None,
        };
        if let Some(format) = image {
            return Kind::Image(format);
        }
    }
    if bytes[..bytes.len().min(TEXT_PROBE)].contains(&0) {
        return Kind::Binary;
    }
    let rendered = if file {
        match extension.as_str() {
            "md" | "markdown" | "mdown" => Some(Kind::Markdown),
            _ if is_html(name) => Some(Kind::Html),
            _ => None,
        }
    } else {
        markdown_text.then_some(Kind::Markdown)
    };
    rendered
        .filter(|_| bytes.len() <= RENDER_LIMIT)
        .unwrap_or(Kind::Text)
}

fn source_lines(text: &str) -> Arc<Vec<SharedString>> {
    Arc::new(
        text.lines()
            .map(|line| SharedString::from(line.replace('\t', "    ")))
            .collect(),
    )
}

/// The picture of this pane is over the whole window.
pub(super) struct OpenPicture {
    pane: PaneKey,
    /// Its place among the pane's pictures.
    at: usize,
    image: Arc<Image>,
    /// The name of the file `image` is from. The pane can be further.
    name: Option<String>,
    viewer: Viewer,
}

fn whole(image: &Image) -> File {
    use futures::FutureExt as _;
    Task::ready(Some(Arc::new(image.bytes.clone()))).shared()
}

impl Shows for Workspace {
    fn viewer(&mut self) -> Option<&mut Viewer> {
        self.picture.as_mut().map(|open| &mut open.viewer)
    }

    fn picture_place(&self, _: &App) -> Option<(usize, usize)> {
        let pane = &self.picture.as_ref()?.pane;
        self.viewers.get(pane)?.pictures.place()
    }

    fn picture_source(&mut self, _: &mut Context<Self>) -> Option<(String, File)> {
        let open = self.picture.as_ref()?;
        let name = open.name.clone().unwrap_or_else(|| "picture".into());
        Some((name, whole(&open.image)))
    }

    fn has_picture_source(&self) -> bool {
        self.picture.is_some()
    }

    fn picture_taken(&mut self, taken: Taken, cx: &mut Context<Self>) {
        self.note_taken_picture(taken, cx);
    }

    fn turn_picture(&mut self, forward: bool, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(pane) = self.picture.as_ref().map(|open| open.pane.clone()) {
            self.turn_viewer(&pane, forward, cx);
        }
    }

    fn close_picture(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.picture = None;
        cx.notify();
    }
}

impl Workspace {
    /// Show a file that somebody names in `pane`, as `splitty open` does there.
    /// `file` tells which one it is from `folder`, where an agent works, or else
    /// from the folder of the terminal. Whether it is a file.
    pub(super) fn open_file(
        &mut self,
        source: SourceToken,
        pane: &str,
        folder: Option<String>,
        file: impl FnOnce(Option<&str>) -> Option<LinkedFile>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(model) = self.model_for_source(source.source_id()) else {
            return false;
        };
        let folder = folder.or_else(|| super::transfer::pane_cwd(model, pane));
        let Some((file, screen)) = file(folder.as_deref()).zip(model.screen_for(pane)) else {
            return false;
        };
        let screen = screen.to_owned();
        let command = Command::OpenFile {
            tab: FileTab::Shown,
            screen: screen.clone(),
            pane: pane.to_owned(),
            path: file.path.clone(),
        };
        self.await_place(source, &screen, file, cx);
        // The user has asked for it: what was typed before does not hold it back.
        self.presence.wrote();
        self.send_captured(source, command, cx);
        true
    }

    /// Whether a pane shows what it is about, or why it cannot.
    pub(super) fn has_been_read(&self, pane: &PaneKey) -> bool {
        self.viewers.get(pane).is_none_or(|entry| {
            entry.folder.is_some() || entry.shown.is_some() || entry.failure.is_some()
        })
    }

    /// Saves or copies the picture of a pane without opening it.
    fn take_viewer_picture(
        &mut self,
        name: Option<String>,
        image: &Image,
        what: Take,
        cx: &mut Context<Self>,
    ) {
        let name = name.unwrap_or_else(|| "picture".into());
        let work = take(name, whole(image), what, cx);
        cx.spawn(async move |this, cx| {
            if let Some(taken) = work.await {
                let _ = this.update(cx, |this, cx| this.note_taken_picture(taken, cx));
            }
        })
        .detach();
    }

    fn open_viewer_picture(
        &mut self,
        pane: &PaneKey,
        image: &Arc<Image>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The pane has painted it, so it is decoded.
        let Some(decoded) = image.clone().get_render_image(window, cx) else {
            return;
        };
        let size = natural(&decoded, window);
        let entry = self.viewers.get(pane);
        self.picture = Some(OpenPicture {
            pane: pane.clone(),
            at: entry.map_or(0, |entry| entry.pictures.at),
            image: image.clone(),
            name: entry.and_then(|entry| entry.copy_name().or_else(|| entry.pictures.name())),
            viewer: Viewer::new(decoded, size, window),
        });
        cx.notify();
    }

    pub(super) fn viewer_picture_key(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let taken = self.picture_key(key, window, cx);
        if taken {
            cx.stop_propagation();
            window.prevent_default();
        }
        taken
    }

    /// The picture follows its file like the pane does, and goes with it.
    pub(super) fn render_viewer_picture(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let open = self.picture.as_ref()?;
        let shown = self
            .selected_model()
            .filter(|_| self.destination == Destination::Screens)
            .is_some_and(|model| {
                let mut panes = model.displayed_panes().into_iter();
                panes.any(|pane| model.pane_key(&pane) == open.pane)
            });
        let entry = self.viewers.get(&open.pane).filter(|_| shown);
        let at = entry.map_or(open.at, |entry| entry.pictures.at);
        let name = entry.and_then(|entry| entry.copy_name().or_else(|| entry.pictures.name()));
        let broken = entry.and_then(|entry| entry.pictures.broken.get());
        let now = match entry.map(|entry| (&entry.shown, &entry.failure)) {
            Some((Some(Shown::Image(now)), _)) if broken != Some(now.id()) => Some(now.clone()),
            // The user has gone on to one that is still being read.
            Some((None, None)) if at != open.at => None,
            _ => {
                self.picture = None;
                return None;
            }
        };
        let is_same = now
            .as_ref()
            .is_some_and(|now| Arc::ptr_eq(now, &open.image));
        // Until the new one is decoded the old one stays.
        let decoded = now.filter(|_| !is_same).and_then(|now| {
            let decoded = now.clone().use_render_image(window, cx)?;
            Some((now, decoded))
        });
        let open = self.picture.as_mut().expect("looked up above");
        match decoded {
            Some((now, decoded)) => {
                let size = natural(&decoded, window);
                if at == open.at {
                    open.viewer.view.replace(size);
                    open.viewer.image = decoded;
                } else {
                    open.viewer = Viewer::new(decoded, size, window);
                }
                (open.image, open.at, open.name) = (now, at, name);
            }
            None => open.viewer.loading = !is_same && at != open.at,
        }
        self.picture_viewer(window, cx)
    }

    /// The viewer record of a pane of the shown Screen.
    fn viewer_source(&self, pane: &str) -> Option<ViewerSource> {
        self.selected_model()?
            .snapshot()?
            .panes
            .values()
            .find(|entry| entry.id.as_str() == pane)?
            .viewer
            .as_ref()
            .map(|viewer| viewer.source.clone())
    }

    pub(super) fn is_viewer_pane(&self, pane: &str) -> bool {
        self.viewer_source(pane).is_some()
    }

    /// Ask for the documents of the shown viewer panes that are due: never
    /// read, reopened by a newer record, or a file last asked a while ago.
    pub(super) fn sync_viewers(&mut self, cx: &mut Context<Self>) {
        if self
            .viewer_bar
            .as_ref()
            .is_some_and(|bar| self.viewer_record(&bar.key).is_none())
        {
            self.clear_field(cx);
        }
        let visible = self.notification_window_visible;
        let mut due = Vec::new();
        let mut live = HashSet::new();
        if let Some(model) = self.selected_model() {
            let source = model.source_token();
            let ready = self.execution_token(source.source_id()) == Some(source);
            if let Some(screen) = model.snapshot() {
                for pane in model.displayed_panes() {
                    let Some(record) = screen
                        .panes
                        .values()
                        .find(|entry| entry.id.as_str() == pane)
                        .and_then(|entry| entry.viewer.as_ref())
                    else {
                        continue;
                    };
                    if record.source.page_address().is_some() {
                        // The window loads it instead of reading it.
                        continue;
                    }
                    let key = model.pane_key(&pane);
                    live.insert(key.clone());
                    if ready && self.destination == Destination::Screens {
                        let entry = self.viewers.get(&key);
                        let is_known = entry.is_some_and(|it| it.pictures.are(&record.source));
                        let files = record.source.files().map(str::to_owned);
                        let others = (!is_known).then(|| files.collect::<Vec<_>>());
                        due.push((
                            key,
                            source,
                            record.revision,
                            model.ranges_supported(),
                            record
                                .source
                                .files()
                                .next()
                                .and_then(splitty_client_core::workspace::viewer_media_type)
                                .is_some(),
                            matches!(record.source, ViewerSource::File { .. }),
                            others,
                        ));
                    }
                }
            }
        }
        let mut cut_off = Vec::new();
        if let Some(model) = &self.model {
            for (key, entry) in &mut self.viewers {
                let source = model.source(key.source_id());
                let there = source.filter(|s| s.screen_for(key.pane_id()).is_some());
                let now = there.map(SourceWorkspace::source_token);
                if let Some(now) = now.filter(|now| *now != entry.source) {
                    if let Some(folder) = &entry.folder {
                        let running = folder.transfers_cut_off();
                        cut_off.extend(running.map(|title| (now, title)));
                        entry.pictures.forget(cx);
                        *entry = entry.renewed(now);
                    } else {
                        entry.rejoin(now);
                    }
                }
            }
        }
        for (source, title) in cut_off {
            self.note_cut_off(source, title, cx);
        }
        // A pane that left the window takes its document with it.
        let known: Vec<_> = self.viewers.keys().cloned().collect();
        for key in known {
            let kept = live.contains(&key)
                || self.model_for_source(key.source_id()).is_some_and(|model| {
                    model.screen_for(key.pane_id()).is_some()
                        && self.viewers[&key].source == model.source_token()
                });
            if !kept {
                if let Some(mut entry) = self.viewers.remove(&key) {
                    entry.pictures.forget(cx);
                }
            }
        }
        for key in &live {
            self.refresh_viewer_notes(key, cx);
        }
        let now = cx.background_executor().now();
        let one_by_one = self
            .selected_model()
            .is_some_and(|model| model.html_files_supported());
        let shown: Vec<_> = due.iter().map(|due| due.0.clone()).collect();
        for (key, source, revision, ranged, media, file, others) in due {
            let entry = self
                .viewers
                .entry(key.clone())
                .or_insert_with(|| ViewerPane::new(source));
            if entry.folder.is_some() && (revision != entry.revision || others.is_some()) {
                entry.pictures.forget(cx);
                *entry = entry.renewed(source);
            }
            if let Some(folder) = entry.folder.as_mut() {
                if visible {
                    folder.send_pending(
                        &key,
                        source,
                        entry.version.as_deref(),
                        ranged,
                        &self.commands,
                        cx,
                    );
                }
                continue;
            }
            if let Some(files) = others {
                entry.follow_files(files, cx);
            }
            let waited = entry.last_read.map(|at| now.saturating_duration_since(at));
            let wanted = match waited {
                None => true,
                // Nothing that is read ahead holds up what was opened again.
                Some(waited) if entry.reading => {
                    let is_newer = entry.pictures.reads_ahead() && revision > entry.revision;
                    is_newer || waited >= ANSWER_TIMEOUT
                }
                Some(_) => {
                    let is_due = entry.rereads_at().is_some_and(|at| now >= at);
                    revision > entry.revision || (file && is_due)
                }
            };
            let is_settled = entry.shown.is_some() || entry.failure.is_some();
            let ahead = entry.pictures.ahead();
            let ahead = ahead.filter(|_| !wanted && !entry.reading && is_settled);
            // A slow host may already be due for the next poll by the time
            // the file arrives. Fetch its assets before polling it again.
            let assets = if visible
                && file
                && revision == entry.revision
                && !entry.reading
                && ahead.is_none()
            {
                entry.asset_request(&self.html_trust, one_by_one, now)
            } else {
                None
            };
            if !visible || (!wanted && ahead.is_none() && assets.is_none()) {
                continue;
            }
            if entry.reading {
                entry.pictures.miss();
            }
            let picture = ahead.unwrap_or(entry.pictures.at);
            let known = assets
                .as_ref()
                .and_then(|request| entry.assets.known_version(request));
            let command = Command::ReadViewer {
                browse: None,
                html_assets: assets.clone().map(Box::new),
                media: media.then(|| {
                    Box::new(splitty_client_core::document::MediaPosition::inspect(
                        ranged,
                    ))
                }),
                pane: key.pane_id().to_owned(),
                picture,
                // A newer record is read whatever version the file has.
                if_version: known.or_else(|| {
                    entry.version.clone().filter(|_| {
                        assets.is_none()
                            && ahead.is_none()
                            && revision == entry.revision
                            && entry.shown.is_some()
                    })
                }),
            };
            if self
                .commands
                .try_send(WorkerCommand::new(source, command))
                .is_ok()
            {
                let entry = self.viewers.get_mut(&key).expect("entry inserted");
                entry.reading = true;
                entry.assets.pending = assets.map(Into::into);
                entry.pictures.asked = picture;
                if ahead.is_none() {
                    if revision != entry.revision {
                        if matches!(entry.shown, Some(Shown::Media(_))) {
                            entry.clear_preview(cx);
                        }
                        entry.folder_rejected = false;
                    }
                    entry.revision = revision;
                    entry.last_read = Some(now);
                }
                cx.notify();
            }
        }
        for key in shown.iter().filter(|_| visible) {
            self.ask_changes(key, cx);
        }
        self.note_files();
    }

    pub(super) fn viewer_update(&mut self, update: ViewerUpdate, cx: &mut Context<Self>) {
        let Some(model) = self.model_for_source(update.source.source_id()) else {
            return;
        };
        if model.source_token() != update.source {
            return;
        }
        let key = model.pane_key(&update.pane);
        let viewer = model
            .screen_for(&update.pane)
            .and_then(|screen| model.screen(screen))
            .and_then(|screen| screen.snapshot())
            .and_then(|screen| {
                screen
                    .panes
                    .values()
                    .find(|entry| entry.id.as_str() == update.pane)
            })
            .and_then(|entry| entry.viewer.as_ref());
        let can_browse = model.folders_supported();
        let can_load_assets = self.execution_token(key.source_id()) == Some(update.source)
            && model.html_assets_supported();
        let one_by_one = model.html_files_supported();
        let revision = viewer.map(|viewer| viewer.revision);
        let in_view = self.viewers.get(&key).map_or(0, |entry| entry.pictures.at);
        let is_diff = viewer.is_some_and(|viewer| viewer.source.is_diff());
        let mut described = viewer.map(|viewer| describe(&viewer.source, in_view));
        let wait = self.viewer_wait(&key).map(|(id, _)| id);
        self.keep_home(key.source_id(), &update.content);
        let Some(entry) = self
            .viewers
            .get_mut(&key)
            .filter(|entry| entry.source == update.source)
        else {
            return;
        };
        let content = match update.content {
            ViewerContent::Changes { id, result } => {
                if entry.accept_changes(id, result, cx) {
                    self.sync_viewers(cx);
                    cx.notify();
                }
                return;
            }
            ViewerContent::Folder { id, result } => {
                if revision != Some(entry.revision) {
                    return;
                }
                let (name, document) = match entry.accept_folder(id, result, cx) {
                    Some(folder::Reply::Document(name, document)) => (name, document),
                    Some(folder::Reply::Recording(name, size, version)) => {
                        entry.show_recording(name, size, version);
                        return cx.notify();
                    }
                    Some(folder::Reply::OpenFile(path)) => {
                        self.open_folder_file(&key, path, FileTab::Shown, cx);
                        return self.sync_viewers(cx);
                    }
                    Some(folder::Reply::Handled) => return self.sync_viewers(cx),
                    None => return,
                };
                described = Some(Described {
                    name,
                    file: true,
                    markdown_text: false,
                });
                ViewerContent::Document {
                    version: document.version().to_owned(),
                    bytes: Arc::from(document.bytes()),
                }
            }
            _ if entry.folder.is_some() => return,
            other => other,
        };
        if let ViewerContent::HtmlAssets { request, result } = content {
            if !entry
                .assets
                .pending
                .as_ref()
                .is_some_and(|pending| pending.is(&request))
            {
                return;
            }
            entry.reading = false;
            entry.assets.pending = None;
            if can_load_assets
                && revision == Some(entry.revision)
                && entry.version.as_deref() == Some(request.document_version.as_str())
                && entry.name.as_deref() == Some(request.document.as_str())
                && described
                    .as_ref()
                    .is_some_and(|d| d.file && d.name == request.document)
                && self.html_trust.root(entry.source, &request.document)
                    == Some(request.root.as_str())
            {
                let result = result.as_ref().map_err(String::as_str).cloned();
                if matches!(result, Err("changed")) {
                    // A concurrent write is not a failed grant. Request the
                    // latest HTML even when only a stylesheet has changed.
                    entry.assets = entry.assets.renewed();
                    entry.version = None;
                    entry.last_read = None;
                } else {
                    entry.accept_assets(&request, one_by_one, result, cx);
                    // The next file need not wait for the next tick.
                    self.sync_viewers(cx);
                }
            }
            return cx.notify();
        }
        entry.reading &= entry.pictures.asked != update.picture;
        if update.picture != in_view {
            entry.pictures.arrives(update.picture, content, cx);
            return cx.notify();
        }
        if revision.is_some_and(|revision| revision > entry.revision) {
            // The record has moved on since the question, maybe to another
            // file. It is read next.
            return cx.notify();
        }
        let name = described.as_ref().map(|it| it.name.clone());
        if entry.name != name {
            entry.trust_folder = None;
            entry.assets = Default::default();
            entry.changes.reset();
        }
        entry.name = name;
        if matches!(
            content,
            ViewerContent::Document { .. } | ViewerContent::Media { .. }
        ) {
            entry.folder_rejected = false;
        }
        match content {
            ViewerContent::Folder { .. }
            | ViewerContent::Changes { .. }
            | ViewerContent::HtmlAssets { .. } => unreachable!(),
            ViewerContent::Media {
                offset,
                size,
                chunk,
            } => {
                if offset == 0 {
                    if let Some(name) = entry.name.clone() {
                        entry.show_recording(name, size, chunk.version().into());
                    }
                }
                return cx.notify();
            }
            ViewerContent::Unchanged => entry.is_unchanged(cx),
            // The service still reads what the user has leafed past. It is asked
            // again like a file that may have changed.
            ViewerContent::Failed { code, .. }
                if code == "busy" && entry.pictures.place().is_some() => {}
            // A metadata poll shares the host's read slots with the player.
            ViewerContent::Failed { code, .. }
                if matches!(code.as_str(), "busy" | "not_sent")
                    && matches!(entry.shown, Some(Shown::Media(_))) => {}
            ViewerContent::Failed { code, error } => {
                entry.original = None;
                if code == "not_a_file"
                    && can_browse
                    && !entry.folder_rejected
                    && entry.pictures.place().is_none()
                    && described.as_ref().is_some_and(|d| d.file)
                {
                    let file = described.expect("single file");
                    entry.pictures.forget(cx);
                    let pictures = std::mem::take(&mut entry.pictures);
                    let revision = entry.revision;
                    *entry = entry.renewed(update.source);
                    entry.pictures = pictures;
                    entry.revision = revision;
                    entry.folder = Some(Box::new(folder::Folder::new(&file.name)));
                    self.sync_viewers(cx);
                    return cx.notify();
                }
                if code == "changed" {
                    entry.changed_while_read(wait);
                    if entry.outlasts_write() {
                        // The next read tells what has become of it.
                        return;
                    }
                }
                entry.pictures.release(in_view, cx);
                if matches!(entry.shown, Some(Shown::Media(_))) {
                    entry.running = None;
                    entry.choice = Default::default();
                }
                entry.assets = Default::default();
                entry.diff = None;
                entry.changes.reset();
                entry.shown = None;
                entry.version = None;
                entry.text = None;
                entry.failure = Some(match code.as_str() {
                    "too_large" if entry.name.as_deref().and_then(splitty_client_core::workspace::viewer_media_type).is_some() =>
                        "This host limits playback to 96 MiB or 8 MiB. Update Splitty on the host for streaming.".into(),
                    "too_large" => "This file is larger than 8 MiB and is not shown.".into(),
                    "not_a_file" if !can_browse => "This is not a regular file. Update Splitty on this machine to browse folders.".into(),
                    "not_a_file" if entry.folder_rejected => "This is not a regular file or folder.".into(),
                    "not_a_file" => "This is not a regular file.".into(),
                    "not_found" => "This file no longer exists.".into(),
                    _ if error.is_empty() => "The document could not be read.".into(),
                    _ => super::hosts::display(&error),
                });
                entry.keep_running(&described.map_or(String::new(), |it| it.name), cx);
            }
            ViewerContent::Document { version, bytes } => {
                let Some(described) = described else {
                    return;
                };
                entry.assets = entry.assets.renewed();
                entry.original =
                    (described.file && entry.pictures.place().is_none()).then(|| bytes.clone());
                entry.version = Some(version.clone());
                entry.failure = None;
                // The text the service anchors annotations in: its ranges
                // index this text.
                let text = || splitty_client_core::annotations::viewer_source_text(&bytes);
                entry.lines = None;
                entry.selection = Default::default();
                entry.passage = None;
                entry.unplaced = None;
                entry.text = None;
                entry.syntax_task = None;
                let previous_diff = entry.diff.take();
                let preview = if described.file {
                    entry.preview(&described.name, &bytes)
                } else {
                    None
                };
                entry.shown = Some(preview.unwrap_or_else(|| {
                    let kind = classify(
                        &described.name,
                        described.file,
                        described.markdown_text,
                        &bytes,
                    );
                    let kind = if kind == Kind::Html && entry.folder.is_some() {
                        Kind::Text
                    } else {
                        kind
                    };
                    match kind {
                        Kind::Binary => Shown::Binary(bytes.len()),
                        Kind::Image(format) => {
                            Shown::Image(Arc::new(Image::from_bytes(format, bytes.to_vec())))
                        }
                        Kind::Text => {
                            let text = text();
                            let lines = source_lines(&text);
                            if is_diff {
                                entry.diff = diff::View::parse(&text, previous_diff.as_ref());
                            }
                            entry.text = Some(Arc::from(text));
                            Shown::Text(lines)
                        }
                        kind @ (Kind::Markdown | Kind::Html) => {
                            let mut text = text();
                            let lines = source_lines(&text);
                            entry.text = Some(Arc::from(text.as_str()));
                            if kind == Kind::Html {
                                text = without_titles(&text);
                            }
                            // The same view keeps its reading position.
                            let view = match entry.shown.take() {
                                Some(Shown::Markdown { view, .. }) => {
                                    view.update(cx, |state, cx| state.set_text(&text, cx));
                                    view
                                }
                                _ => {
                                    let view = cx.new(|cx| {
                                        if kind == Kind::Html {
                                            TextViewState::html(&text, cx)
                                        } else {
                                            TextViewState::markdown(&text, cx)
                                        }
                                        .selectable(true)
                                        .scrollable(true)
                                    });
                                    let passage = key.clone();
                                    entry._view_events =
                                        Some(cx.observe(&view, move |this, _, cx| {
                                            this.viewer_selection_changed(&passage, cx);
                                            this.place_can_show(&passage, cx)
                                        }));
                                    view
                                }
                            };
                            Shown::Markdown { view, lines }
                        }
                    }
                }));
                if entry.text.is_none() {
                    entry.changes.reset();
                }
                if matches!(entry.shown, Some(Shown::Pdf(_))) {
                    entry.turn_pdf(&key, 0, cx)
                }
                if let Some(Shown::Image(image)) = &entry.shown {
                    entry.pictures.keep(in_view, version, image.clone(), cx);
                }
                entry.html = entry.folder.is_none() && described.file && is_html(&described.name);
                entry.keep_running(&described.name, cx);
                // Colors follow on a worker; the plain lines show meanwhile.
                entry.syntax = None;
                let lines = match &entry.shown {
                    Some(Shown::Text(lines)) | Some(Shown::Markdown { lines, .. }) => {
                        Some(lines.clone())
                    }
                    _ => None,
                };
                if let Some(lines) = lines {
                    entry.widest = lines
                        .iter()
                        .enumerate()
                        .max_by_key(|(_, line)| line.len())
                        .map_or(0, |(index, _)| index);
                    let (name, version, pane) =
                        (described.name.clone(), entry.version.clone(), key.clone());
                    entry.syntax_task = Some(cx.spawn(async move |this, cx| {
                        let spans = cx
                            .background_executor()
                            .spawn(async move { syntax::highlight(&name, &lines) })
                            .await;
                        let _ = this.update(cx, |this, cx| {
                            if let Some(entry) = this
                                .viewers
                                .get_mut(&pane)
                                .filter(|entry| entry.version == version)
                            {
                                entry.syntax = spans.map(Arc::new);
                                cx.notify();
                            }
                        });
                    }));
                }
                if let Some(bar) = self.viewer_bar.as_mut() {
                    bar.refresh(&key, entry, cx);
                }
            }
        }
        self.place_arrives(&key, cx);
        self.refresh_viewer_notes(&key, cx);
        cx.notify();
    }

    fn viewer_read_again(&mut self, key: &PaneKey, cx: &mut Context<Self>) {
        if let Some(entry) = self.viewers.get_mut(key) {
            if entry.retry_pdf(key, cx) {
                return;
            }
            if let Some(folder) = &mut entry.folder {
                folder.refresh();
            }
            entry.failure = None;
            entry.folder_rejected = false;
            entry.reading = false;
            entry.last_read = None;
        }
        self.sync_viewers(cx);
    }

    fn render_source_lines(
        &self,
        key: &PaneKey,
        lines: &Arc<Vec<SharedString>>,
        syntax: Option<&Arc<Vec<syntax::LineSpans>>>,
        widest: usize,
        scroll: &UniformListScrollHandle,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = &self.appearance;
        let ansi = colors.terminal.ansi;
        let syntax = syntax.cloned();
        let (muted, text, chosen_bg, mark) = (
            colors.muted,
            colors.text,
            colors.hover_overlay,
            colors.warning,
        );
        let lines = lines.clone();
        let digits = lines.len().max(1).to_string().len() as f32;
        let family = crate::terminal::terminal_family(cx);
        let row_family = family.clone();
        let weak = cx.entity().downgrade();
        let key = key.clone();
        let area = SharedString::from(format!("reader-{key}"));
        let up = key.clone();
        let finish =
            move |this: &mut Self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>| {
                if let Some(entry) = this.viewers.get_mut(&up) {
                    entry.selection.dragging = false;
                }
            };
        let list = uniform_list(
            SharedString::from(format!("viewer-source-{key}")),
            lines.len(),
            move |range, _, cx| {
                let Some(view) = weak.upgrade() else {
                    return Vec::new();
                };
                view.update(cx, |this, cx| {
                    let chosen = this.viewer_lines(&key);
                    let marked = this.viewer_marked_lines(&key);
                    let changed = this.viewers.get(&key).and_then(|e| e.line_marks());
                    range
                        .map(|index| {
                            let line = u32::try_from(index + 1).unwrap_or(u32::MAX);
                            let is_chosen =
                                chosen.is_some_and(|(first, last)| (first..=last).contains(&index));
                            let is_marked = marked
                                .iter()
                                .any(|(first, last)| (*first..=*last).contains(&line));
                            let choose = key.clone();
                            div()
                                .id(("viewer-line", index))
                                .w_full()
                                .flex()
                                .flex_none()
                                // The list measures a row outside its own text
                                // style: the row names its font itself.
                                .font_family(row_family.clone())
                                .text_size(chrome_rems(SOURCE_TEXT))
                                .h(chrome_rems(SOURCE_LINE))
                                .items_center()
                                .whitespace_nowrap()
                                .when(is_chosen, |row| row.bg(rgba(chosen_bg)))
                                .child(this.change_strip(
                                    &key,
                                    index,
                                    changed.as_ref().and_then(|m| m.get(&index).copied()),
                                    cx,
                                ))
                                .child(
                                    // Choosing a number chooses its line to comment on.
                                    div()
                                        .id(("viewer-line-number", index))
                                        .flex_none()
                                        .w(chrome_rems(digits * 8. + 20.))
                                        .pr(chrome_rems(10.))
                                        .mr(chrome_rems(2.))
                                        .border_r_2()
                                        .border_color(if is_marked {
                                            rgb(mark)
                                        } else {
                                            rgba(0x00000000)
                                        })
                                        .text_right()
                                        .text_color(rgb(muted))
                                        .cursor_pointer()
                                        .child((index + 1).to_string())
                                        .on_click(cx.listener(
                                            move |this, event: &ClickEvent, _, cx| {
                                                this.viewer_choose_line(
                                                    &choose,
                                                    index,
                                                    event.modifiers().shift,
                                                    cx,
                                                )
                                            },
                                        )),
                                )
                                .child({
                                    let highlights = this
                                        .viewer_bar
                                        .as_ref()
                                        .and_then(|b| b.mark_for(&key, index, cx))
                                        .unwrap_or_else(|| {
                                            syntax
                                                .as_ref()
                                                .and_then(|spans| spans.get(index))
                                                .into_iter()
                                                .flatten()
                                                .map(|(range, token)| {
                                                    (
                                                        range.clone(),
                                                        HighlightStyle {
                                                            color: Some(
                                                                rgb(token
                                                                    .ansi()
                                                                    .map_or(muted, |i| ansi[i]))
                                                                .into(),
                                                            ),
                                                            ..Default::default()
                                                        },
                                                    )
                                                })
                                                .collect()
                                        });
                                    this.selectable_line(
                                        &key,
                                        index,
                                        lines[index].clone(),
                                        highlights,
                                        cx,
                                    )
                                    .pl(chrome_rems(8.))
                                    .pr(chrome_rems(16.))
                                    .text_color(rgb(text))
                                })
                        })
                        .collect::<Vec<_>>()
                })
            },
        )
        .on_mouse_up(MouseButton::Left, cx.listener(finish.clone()))
        .on_mouse_up_out(MouseButton::Left, cx.listener(finish))
        .track_scroll(scroll)
        // Long lines are not wrapped; the view scrolls sideways to them.
        .with_width_from_item(Some(widest))
        .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
        .size_full()
        .font_family(family)
        .text_size(chrome_rems(SOURCE_TEXT));
        autoscroll::surface(area, scroll, list).into_any_element()
    }

    /// A viewer pane's body: its header and its document, a failure with the
    /// way to read again, or the wait for the first answer.
    pub(super) fn render_viewer(&self, pane: &str, cx: &mut Context<Self>) -> AnyElement {
        let colors = &self.appearance;
        let Some(key) = self.selected_model().map(|model| model.pane_key(pane)) else {
            return div().into_any_element();
        };
        let source = self.viewer_source(pane);
        if source
            .as_ref()
            .and_then(ViewerSource::page_address)
            .is_some()
        {
            return self.render_page(&key, cx);
        }
        if let Some(edited) = self.render_edit(&key, cx) {
            return edited;
        }
        let entry = self.viewers.get(&key);
        if self.awaits_place(&key) {
            // A view scrolls once it has been laid out.
            let (this, key) = (cx.weak_entity(), key.clone());
            cx.defer(move |cx| {
                let _ = this.update(cx, |this, cx| this.reach_place(&key, cx));
            });
        }
        let in_view = entry.map_or(0, |entry| entry.pictures.at);
        let file = matches!(source, Some(ViewerSource::File { .. }));
        let compares = source.as_ref().is_some_and(|it| it.comparison().is_some());
        let name = source
            .map(|source| describe(&source, in_view).name)
            .unwrap_or_default();
        // Whether there is something to see besides the source.
        let runs = entry.is_some_and(|entry| {
            let is_front = entry.running.is_some() && !entry.covers_running();
            is_front && entry.failure.is_none()
        });
        let has_rendering =
            entry.is_some_and(|entry| matches!(entry.shown, Some(Shown::Markdown { .. })));
        let has_diff = entry.is_some_and(|e| e.diff.is_some());
        let front = if runs && entry.is_some_and(|e| e.html) {
            Some("Page")
        } else if has_rendering {
            Some("Rendered")
        } else {
            has_diff.then_some("Diff")
        };
        let mode = self.viewer_mode(&key);
        let show_source = mode != Mode::Document;
        let mut header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(chrome_rems(8.))
            .h(chrome_rems(HEADER_HEIGHT))
            .px(chrome_rems(10.))
            .edged_subtle(colors, Relief::Etched, Sides::BOTTOM)
            .text_size(chrome_rems(11.))
            .text_color(rgb(colors.muted))
            .child(match compares {
                true => self.comparison_label(&key, &name, cx),
                false => self.path_label(&key, name, file, cx),
            });
        header = header
            .when(compares, |bar| {
                let key = key.clone();
                bar.child(
                    Button::new(SharedString::from(format!("refresh-{key}")))
                        .xsmall()
                        .ghost()
                        .label("Refresh")
                        .disabled(entry.is_some_and(|e| e.reading))
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.viewer_read_again(&key, cx)),
                        ),
                )
            })
            .children(self.download_progress(&key, cx))
            .children(self.save_copy_button(&key, false, cx))
            .children(self.pdf_controls(&key, cx))
            .children(self.render_picture_place(&key, cx))
            .children(self.trust_button(&key, cx))
            .children(self.render_run_toggle(&key, cx))
            .children(self.edit_button(&key, cx))
            .children(self.mode_controls(&key, front, cx));
        {
            let notes_key = key.clone();
            let open = self.viewer_open_notes(&key);
            let waiting = self.viewer_wait(&key).is_some();
            let notes_open = entry.is_some_and(|entry| entry.notes_open);
            header = header.child(
                div()
                    .id(SharedString::from(format!("viewer-notes-toggle-{key}")))
                    .debug_selector(|| "viewer-notes-toggle".into())
                    .flex_none()
                    .px(chrome_rems(6.))
                    .py(chrome_rems(2.))
                    .rounded(chrome_rems(colors.corner(4.)))
                    .cursor_pointer()
                    .text_color(rgb(if open > 0 || waiting {
                        colors.warning
                    } else {
                        colors.secondary
                    }))
                    .when(notes_open, |toggle| toggle.bg(rgba(colors.hover_overlay)))
                    .hover(|style| style.bg(rgba(colors.hover_overlay)))
                    // A process waiting for the verdict is said on the pane itself.
                    .child(match (waiting, open) {
                        (true, 0) => "Review waiting".to_owned(),
                        (true, open) => format!("Review waiting · {open}"),
                        (false, 0) => "Comments".to_owned(),
                        (false, open) => format!("Comments {open}"),
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.toggle_viewer_notes(&notes_key, window, cx)
                    })),
            );
        }
        let notice = |text: SharedString| {
            div()
                .p(chrome_rems(14.))
                .text_size(chrome_rems(12.))
                .text_color(rgb(colors.secondary))
                .child(text)
        };
        let reading = || {
            let wait = super::working::Wait("Reading the document…".into());
            let place = div().relative().size_full();
            place.child(wait).into_any_element()
        };
        let stage = entry.map_or(running::Stage::Away, |entry| entry.stage(cx));
        let body: AnyElement = match entry {
            None => reading(),
            Some(entry) if entry.awaits_changes() && mode != Mode::Source => reading(),
            Some(entry)
                if mode == Mode::Changes
                    && let Some(patch) = entry.changes.patch() =>
            {
                self.render_diff(&key, entry, &patch.view, &patch.lines, true, cx)
            }
            Some(_) if let running::Stage::Shown(view) = stage => {
                self.render_running(&key, view, cx)
            }
            Some(entry) => match (&entry.shown, &entry.failure) {
                (_, Some(failure)) => {
                    let again = key.clone();
                    let choices = div().flex().flex_wrap().items_center().gap_2();
                    div()
                        .flex()
                        .flex_col()
                        .items_start()
                        .child(notice(failure.clone().into()))
                        .child(
                            choices
                                .px(chrome_rems(14.))
                                .child(
                                    div()
                                        .id(SharedString::from(format!("viewer-again-{key}")))
                                        .px(chrome_rems(8.))
                                        .py(chrome_rems(4.))
                                        .rounded(chrome_rems(colors.corner(4.)))
                                        .edged(colors, Relief::Raised)
                                        .text_size(chrome_rems(12.))
                                        .cursor_pointer()
                                        .hover(|style| style.bg(rgba(colors.hover_overlay)))
                                        .child("Read again")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.viewer_read_again(&again, cx)
                                        })),
                                )
                                .children(self.instead_of_branch(&key, cx)),
                        )
                        .into_any_element()
                }
                (None, None) => reading(),
                (Some(Shown::Pdf(page)), None) => page.render().unwrap_or_else(reading),
                (Some(Shown::Media(_)), None) if !crate::web_view::WebView::is_available() => {
                    notice("Playback needs a system web view on Windows or macOS.".into())
                        .into_any_element()
                }
                (Some(Shown::Media(_)), None) => reading(),
                (Some(Shown::Binary(size)), None) => notice(
                    format!(
                        "This document is not text and is not shown ({}).",
                        super::file_transfer::format_bytes(*size as u64)
                    )
                    .into(),
                )
                .into_any_element(),
                (Some(Shown::Image(image)), None) => div()
                    .id(SharedString::from(format!("viewer-pictures-{key}")))
                    .size_full()
                    .p(chrome_rems(12.))
                    .flex()
                    .items_center()
                    .justify_center()
                    // The next one is decoded meanwhile.
                    .children(entry.pictures.coming().map(|next| {
                        let next = img(next).absolute().size_0();
                        next.debug_selector(|| "viewer-coming".into())
                    }))
                    .child(
                        img(image.clone())
                            .id(SharedString::from(format!("viewer-picture-{key}")))
                            .debug_selector(|| "viewer-picture".into())
                            .max_w_full()
                            .max_h_full()
                            .object_fit(ObjectFit::Contain)
                            .with_fallback({
                                let broken = entry.pictures.broken.clone();
                                let (image, color) = (image.id(), colors.secondary);
                                move || {
                                    broken.set(Some(image));
                                    div()
                                        .debug_selector(|| "viewer-broken".into())
                                        .text_size(chrome_rems(12.))
                                        .text_color(rgb(color))
                                        .child("This picture cannot be shown.")
                                        .into_any_element()
                                }
                            })
                            .cursor_pointer()
                            .on_click({
                                let (key, image) = (key.clone(), image.clone());
                                cx.listener(move |this, _, window, cx| {
                                    this.open_viewer_picture(&key, &image, window, cx)
                                })
                            }),
                    )
                    .context_menu({
                        let name = entry.copy_name().or_else(|| entry.pictures.name());
                        let (image, this) = (image.clone(), cx.weak_entity());
                        move |menu, _, _| {
                            let (name, image, this) = (name.clone(), image.clone(), this.clone());
                            take_menu(menu, move |what, cx| {
                                let _ = this.update(cx, |this, cx| {
                                    this.take_viewer_picture(name.clone(), &image, what, cx);
                                });
                            })
                        }
                    })
                    .into_any_element(),
                (Some(Shown::Text(lines)), None)
                    if !show_source && let Some(view) = &entry.diff =>
                {
                    self.render_diff(&key, entry, view, lines, false, cx)
                }
                (Some(Shown::Text(lines)), None) => self.render_source_lines(
                    &key,
                    lines,
                    entry.syntax.as_ref(),
                    entry.widest,
                    &entry.scroll,
                    cx,
                ),
                (Some(Shown::Markdown { lines, .. }), None) if show_source => self
                    .render_source_lines(
                        &key,
                        lines,
                        entry.syntax.as_ref(),
                        entry.widest,
                        &entry.scroll,
                        cx,
                    ),
                (Some(Shown::Markdown { view, .. }), None) => div()
                    .size_full()
                    .px(chrome_rems(18.))
                    .py(chrome_rems(10.))
                    // A press in the document starts over: a click drops the
                    // passage, a drag selects the next one.
                    .capture_any_mouse_down({
                        let passage = key.clone();
                        cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                            if event.button == MouseButton::Left {
                                this.press_document(&passage, event, cx);
                                this.viewer_drop_passage(&passage, cx)
                            }
                        })
                    })
                    // A link takes its click before it gets here.
                    .on_mouse_up(MouseButton::Left, {
                        let key = key.clone();
                        cx.listener(move |this, _, _, _| this.release_document(&key))
                    })
                    .on_mouse_up_out(MouseButton::Left, {
                        let key = key.clone();
                        cx.listener(move |this, _, _, _| this.release_document(&key))
                    })
                    .debug_selector(|| "viewer-document".into())
                    .child(autoscroll::surface(
                        ("viewer-rendered", view.entity_id()),
                        view.read(cx).list_state(),
                        TextView::new(view)
                            .style(
                                TextViewStyle::default()
                                    .with_foreground(rgb(colors.text).into())
                                    .with_muted_foreground(rgb(colors.muted).into())
                                    .with_link(rgb(colors.accent).into())
                                    .with_selection(
                                        rgba(colors.selection_background << 8 | 0x88).into(),
                                    )
                                    .with_code_background(colors.raised_bg().into())
                                    .with_border(colors.border_rgba().into())
                                    .with_inline_code(HighlightStyle {
                                        background_color: Some(colors.raised_bg().into()),
                                        ..Default::default()
                                    }),
                            )
                            .selectable(true)
                            .scrollable(true)
                            // Resolve only in-memory raster bytes, never a URL.
                            .link_tooltip(links::target_tooltip)
                            .on_link_click({
                                let (key, this) = (key.clone(), cx.weak_entity());
                                move |target, event, _, cx| {
                                    let _ = this.update(cx, |this, cx| {
                                        this.click_link(&key, target, event, cx)
                                    });
                                }
                            })
                            .image_source({
                                let files = entry.assets.files.clone();
                                let place = entry.assets.place();
                                move |uri| {
                                    trust::Assets::image(&files, &place, uri.as_ref())
                                        .map(ImageSource::from)
                                        .unwrap_or_else(|| {
                                            ImageSource::Custom(Arc::new(|_, _| None))
                                        })
                                }
                            })
                            .size_full(),
                    ))
                    .into_any_element(),
            },
        };
        let body = match stage {
            running::Stage::Loading(view) => self.render_behind(view, body),
            _ => body,
        };
        if let Some(entry) = entry {
            if let Some(folder) = &entry.folder {
                let folder = self.render_folder(&key, folder, front, body, cx);
                return div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .child(div().flex_1().min_h_0().child(folder))
                    .children(self.checkout_line(&key, cx))
                    .into_any_element();
            }
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .min_h_0()
            .bg(colors.surface_bg())
            .child(header)
            .children(self.trust_panel(&key, cx))
            .children(self.find_strip(&key, cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .overflow_hidden()
                            .child(body),
                    )
                    .when(entry.is_some_and(|entry| entry.notes_open), |row| {
                        row.child(self.render_viewer_notes(&key, cx))
                    }),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{classify, source_lines, Kind};
    use gpui_kit::ImageFormat;

    #[test]
    fn documents_are_shown_by_their_name_and_first_bytes() {
        let text = b"# Plan\n\nDo it.";
        assert_eq!(classify("/w/PLAN.md", true, false, text), Kind::Markdown);
        assert_eq!(
            classify("/w/notes.MARKDOWN", true, false, text),
            Kind::Markdown
        );
        assert_eq!(classify("/w/main.rs", true, false, text), Kind::Text);
        assert_eq!(classify("/w/report.HTML", true, false, text), Kind::Html);
        assert_eq!(classify("/w/page.htm", true, false, text), Kind::Html);
        // A text from an agent is rendered only when its record says so.
        assert_eq!(classify("plan.md", false, false, text), Kind::Text);
        assert_eq!(classify("Plan", false, true, text), Kind::Markdown);
        assert_eq!(
            classify("/w/shot.PNG", true, false, &[0x89, b'P', 0, 0]),
            Kind::Image(ImageFormat::Png)
        );
        assert_eq!(classify("shot.png", false, false, b"text"), Kind::Text);
        assert_eq!(
            classify("/bin/ls", true, false, &[0x7f, b'E', 0]),
            Kind::Binary
        );
        let large = vec![b'a'; 2 * 1024 * 1024 + 1];
        assert_eq!(classify("/w/big.md", true, false, &large), Kind::Text);
        assert_eq!(
            source_lines("a\n\tb\r\nc")
                .iter()
                .map(|line| line.to_string())
                .collect::<Vec<_>>(),
            ["a", "    b", "c"]
        );
    }
}
