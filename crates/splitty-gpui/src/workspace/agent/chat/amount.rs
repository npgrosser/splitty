//! How much has changed on the branch of the agent, beside its name. The
//! service of the agent's machine counts, which runs Git. So the chat asks only
//! on an occasion.
use super::*;
use splitty_client_core::native_workspace::{CheckoutQuestion, Summary};

#[derive(Default)]
pub(in crate::workspace::agent) struct Amount {
    /// The user sees this chat.
    sight: bool,
    /// The agent worked or waited for the user at the last look.
    busy: bool,
    /// The service has still to be asked.
    due: bool,
    /// The folder that the answer is about, and the branch in it.
    place: Option<(String, String)>,
    found: Option<Summary>,
    asked: Option<gpui::Task<()>>,
}

impl Amount {
    fn see(&mut self, sight: bool) {
        self.due = sight && (self.due || !self.sight);
        self.sight = sight;
    }

    /// The end of a turn and another branch or folder are occasions too.
    fn follow(&mut self, busy: bool, place: Option<(String, String)>) {
        let ended = std::mem::replace(&mut self.busy, busy) && !busy;
        // A chat that is coming back does not know its folder yet, and then not
        // the branch there. The numbers stand until it does.
        let other = place.is_some() && self.place != place;
        if other {
            self.place = place;
            self.found = None;
            self.asked = None;
        }
        self.due |= self.sight && (ended || other);
    }
}

impl Panel {
    pub(in crate::workspace::agent) fn sync_amount(
        &mut self,
        visible: bool,
        cx: &mut Context<Self>,
    ) {
        self.amount.see(visible);
        self.follow_amount(cx);
    }

    /// Called with every news of the agent and when the chat comes into sight.
    pub(in crate::workspace::agent) fn follow_amount(&mut self, cx: &mut Context<Self>) {
        let branch = self.frame.checkout.as_ref();
        let branch = branch.map(|checkout| checkout.name.clone());
        let busy = self.active() || self.blocked();
        let place = self.folder().zip(branch);
        self.amount.follow(busy, place.clone());
        let awake = self.resume.is_none() && self.restoring.is_none();
        let Some((folder, _)) = place.filter(|_| awake && self.amount.due) else {
            return;
        };
        let (reply, mut answer) = mpsc::channel(1);
        let question = CheckoutQuestion::Summary {
            directory: folder,
            base: None,
            reply,
        };
        self.amount.due = false;
        self.amount.asked = Some(cx.spawn(async move |panel, cx| {
            let answer = answer.recv().await;
            let _ = panel.update(cx, |panel, cx| match answer {
                // The next news of the agent leads to another try.
                Some(Err(code)) if code == "busy" => panel.amount.due = true,
                // Without numbers there is only the name.
                answer => {
                    panel.amount.found = answer.and_then(Result::ok);
                    cx.notify();
                }
            });
        }));
        let (owner, source) = (self.owner.clone(), self.route.source_token());
        cx.defer(move |cx| {
            let _ = owner.update(cx, |workspace, _| workspace.ask_checkout(source, question));
        });
    }

    /// What has changed on the branch on display.
    pub(super) fn amount(&self) -> Option<&Summary> {
        let found = self.amount.found.as_ref();
        found.filter(|summary| summary.files > 0)
    }
}

/// The same in words.
pub(super) fn in_words(summary: &Summary) -> String {
    let files = match summary.files {
        1 => "1 file".to_owned(),
        files => format!("{files} files"),
    };
    let files = match summary.incomplete {
        true => format!("at least {files}"),
        false => files,
    };
    match &summary.standing.since {
        Some(since) => format!("{files} changed since it left {}", since.name),
        None => format!("{files} changed since the last commit"),
    }
}

#[cfg(test)]
mod tests {
    use super::{in_words, Summary};

    #[test]
    fn where_more_can_have_changed_it_says_so() {
        for (files, incomplete, says) in [
            (1, false, "1 file changed since the last commit"),
            (4, true, "at least 4 files changed since the last commit"),
        ] {
            let summary = Summary {
                files,
                incomplete,
                ..Default::default()
            };
            assert_eq!(in_words(&summary), says);
        }
    }
}
