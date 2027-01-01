//! Permissions belong to this window and a live connection. Neither screen
//! records nor an HTML document can create one.
use super::*;
mod resources;
use crate::web_view::{html::Files, WebView};
use resources::{Collection, Held, Kept, Missing};
use splitty_client_core::document::html_assets::{self, contains, parent, Request};
use splitty_client_core::hub::machine_of;
use splitty_client_core::native_workspace::HtmlAsset;
use std::sync::LazyLock;

/// How often the service is asked for the same before it counts as refused.
const MAX_FAILURES: u8 = 3;

#[derive(Clone, PartialEq, Eq)]
struct Grant {
    source: SourceToken,
    root: String,
    file: Option<String>,
}
impl Grant {
    fn covers(&self, source: SourceToken, path: &str) -> bool {
        self.source == source
            && contains(&self.root, path)
            && self.file.as_deref().is_none_or(|f| f == path)
    }
}

#[derive(Default)]
pub(in crate::workspace) struct HtmlTrust(Vec<Grant>);
impl HtmlTrust {
    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn trust_test_folder(&mut self, source: SourceToken, root: &str) {
        self.0.push(Grant {
            source,
            root: root.into(),
            file: None,
        });
    }

    pub(super) fn retain(&mut self, model: Option<&WindowWorkspace>) {
        self.0.retain(|grant| {
            model.and_then(|m| m.execution_token(grant.source.source_id())) == Some(grant.source)
                && model
                    .and_then(|m| m.source(grant.source.source_id()))
                    .is_some_and(|s| s.source_token() == grant.source && s.html_assets_supported())
        });
    }
    fn grant(&self, source: SourceToken, path: &str) -> Option<&Grant> {
        self.0.iter().find(|g| g.covers(source, path))
    }
    pub(super) fn root(&self, source: SourceToken, path: &str) -> Option<&str> {
        self.grant(source, path).map(|g| g.root.as_str())
    }
}

/// A question to the service. Whoever drops it waits for no further chunk.
pub(super) struct Pending(Request);

impl Pending {
    pub(super) fn is(&self, request: &Request) -> bool {
        self.0 == *request
    }
}

impl From<Request> for Pending {
    fn from(request: Request) -> Self {
        Self(request)
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.0.ticket.give_up();
    }
}

/// The local files of an HTML document. A service that can reads them one by
/// one; an older one sends a map of them.
#[derive(Default)]
pub(super) struct Assets {
    pub(super) pending: Option<Pending>,
    /// What the document names, once it is known that this is its version.
    collection: Option<Collection>,
    /// Only a successful supplement verifies this exact file version. Even
    /// inline-only documents require a no-follow check on the owning server.
    is_loaded: bool,
    failures: u8,
    /// The document's path below the granted folder.
    place: Arc<str>,
    pub(super) files: Arc<Files>,
    missing: Vec<Missing>,
    /// The files with their versions, also those of the document's version
    /// before, which are only asked whether they have changed.
    kept: Kept,
}

impl Assets {
    pub(super) fn verified(&self) -> bool {
        self.is_loaded
    }

    /// What is left for another version of the same document.
    pub(super) fn renewed(&mut self) -> Self {
        let mut old = std::mem::take(self);
        let new = old.collection.take().map(|it| it.into_parts().0);
        Self {
            kept: resources::join(new.unwrap_or_default(), old.kept),
            ..Self::default()
        }
    }

    /// How much memory its files take, those of the version before included.
    pub(super) fn size(&self) -> usize {
        resources::size(&self.kept)
    }

    /// The image that the document names so.
    pub(super) fn image(files: &Files, place: &str, source: &str) -> Option<Arc<Image>> {
        let path = html_assets::locate(place, source).ok()?;
        files.get(&path)?.image().cloned()
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn missing(&self) -> Vec<(&str, &str)> {
        let missing = self.missing.iter();
        missing
            .map(|it| (it.source.as_str(), it.why.text()))
            .collect()
    }

    pub(super) fn place(&self) -> Arc<str> {
        self.place.clone()
    }

    /// The version of the file to ask for that the window has already.
    pub(super) fn known_version(&self, request: &Request) -> Option<String> {
        request.file.as_ref()?;
        let path = self.collection.as_ref()?.next_path()?;
        Some(self.kept.get(path)?.version().to_owned()).filter(|version| !version.is_empty())
    }

    /// Takes a single file, or why it is missing. Returns whether the service
    /// has to be asked for it again.
    fn take_file(&mut self, result: Result<HtmlAsset, &str>) -> bool {
        let Some(collection) = &mut self.collection else {
            return false;
        };
        let Some(path) = collection.next_path().map(str::to_owned) else {
            return false;
        };
        let held = match result {
            Ok(HtmlAsset::File(file)) => {
                Held::new(&path, file.version().to_owned(), file.bytes()).ok_or("invalid")
            }
            Ok(HtmlAsset::Unchanged) => self.kept.get(&path).cloned().ok_or("unreadable"),
            Ok(HtmlAsset::Map(_)) => Err("unreadable"),
            Err("busy" | "not_sent") if self.failures + 1 < MAX_FAILURES => {
                self.failures += 1;
                return true;
            }
            Err(code) => Err(code),
        };
        self.failures = 0;
        collection.settle(held);
        false
    }

    /// Hands the files over once each is there or missing.
    fn finish(&mut self) -> bool {
        let Some(collection) = self.collection.take_if(|it| it.is_settled()) else {
            return false;
        };
        self.files = Arc::new(collection.files());
        (self.kept, self.missing) = collection.into_parts();
        self.failures = 0;
        self.is_loaded = true;
        true
    }
}

impl ViewerPane {
    pub(super) fn revoke_html(&mut self) {
        if self.assets.pending.is_some() {
            self.reading = false;
        }
        if self.html {
            self.running = None;
            self.choice = Default::default();
        }
        self.trust_folder = None;
        self.assets = Assets::default();
    }

