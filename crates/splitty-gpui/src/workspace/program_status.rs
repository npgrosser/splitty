//! Program status marks over the records each connection reports: a pane's
//! tab and its row in the Drawer show its program's state before the title, a
//! Screen and a host group show that a pane in them waits for the user. A `done`
//! or failed mark goes once the pane is seen, as an unread notification does.
use super::*;
use splitty_client_core::{
    notifications::Severity,
    workspace::{ProgramState, ProgramStatus},
};

/// How the host lists word a Screen with a waiting pane.
pub(super) const WAITING: &str = "Waiting";
/// The marks have the size of the Drawer's pane badge.
const TAB_STATUS_DOT: f32 = super::drawer::PANE_BADGE;

/// The glyphs of a program's state, all in the terminal face the app carries,
/// so they are monochrome and present on every platform.
const GLYPH_PROGRAM: &str = "\u{2736}";
const GLYPH_DONE: &str = "\u{2713}";
const GLYPH_ERROR: &str = "\u{2715}";
/// One breath of a working program's glyph.
const WORKING_PULSE: std::time::Duration = std::time::Duration::from_millis(1600);

/// What the icon place before a pane's title shows, on its tab and on its
/// row in the Drawer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum TitleMark {
    /// A program that works, waits, or has an unseen `done` or failed record.
    Status(ProgramState),
    /// A program that reports its status and is at rest.
    Idle,
    /// The title's own leading icon.
    Icon(char),
}

/// The mark of a pane whose session holds a record in `record`, `unseen`
/// when that record still shows, and whose title starts with `icon`. A
/// state the user has to notice takes the place; at rest the title's own
/// icon keeps it. An agent has a mark without a record as well: a spinner in
/// its title, a Braille pattern, says that it works.
pub(super) fn title_mark(
    record: Option<ProgramState>,
    unseen: bool,
    icon: Option<char>,
    is_agent: bool,
) -> Option<TitleMark> {
    match record {
        Some(state @ (ProgramState::Working | ProgramState::Blocked)) => {
            Some(TitleMark::Status(state))
        }
        Some(state @ (ProgramState::Done | ProgramState::Error)) if unseen => {
            Some(TitleMark::Status(state))
        }
        None if is_agent && matches!(icon, Some('\u{2800}'..='\u{28ff}')) => {
            Some(TitleMark::Status(ProgramState::Working))
        }
        None if !is_agent => icon.map(TitleMark::Icon),
        _ => Some(icon.map_or(TitleMark::Idle, TitleMark::Icon)),
    }
}

/// A mark's glyph in its font and color. An agent colors its sign, so that its
/// tab is known at a glance while the sign keeps its own shape and motion.
/// Other icons of a title have the color of their surroundings. What the user
/// has to notice keeps the color of its state.
pub(super) fn title_mark_glyph(mark: TitleMark, agent: Option<SignColors>, cx: &App) -> AnyElement {
    let sign = agent.unwrap_or(SignColors {
        work: cx.theme().foreground,
        rest: cx.theme().muted_foreground,
    });
    let (glyph, color) = match mark {
        TitleMark::Icon(icon) => {
            return div()
                .when_some(agent, |icon, agent| icon.text_color(agent.rest))
                .when_some(super::drawer::title_icon_family(), |icon, family| {
                    icon.font_family(family)
                })
                .child(icon.to_string())
                .into_any_element();
        }
        TitleMark::Idle => (GLYPH_PROGRAM, sign.rest),
        TitleMark::Status(ProgramState::Working) => (GLYPH_PROGRAM, sign.work),
        TitleMark::Status(state) => (
            match state {
                ProgramState::Done => GLYPH_DONE,
                ProgramState::Error => GLYPH_ERROR,
                _ => GLYPH_PROGRAM,
            },
            super::unread::severity_color(severity(state), cx),
        ),
    };
    let glyph = div()
        .font_family(crate::terminal::terminal_family(cx))
        .text_color(color)
        .child(glyph);
    if mark == TitleMark::Status(ProgramState::Working) {
        super::working::Pulse {
            glyph,
            period: WORKING_PULSE,
            bright: sign.work,
            rest: sign.rest,
        }
        .into_any_element()
    } else {
        glyph.into_any_element()
    }
}

/// The colors of a program's sign, at work and at rest.
#[derive(Clone, Copy)]
pub(super) struct SignColors {
    pub work: Hsla,
    pub rest: Hsla,
}

