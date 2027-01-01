//! Permissions belong to this window and a live connection. Neither screen
//! records nor an HTML document can create one.
use super::*;
mod resources;
use crate::web_view::WebView;
use splitty_client_core::document::html_assets::{self, contains, parent, Request};
use splitty_client_core::hub::machine_of;
use std::sync::{
    atomic::{AtomicU64, Ordering},
    LazyLock,
};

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

#[derive(Default)]
pub(super) struct Assets {
    pub(super) pending: Option<Request>,
    follow: Option<Vec<String>>,
    /// Only a successful supplement verifies this exact file version. Even
    /// inline-only documents require a no-follow check on the owning server.
    loaded: Option<(usize, usize)>,
    failures: u8,
    pub(super) images: Arc<HashMap<String, Arc<Image>>>,
    pub(super) embedded: Option<Arc<str>>,
}

impl Assets {
    pub(super) fn verified(&self) -> bool {
        self.loaded.is_some()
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

    pub(super) fn asset_request(&self, grants: &HtmlTrust, now: Instant) -> Option<Request> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        if !self.html || self.assets.verified() || self.assets.pending.is_some() {
            return None;
        }
        if self.assets.failures >= 3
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
        Some(Request {
            document: path.into(),
            document_version: self.version.clone()?,
            root: root.into(),
            sources: self
                .assets
                .follow
                .clone()
                .unwrap_or_else(|| resources::sources(text, WebView::is_available())),
            generation: NEXT.fetch_add(1, Ordering::Relaxed),
        })
    }

    pub(super) fn accept_assets(&mut self, request: &Request, bytes: Option<&[u8]>, cx: &mut App) {
        let Some(text) = self.text.as_deref() else {
            return;
        };
        let prepared = bytes.and_then(|b| {
            resources::prepare(text, &request.sources, b, self.assets.follow.is_none())
        });
        match prepared {
            Some(resources::ResultSet::Follow(sources)) => self.assets.follow = Some(sources),
            Some(resources::ResultSet::Ready {
                images,
                embedded,
                loaded,
            }) => {
                self.assets.loaded = Some((loaded, request.sources.len()));
                self.assets.embedded = embedded;
                self.assets.images = Arc::new(images);
                self.assets.follow = None;
                self.keep_running(&request.document, cx);
            }
            None => {
                self.assets.failures += 1;
                if self.assets.failures >= 3 {
                    self.running = None;
                    self.choice = Default::default();
                }
            }
        }
    }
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
            .asset_request(&self.html_trust, cx.background_executor().now())
            .unwrap();
        entry.accept_assets(&request, Some(b"{}"), cx);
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
        label: &'static str,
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
            if active && entry.assets.failures >= 3 {
                "Trust failed"
            } else if active {
                "Trusted"
            } else {
                "Trust…"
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
            let status = entry.assets.loaded.map_or_else(
                || {
                    if entry.text.is_none() || entry.failure.is_some() {
                        "File unavailable".into()
                    } else if entry.assets.failures >= 3 {
                        "Could not verify the file. Revoke and trust again to retry.".into()
                    } else {
                        "Checking the file and loading resources…".into()
                    }
                },
                |(loaded, count)| {
                    if count == 0 {
                        "File verified".into()
                    } else {
                        format!("{loaded} of {count} resources loaded")
                    }
                },
            );
            let scope = if grant.file.is_some() {
                "This file"
            } else {
                "All HTML files"
            };
            panel = panel.child(format!(
                "{scope} · {} and subfolders · {status}",
                grant.root
            ));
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
        assert!(pane.asset_request(&grants, now).is_none());
        let now = now + super::REREAD;
        assert!(pane.asset_request(&grants, now).is_some());
        pane.assets.failures = 3;
        assert!(pane.asset_request(&grants, now).is_none());
        pane.assets.embedded = Some("embedded".into());
        pane.revoke_html();
        assert!(pane.assets.embedded.is_none());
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
