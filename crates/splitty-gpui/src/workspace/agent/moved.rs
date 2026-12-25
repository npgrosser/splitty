//! A chat goes to another window with its terminal. The panel cannot go along:
//! its inputs, their subscriptions and all its tasks belong to the window. So
//! the other window builds its own and gets what was written in this one.
use super::*;

const MOVED: &str = "Not sent. The chat has moved to this window. Press Enter again.";

#[derive(Default)]
pub(crate) struct Moved {
    /// The chat was on display, and not its terminal.
    shown: bool,
    pub(in crate::workspace) start: Start,
    words: Option<Words>,
}

/// What would be lost with the panel.
struct Words {
    picked: Option<Address>,
    draft_for: Option<Address>,
    new_in: Option<worker::Identity>,
    text: SharedString,
    carried: Option<(Address, (SharedString, Vec<String>))>,
    drafts: HashMap<Address, SharedString>,
    doubtful: HashSet<Address>,
    media: media::Media,
    pending: Vec<Pending>,
    recorded: HashSet<String>,
    problem: Option<SharedString>,
}

impl PaneView {
    /// This window does not show the terminal any more, but another one may.
    pub(in crate::workspace) fn leave(&mut self, window: &mut Window, cx: &mut App) -> Moved {
        self.terminal
            .update(cx, |terminal, _| terminal.cancel_pointer());
        release_terminal(self, cx);
        let before = std::mem::take(&mut self.moved);
        let words = self.agent.take();
        let words = words.map(|panel| panel.update(cx, |panel, cx| panel.pack(window, cx)));
        Moved {
            shown: self.show_agent || before.shown,
            start: match self.agent_start {
                Start::Settled | Start::Moved => Start::Moved,
                _ => Start::None,
            },
            words: words.or(before.words),
        }
    }
}

impl Workspace {
    /// A chat that was on display in another window is so in this one.
    pub(in crate::workspace) fn show_moved_agents(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let moved = self.panes.values().filter(|view| view.moved.shown);
        for route in moved.map(|view| view.route.clone()).collect::<Vec<_>>() {
            self.toggle_agent_surface(&route, window, cx);
        }
    }
}

impl Panel {
    /// The tasks here end with the panel, so what has not gone out comes back.
    /// Nobody can tell the other window whether a text that has begun arrives.
    fn pack(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Words {
        if let Some(at) = self.pending.iter().position(|p| p.sent.is_none()) {
            let begun = self.pending[at].text.is_some();
            self.pending[at].ticket.doubtful |= begun;
            self.bring_back(at, (!begun).then(|| MOVED.into()), window, cx);
        }
        self.media.reading = false;
        // Without a conversation it is about the host of this panel.
        let about_words = place(&self.frame).is_some();
        Words {
            picked: self.picked(),
            draft_for: self.draft_for.take(),
            new_in: self.new_in.take(),
            text: self.draft.read(cx).value(),
            carried: self.carried.take(),
            drafts: std::mem::take(&mut self.drafts),
            doubtful: std::mem::take(&mut self.doubtful),
            media: std::mem::take(&mut self.media),
            pending: std::mem::take(&mut self.pending),
            recorded: std::mem::take(&mut self.settled),
            problem: self.problem.take().filter(|_| about_words),
        }
    }

    pub(super) fn unpack(&mut self, moved: Moved, window: &mut Window, cx: &mut Context<Self>) {
        let Some(words) = moved.words else {
            return;
        };
        self.draft_for = words.draft_for;
        self.new_in = words.new_in;
        self.carried = words.carried;
        self.drafts = words.drafts;
        self.doubtful = words.doubtful;
        self.media = words.media;
        self.pending = words.pending;
        self.settled = words.recorded;
        self.problem = words.problem;
        self.set_draft(words.text, window, cx);
        for p in &self.pending {
            if let Some(sent) = p.sent {
                self.expire(p.entry.id.clone(), sent, cx);
            }
        }
        if words.picked.is_some() {
            self.choose(words.picked, cx);
        }
    }
}

#[cfg(all(test, feature = "ui-test-support"))]
impl Panel {
    /// Out of a window and into the next.
    pub(in crate::workspace) fn fixture_moves(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let moved = Moved {
            words: Some(self.pack(window, cx)),
            ..Moved::default()
        };
        self.unpack(moved, window, cx);
    }
}

#[cfg(all(test, feature = "ui-test-support"))]
mod tests {
    use super::{Address, Moved, Request};
    use crate::workspace::chrome::view_tests::with_view;
    use crate::workspace::command_tests::{attached_model, open_chat, setup, Cli};

    /// The host in the other window knows nothing of a choice by hand, and the
    /// words in sight are for that conversation. Others wait for theirs.
    #[test]
    fn every_conversation_of_a_terminal_keeps_its_words() {
        with_view(|window, view| {
            let mut receiver = setup(window, &view, attached_model());
            let (panel, ..) = open_chat(window, &view, &mut receiver, &mut Cli::default());
            window.update(|window, cx| {
                panel.update(cx, |panel, cx| {
                    let picked = panel.picked().expect("the one of the fixture");
                    let other = Address::new("claude", "other").unwrap();
                    for (address, words) in [(&other, "later"), (&picked, "now")] {
                        panel.select_draft(address, window, cx);
                        panel.set_draft(words.into(), window, cx);
                    }
                    let words = Some(panel.pack(window, cx));
                    let shown = true;
                    let mut requests = panel.fixture_host(cx);
                    panel.set_draft("".into(), window, cx);
                    let moved = Moved {
                        shown,
                        words,
                        ..Moved::default()
                    };
                    panel.unpack(moved, window, cx);
                    assert_eq!(panel.draft_text(cx), "now");
                    let asked = requests.try_recv();
                    assert!(matches!(asked, Ok(Request::Choose(Some(a))) if a == picked));
                    panel.select_draft(&other, window, cx);
                    assert_eq!(panel.draft_text(cx), "later");
                })
            });
        });
    }
}