impl SignColors {
    /// An agent's colors, the same in a tab and in the Drawer. The tool's own
    /// color means that the agent works. At rest it fades halfway into
    /// `muted`, the theme's quiet text: the tool is still known by it, and
    /// among many agents those at work and the states to notice stand out.
    pub(super) fn of_agent(cli: &str, muted: u32, cx: &App) -> Self {
        let work = super::shell_profiles::agent_color(cli, cx);
        let rest = Hsla::from(rgb(muted)).blend(work.opacity(0.5));
        Self { work, rest }
    }
}

fn severity(state: ProgramState) -> Severity {
    match state {
        ProgramState::Idle | ProgramState::Working => Severity::Info,
        ProgramState::Blocked => Severity::Warning,
        ProgramState::Done => Severity::Success,
        ProgramState::Error => Severity::Error,
    }
}

impl Workspace {
    /// The status a pane shows as one the user has to notice: none for an
    /// idle program, none for a `done` or failed record the user saw.
    pub(super) fn tab_program_status(&self, pane: &PaneKey) -> Option<&ProgramStatus> {
        self.shown_program_status(pane.source_id(), pane.pane_id())
    }

    fn shown_program_status(&self, source: SourceId, pane: &str) -> Option<&ProgramStatus> {
        let source = self.model.as_ref()?.source(source)?;
        self.program_status_seen
            .shown(source, pane)
            .filter(|status| status.state() != ProgramState::Idle)
    }

    /// Whether a pane on `screen` waits for the user.
    pub(super) fn screen_blocked(&self, screen: &ScreenKey) -> bool {
        self.model
            .as_ref()
            .and_then(|model| model.source(screen.source_id()))
            .is_some_and(|source| source.blocked_screens().contains(screen.screen_id()))
    }

    /// Whether a pane on a Screen of `source` waits for the user, also on a
    /// Screen this window has not opened.
    pub(super) fn source_blocked(&self, source: SourceId) -> bool {
        self.model
            .as_ref()
            .and_then(|model| model.source(source))
            .is_some_and(|source| !source.blocked_screens().is_empty())
    }

    /// Whether a pane on a host's Screen waits for the user, opened or not.
    pub(super) fn host_screen_blocked(&self, target: &str, screen: &str) -> bool {
        self.model
            .as_ref()
            .and_then(|model| model.source(model.source_for_target(target)?))
            .is_some_and(|source| source.blocked_screens().contains(screen))
    }

    /// A seen pane's `done` or failed record counts as seen.
    pub(super) fn see_program_status(&mut self, pane: &PaneKey) -> bool {
        let Some(source) = self
            .model
            .as_ref()
            .and_then(|model| model.source(pane.source_id()))
        else {
            return false;
        };
        self.program_status_seen.see(source, pane.pane_id())
    }

    /// The mark before the title of a pane of `source`, whose title starts
    /// with `icon`.
    pub(super) fn pane_title_mark(
        &self,
        source: SourceId,
        pane: &str,
        icon: Option<char>,
        is_agent: bool,
    ) -> Option<TitleMark> {
        let record = self
            .model
            .as_ref()
            .and_then(|model| model.source(source))
            .and_then(|source| source.session_program_status(source.session_for(pane)?))
            .map(|status| status.state());
        title_mark(
            record,
            self.shown_program_status(source, pane).is_some(),
            icon,
            is_agent,
        )
    }