    /// The next question to the service about the document's files; `one_by_one`
    /// if it reads each by itself.
    pub(super) fn asset_request(
        &self,
        grants: &HtmlTrust,
        one_by_one: bool,
        now: Instant,
    ) -> Option<Request> {
        if !self.html || self.assets.verified() || self.assets.pending.is_some() {
            return None;
        }
        if self.assets.failures >= MAX_FAILURES
            || (self.assets.failures > 0
                && self
                    .last_read
                    .is_some_and(|at| now.saturating_duration_since(at) < REREAD))
        {
            return None;
        }
        let path = self.name.as_deref()?;
        let root = grants.root(self.source, path)?;
        let text = self.text.as_deref()?;
        let (sources, file) = match &self.assets.collection {
            _ if !one_by_one => {
                let sources = match &self.assets.collection {
                    Some(collection) => collection.sources(),
                    None => collect(text, root, path, html_assets::COUNT).sources(),
                };
                (sources, None)
            }
            Some(collection) => (Vec::new(), Some(collection.next()?)),
            // The document itself comes first.
            None => (Vec::new(), None),
        };
        Some(Request {
            document: path.into(),
            document_version: self.version.clone()?,
            root: root.into(),
            sources,
            file,
            ticket: Default::default(),
        })
    }

    pub(super) fn accept_assets(
        &mut self,
        request: &Request,
        one_by_one: bool,
        result: Result<HtmlAsset, &str>,
        cx: &mut App,
    ) {
        let Some(text) = self.text.clone() else {
            return;
        };
        let assets = &mut self.assets;
        if request.file.is_some() {
            if assets.take_file(result) {
                return;
            }
        } else {
            let limit = match one_by_one {
                true => html_assets::FILES,
                false => html_assets::COUNT,
            };
            let known = assets.collection.take();
            let mut collection =
                known.unwrap_or_else(|| collect(&text, &request.root, &request.document, limit));
            // The whole map was asked for, or nothing but the document.
            let taken = match result {
                Ok(HtmlAsset::Map(map)) if !one_by_one => collection.settle_map(&map).ok(),
                Ok(HtmlAsset::Map(_)) => Some(()),
                _ => None,
            };
            if taken.is_none() {
                assets.failures += 1;
                if assets.failures >= MAX_FAILURES {
                    self.running = None;
                    self.choice = Default::default();
                }
                return;
            }
            assets.failures = 0;
            assets.place = below(&request.root, &request.document).into();
            assets.collection = Some(collection);
        }
        if self.assets.finish() {
            self.keep_running(&request.document, cx);
        }
    }
}

/// The path of a document below the folder that holds it.
fn below<'a>(root: &str, document: &'a str) -> &'a str {
    document
        .strip_prefix(root)
        .map_or(document, |path| path.trim_start_matches('/'))
}

fn collect(text: &str, root: &str, document: &str, limit: usize) -> Collection {
    Collection::new(below(root, document), text, WebView::is_available(), limit)
}

#[derive(Clone)]
enum Action {
    Panel(Option<String>),
    Allow(Grant),
    Revoke(Grant),
}

