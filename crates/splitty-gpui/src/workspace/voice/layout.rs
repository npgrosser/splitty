//! What the assistant changes about the window itself: where panes and Screens
//! are, and what is shown beside the terminals.
use super::acts::{failed, CameTo, Done, GONE, SETTLES};
use super::names::Known;
use super::*;
use crate::workspace::hosts::{HostAction, HostGroupTarget};
use crate::workspace::transfer::pane_cwd;
use splitty_client_core::assistant::{Place, View};
use splitty_client_core::external_links::{named_file, LinkedFile};
use splitty_client_core::workspace::PaneKey;
use std::collections::HashSet;

/// So often is looked whether something has come.
const AGAIN: Duration = Duration::from_millis(80);

/// The file or folder on the computer of a pane that works in `folder`.
fn located(path: &str, folder: Option<&str>) -> Option<LinkedFile> {
    let path = match path.trim_end_matches('/') {
        "." => folder?,
        "" => "/",
        path => return named_file(path, folder),
    };
    Some(LinkedFile {
        path: path.to_owned(),
        place: None,
    })
}

impl Workspace {
    /// The panes of a Screen that are there, whatever they show.
    fn panes_on(&self, screen: &ScreenKey) -> HashSet<PaneKey> {
        let source = self.model_for_source(screen.source_id());
        let panes = source.and_then(|source| {
            let state = source.screen(screen.screen_id())?.snapshot()?;
            let panes = state.panes.iter();
            Some(panes.map(|(id, _)| source.pane_key(id.as_str())).collect())
        });
        panes.unwrap_or_default()
    }

    /// Wait until something has come of an order. `why` is the answer if
    /// nothing does.
    fn comes_true(
        &self,
        why: &'static str,
        is_done: impl Fn(&Self) -> bool + 'static,
        cx: &mut Context<Self>,
    ) -> Done {
        let since = cx.background_executor().now();
        Done::Later(cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(AGAIN).await;
            let waited = cx.background_executor().now().duration_since(since);
            let is_done = this.read_with(cx, |this, _| is_done(this));
            match is_done {
                Err(_) => return Err(GONE.into()),
                Ok(true) => return Ok(("It is there.".into(), CameTo::Success)),
                Ok(false) if waited >= SETTLES => return Err(why.into()),
                Ok(false) => {}
            }
        }))
    }

    /// Show something in a pane of its own.
    pub(super) fn view_beside(
        &mut self,
        pane: &PaneKey,
        what: &View,
        cx: &mut Context<Self>,
    ) -> Result<Done, String> {
        const NO_TERMINAL: &str = "It has no terminal. Take another pane on that computer";
        let screen = self.screen_of(pane).ok_or(GONE)?;
        let before = self.panes_on(&screen);
        let model = self.model_for_source(pane.source_id()).ok_or(GONE)?;
        let route = model.terminal_token(pane.pane_id()).ok_or(NO_TERMINAL)?;
        let folder = pane_cwd(model, pane.pane_id());
        let why = match what {
            View::Changes => {
                if !self.review_changes(route.source_token(), &screen, pane.pane_id(), cx) {
                    return Err(self.status.clone());
                }
                "Nothing has opened. There may be no changes, or no repository of Git"
            }
            View::File(path) => {
                let locate = |folder: Option<&str>| located(path, folder);
                if !self.open_file(&route, folder, locate, cx) {
                    return Err("This path does not work there. Give the whole path".into());
                }
                "Nothing new has opened. There may be no such file, or it was open already"
            }
            View::Page(page) => {
                if !self.shows_pages(&route) {
                    return Err("Web pages cannot be shown in Splitty here".into());
                }
                self.open_page(&route, page.clone(), cx);
                "Nothing new has opened. The page may be open already"
            }
        };
        let is_open = move |this: &Self| !this.panes_on(&screen).is_subset(&before);
        Ok(self.comes_true(why, is_open, cx))
    }

    pub(super) fn move_pane_to(
        &mut self,
        pane: &PaneKey,
        to: &Place,
        cx: &mut Context<Self>,
    ) -> Result<Done, String> {
        const STAYS: &str = "It has not moved";
        let from = self.screen_of(pane).ok_or(GONE)?;
        let model = self.selected_model().ok_or("No Screen is open")?;
        if let Place::Beside(other, side) = to {
            let drag = model.capture_drag(pane.pane_id()).ok_or(STAYS)?;
            let target = model.slot_for(other.pane_id()).ok_or(GONE)?.to_owned();
            if !model.check_move(&drag, &target, *side).map_err(failed)? {
                return Ok(Done::Now("It is there already.".into()));
            }
            let place = Command::MovePane {
                drag: drag.clone(),
                target,
                placement: *side,
            };
            self.send_captured(drag.source_token(), place, cx);
            return Ok(Done::Now("It is there.".into()));
        }
        let source = model.capture_pane_action(pane.pane_id()).map_err(failed)?;
        let existing = match to {
            Place::Screen(screen) => Some(screen.screen_id()),
            Place::NewScreen | Place::Beside(..) => None,
        };
        self.choose_transfer_captured(source, existing, cx);
        if self.pending_transfer.is_none() {
            return Err(self.status.clone());
        }
        let pane = pane.clone();
        let is_away = move |this: &Self| {
            let now = this.screen_of(&pane);
            this.pending_transfer.is_none() && now.is_some_and(|now| now != from)
        };
        Ok(self.comes_true(STAYS, is_away, cx))
    }

    /// Put a Screen before another one in the list, or at its end.
    pub(super) fn arrange_screen(
        &mut self,
        screen: &ScreenKey,
        before: Option<ScreenKey>,
        cx: &mut Context<Self>,
    ) -> Result<Done, String> {
        let owner = self.lifecycle_token().ok_or("There is no workspace yet")?;
        match self.place_screen(owner, screen.clone(), before, cx) {
            true => Ok(Done::Now("It is there.".into())),
            false => Err("It cannot go there now".into()),
        }
    }

    /// Close the connection to a host. Its Screens run on there.
    pub(super) fn disconnect_from(
        &mut self,
        host: &str,
        cx: &mut Context<Self>,
    ) -> Result<Done, String> {
        const AWAY: &str = "This host is not connected";
        let Known { source, .. } = self.known_host(host).ok_or("This host is gone")?;
        let (source, _) = source.ok_or(AWAY)?;
        let model = self.model.as_ref().ok_or(AWAY)?;
        match HostGroupTarget::capture(model, source) {
            Some(group) => self.close_host(&group, cx),
            // Nothing of it is open here.
            None => {
                let host = model.host(source).ok_or(AWAY)?;
                let release = HostAction::Release(host.action_target().clone());
                self.host_action(release, cx);
            }
        }
        Ok(Done::Now("It is disconnected.".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::located;

    #[test]
    fn a_path_is_meant_from_the_folder_of_its_pane() {
        let folder = Some("/home/someone/code/shop");
        for (path, found) in [
            ("README.md", Some("/home/someone/code/shop/README.md")),
            ("src/", Some("/home/someone/code/shop/src")),
            (
                "../api/Cargo.toml",
                Some("/home/someone/code/api/Cargo.toml"),
            ),
            ("~/notes.md", Some("/home/someone/notes.md")),
            ("/etc/hosts", Some("/etc/hosts")),
            (".", folder),
            ("/", Some("/")),
        ] {
            let located = located(path, folder).map(|file| file.path);
            assert_eq!(located.as_deref(), found, "{path}");
        }
        assert_eq!(located("README.md", None), None);
    }
}