    /// The mark before a tab's title; a program's state explains itself on
    /// hover.
    pub(super) fn render_tab_mark(
        &self,
        pane: &PaneKey,
        icon: Option<char>,
        cx: &App,
    ) -> Option<AnyElement> {
        if self.is_unsaved(pane) {
            let id = format!("tab-unsaved-{}", pane.pane_id());
            return Some(render_dot(id, cx.theme().warning, NOT_SAVED));
        }
        if self.document_waits(pane) {
            let id = format!("tab-waiting-{}", pane.pane_id());
            let color = super::unread::severity_color(Severity::Info, cx);
            return Some(render_dot(id, color, NEW_DOCUMENT));
        }
        if self.folder_path(pane).is_some() {
            return Some(
                Icon::new(IconName::Folder)
                    .size(chrome_rems(13.))
                    .text_color(rgb(self.appearance.accent))
                    .into_any_element(),
            );
        }
        let agent = self.pane_agent(pane, cx);
        let mark = self.pane_title_mark(pane.source_id(), pane.pane_id(), icon, agent.is_some())?;
        let colors = agent.map(|cli| SignColors::of_agent(cli, self.appearance.muted, cx));
        let glyph = title_mark_glyph(mark, colors, cx);
        let (TitleMark::Status(_) | TitleMark::Idle) = mark else {
            return Some(glyph);
        };
        let summary = self.tab_program_status(pane).map_or_else(
            || agent.map_or("Idle", super::agent::backend_name).into(),
            |status| status.summary(),
        );
        let state = match mark {
            TitleMark::Status(state) => state.as_str(),
            _ => "rest",
        };
        let pane_id = pane.pane_id().to_owned();
        Some(
            div()
                .id(SharedString::from(format!("tab-status-{pane}")))
                .when(cfg!(all(test, feature = "ui-test-support")), |mark| {
                    mark.debug_selector(move || format!("tab-status-{pane_id}-{state}"))
                })
                .child(glyph)
                .tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(summary.clone()).build(window, cx)
                })
                .into_any_element(),
        )
    }

    /// The Drawer's mark for a Screen or a host group with a waiting pane.
    pub(super) fn render_blocked_mark(&self, id: String, cx: &App) -> AnyElement {
        let color = super::unread::severity_color(Severity::Warning, cx);
        render_dot(id, color, "A program is waiting for you")
    }

    /// Whether a document has arrived behind the tab that its group shows.
    pub(super) fn document_waits(&self, pane: &PaneKey) -> bool {
        let source = self
            .model
            .as_ref()
            .and_then(|model| model.source(pane.source_id()));
        source.is_some_and(|source| source.document_waits(pane.pane_id()))
    }
}

/// What the mark of a document says that was not in front yet.
pub(super) const NEW_DOCUMENT: &str = "New document";

/// What the mark of a file says that the user has changed.
pub(super) const NOT_SAVED: &str = "Not saved";

pub(super) fn render_dot(id: String, color: Hsla, says: impl Into<SharedString>) -> AnyElement {
    let says = says.into();
    div()
        .id(SharedString::from(id.clone()))
        .when(cfg!(all(test, feature = "ui-test-support")), |mark| {
            mark.debug_selector(move || id.clone())
        })
        .flex_none()
        .size(chrome_rems(TAB_STATUS_DOT))
        .rounded_full()
        .bg(color)
        .tooltip(move |window, cx| {
            gpui_kit::component::tooltip::Tooltip::new(says.clone()).build(window, cx)
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{title_mark, ProgramState, TitleMark};

    #[test]
    fn a_state_to_notice_takes_the_icon_place_and_rest_leaves_it_to_the_title() {
        // The same for an agent and any other program.
        let title_mark = |record, unseen, icon| {
            let marks = [false, true].map(|agent| title_mark(record, unseen, icon, agent));
            assert_eq!(marks[0], marks[1]);
            marks[0]
        };
        for state in [ProgramState::Working, ProgramState::Blocked] {
            for unseen in [true, false] {
                assert_eq!(
                    title_mark(Some(state), unseen, Some('⚡')),
                    Some(TitleMark::Status(state))
                );
            }
        }
        for state in [ProgramState::Done, ProgramState::Error] {
            assert_eq!(
                title_mark(Some(state), true, Some('⚡')),
                Some(TitleMark::Status(state))
            );
            assert_eq!(title_mark(Some(state), false, None), Some(TitleMark::Idle));
            assert_eq!(
                title_mark(Some(state), false, Some('⚡')),
                Some(TitleMark::Icon('⚡'))
            );
        }
        assert_eq!(
            title_mark(Some(ProgramState::Idle), true, None),
            Some(TitleMark::Idle)
        );
        assert_eq!(
            title_mark(Some(ProgramState::Idle), true, Some('⚡')),
            Some(TitleMark::Icon('⚡'))
        );
        assert_eq!(
            title_mark(None, false, Some('⚡')),
            Some(TitleMark::Icon('⚡'))
        );
    }

    #[test]
    fn an_agent_without_a_report_has_a_sign_and_works_while_its_title_spins() {
        let working = Some(TitleMark::Status(ProgramState::Working));
        assert_eq!(title_mark(None, false, None, true), Some(TitleMark::Idle));
        assert_eq!(title_mark(None, false, Some('⠋'), true), working);
        // What it reports outweighs its title.
        let idle = Some(ProgramState::Idle);
        let spins = Some(TitleMark::Icon('⠋'));
        assert_eq!(title_mark(idle, false, Some('⠋'), true), spins);
        // Other programs keep what their title shows.
        assert_eq!(title_mark(None, false, Some('⠋'), false), spins);
        assert_eq!(title_mark(None, false, None, false), None);
    }
}