impl Workspace {
    /// A connection can end while the window has no visible viewer to poll.
    pub(in crate::workspace) fn reconcile_html_trust(&mut self) {
        let before = self.html_trust.0.len();
        self.html_trust.retain(self.model.as_ref());
        if self.html_trust.0.len() != before {
            for entry in self.viewers.values_mut() {
                if entry.html
                    && !entry
                        .name
                        .as_deref()
                        .is_some_and(|path| self.html_trust.root(entry.source, path).is_some())
                {
                    entry.revoke_html();
                }
            }
        }
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(in crate::workspace) fn verify_test_document(&mut self, pane: &str, cx: &mut App) {
        let model = self.selected_model().unwrap();
        let key = model.pane_key(pane);
        let source = model.source_token();
        let entry = self.viewers.get_mut(&key).unwrap();
        let name = entry.name.as_ref().unwrap();
        if self.html_trust.root(source, name).is_none() {
            self.html_trust
                .trust_test_folder(source, parent(name).unwrap());
        }
        let request = entry
            .asset_request(&self.html_trust, false, cx.background_executor().now())
            .unwrap();
        entry.accept_assets(&request, false, Ok(HtmlAsset::Map(b"{}"[..].into())), cx);
    }

    fn trust_action(
        &mut self,
        key: &PaneKey,
        source: SourceToken,
        path: &str,
        action: Action,
        cx: &mut Context<Self>,
    ) {
        if !self
            .model_for_source(key.source_id())
            .is_some_and(|m| m.html_assets_supported())
            || self.execution_token(key.source_id()) != Some(source)
            || self.document_name(key).as_deref() != Some(path)
        {
            return;
        }
        let Some(entry) = self
            .viewers
            .get_mut(key)
            .filter(|p| p.source == source && p.html && p.name.as_deref() == Some(path))
        else {
            return;
        };
        let grant = match action {
            Action::Panel(root) => {
                entry.trust_folder = root;
                return cx.notify();
            }
            Action::Allow(grant) => {
                if entry.text.is_none()
                    || entry.failure.is_some()
                    || !grant.covers(source, path)
                    || grant.root.is_empty()
                    || grant.root == "/"
                    || self.html_trust.grant(source, path).is_some()
                {
                    return;
                }
                self.html_trust.0.retain(|g| {
                    g.source != source
                        || grant.file.is_some()
                        || (grant.root != g.root && !contains(&grant.root, &g.root))
                });
                self.html_trust.0.push(grant.clone());
                grant
            }
            Action::Revoke(grant) => {
                self.html_trust.0.retain(|g| g != &grant);
                grant
            }
        };
        for pane in self.viewers.values_mut() {
            if pane
                .name
                .as_deref()
                .is_some_and(|name| grant.covers(pane.source, name))
            {
                pane.revoke_html();
            }
        }
        self.sync_viewers(cx);
        cx.notify();
    }

    fn trust_control(
        &self,
        key: &PaneKey,
        cx: &mut Context<Self>,
        label: impl Into<SharedString>,
        id: &'static str,
        action: Action,
    ) -> AnyElement {
        let key = key.clone();
        let entry = &self.viewers[&key];
        let source = entry.source;
        let path = entry.name.clone().unwrap_or_default();
        Button::new(SharedString::from(format!("{id}-{key}")))
            .xsmall()
            .ghost()
            .label(label)
            .debug_selector(move || id.into())
            .on_click(cx.listener(move |this, _, _, cx| {
                this.trust_action(&key, source, &path, action.clone(), cx)
            }))
            .into_any_element()
    }

    pub(super) fn trust_button(&self, key: &PaneKey, cx: &mut Context<Self>) -> Option<AnyElement> {
        let entry = self.viewers.get(key)?;
        let path = entry.name.as_deref()?;
        let active = self.html_trust.root(entry.source, path).is_some();
        if !entry.html
            || (!active && (entry.failure.is_some() || entry.text.is_none()))
            || !self.selected_model()?.html_assets_supported()
            || self.execution_token(key.source_id()) != Some(entry.source)
            || self.document_name(key).as_deref() != Some(path)
        {
            return None;
        }
        let root = parent(path)?;
        let next = entry.trust_folder.is_none().then(|| root.to_owned());
        Some(self.trust_control(
            key,
            cx,
            match entry.assets.missing.len() {
                _ if !active => "Trust…".into(),
                _ if entry.assets.failures >= MAX_FAILURES => "Trust failed".into(),
                0 => "Trusted".into(),
                missing => SharedString::from(format!("Trusted · {missing} missing")),
            },
            "html-trust",
            Action::Panel(next),
        ))
    }

    pub(super) fn trust_panel(&self, key: &PaneKey, cx: &mut Context<Self>) -> Option<AnyElement> {
        let entry = self.viewers.get(key)?;
        let path = entry.name.as_deref()?;
        let source = entry.source;
        let folder = entry.trust_folder.as_deref()?;
        let host = self.selected_model()?.target().map(machine_of);
        let host = host.map_or_else(|| "Local".into(), hosts::display);
        let mut panel = div()
            .flex()
            .flex_none()
            .flex_col()
            .p_2()
            .gap_1()
            .text_size(chrome_rems(11.))
            .border_b_1()
            .border_color(cx.theme().border)
            .child(format!("HTML trust · {host} · This window and connection"));
        let mut controls = div().flex().items_center().flex_wrap().gap_1();
        if let Some(grant) = self.html_trust.grant(source, path) {
            let assets = &entry.assets;
            let (loaded, missing) = (assets.files.len(), assets.missing.len());
            let status = if entry.text.is_none() || entry.failure.is_some() {
                "File unavailable".into()
            } else if assets.is_loaded && loaded + missing == 0 {
                "File verified".into()
            } else if assets.is_loaded {
                format!("{loaded} of {} resources loaded", loaded + missing)
            } else if assets.failures >= MAX_FAILURES {
                "Could not verify the file. Revoke and trust again to retry.".into()
            } else {
                "Checking the file and loading resources…".into()
            };
            let scope = if grant.file.is_some() {
                "This file"
            } else {
                "All HTML files"
            };
            panel = panel.child(format!(
                "{scope} · {} and subfolders · {status}",
                grant.root
            ));
            if missing > 0 {
                let lines = assets.missing.iter().map(|it| {
                    let line = format!("{} · {}", hosts::display(&it.source), it.why.text());
                    div().child(line)
                });
                panel = panel.child(
                    div()
                        .id(SharedString::from(format!("html-missing-{key}")))
                        .debug_selector(|| "html-missing".into())
                        .max_h(chrome_rems(120.))
                        .overflow_y_scroll()
                        .text_color(cx.theme().muted_foreground)
                        .children(lines),
                );
            }
            controls = controls.child(self.trust_control(
                key,
                cx,
                "Revoke",
                "html-revoke",
                Action::Revoke(grant.clone()),
            ));
        } else {
            if entry.text.is_none() || entry.failure.is_some() {
                return None;
            }
            let warning = if WebView::is_available() {
                "Trusted HTML can run JavaScript and load local scripts, styles, fonts and images. Network access stays blocked."
            } else {
                "Trusted HTML can display local images here. This system cannot run scripts. Network access stays blocked."
            };
            panel = panel
                .child(warning)
                .child(format!(
                    "Trust file · {path} · Resources in its own folder and subfolders"
                ))
                .child(format!(
                    "Trust folder · All HTML files and resources under {folder}"
                ))
                .child("Trust includes future changes. Only allow files and folders you control.");
            let file = Grant {
                source,
                file: Some(path.into()),
                root: parent(path)?.into(),
            };
            let dir = Grant {
                source,
                file: None,
                root: folder.into(),
            };
            controls = controls
                .child(self.trust_control(key, cx, "Trust file", "html-file", Action::Allow(file)))
                .child(self.trust_control(
                    key,
                    cx,
                    "Trust folder",
                    "html-folder",
                    Action::Allow(dir),
                ));
            if let Some(up) = parent(folder) {
                controls = controls.child(self.trust_control(
                    key,
                    cx,
                    "Parent folder",
                    "html-parent",
                    Action::Panel(Some(up.into())),
                ));
            }
        }
        Some(
            panel
                .child(controls.child(self.trust_control(
                    key,
                    cx,
                    "Close",
                    "html-close",
                    Action::Panel(None),
                )))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Grant, SourceWorkspace};
    #[test]
    fn a_slow_asset_read_can_retry_but_not_indefinitely() {
        let source = SourceWorkspace::new(uuid::Uuid::new_v4()).source_token();
        let mut pane = super::ViewerPane::new(source);
        let grants = super::HtmlTrust(vec![Grant {
            source,
            file: None,
            root: "/w".into(),
        }]);
        pane.html = true;
        pane.version = Some("v1".into());
        pane.name = Some("/w/report.html".into());
        pane.text = Some("<img src='photo.png'>".into());
        pane.assets.failures = 1;
        let now = std::time::Instant::now();
        pane.last_read = Some(now);
        assert!(pane.asset_request(&grants, true, now).is_none());
        let now = now + super::REREAD;
        assert!(pane.asset_request(&grants, true, now).is_some());
        pane.assets.failures = 3;
        assert!(pane.asset_request(&grants, true, now).is_none());
        pane.assets.is_loaded = true;
        pane.revoke_html();
        assert!(!pane.assets.verified());
    }

    #[test]
    fn grants_do_not_cross_folders_or_connections() {
        let first = SourceWorkspace::new(uuid::Uuid::new_v4()).source_token();
        let other = SourceWorkspace::new(uuid::Uuid::new_v4()).source_token();
        let mut grant = Grant {
            source: first,
            file: Some("/a/page.html".into()),
            root: "/a".into(),
        };
        assert!(grant.covers(first, "/a/page.html"));
        assert!(!grant.covers(first, "/a/other.html"));
        grant.file = None;
        assert!(grant.covers(first, "/a/more/other.html"));
        assert!(!grant.covers(first, "/ab/page.html"));
        assert!(!grant.covers(other, "/a/page.html"));
    }
}
