//! The user's choice that HTML files do not run by themselves, for all windows
//! of the app from the click on.
//!
//! A window goes by the settings that it has read last, and those are older
//! than the click. A window that opens now even starts with them. So "off"
//! counts here until there are settings that were read after the change and say
//! otherwise. The other direction needs no such care.
use super::*;
use splitty_client_core::{
    local_service::{SettingsWriteOutcome, SettingsWriteResult},
    settings::{SettingsField, SettingsValue},
};

/// The changes to "off" of one connection to the service.
struct Off {
    connection: Uuid,
    /// Those that the service has not answered yet.
    asked: Vec<Uuid>,
    /// The first settings that were read after the others.
    generation: u64,
}

#[derive(Default)]
struct HtmlOff(Option<Off>);
impl Global for HtmlOff {}

impl HtmlOff {
    fn ask(&mut self, connection: Uuid, request: Uuid) {
        let off = self.0.take().filter(|off| off.connection == connection);
        let mut off = off.unwrap_or(Off {
            connection,
            asked: Vec::new(),
            generation: 0,
        });
        off.asked.push(request);
        self.0 = Some(off);
    }

    /// One of them has an answer, or none will come. The settings of
    /// `generation` tell what has become of it; without one it was never sent.
    fn answer(&mut self, request: Uuid, generation: Option<u64>) {
        let Some(off) = &mut self.0 else {
            return;
        };
        let count = off.asked.len();
        off.asked.retain(|asked| *asked != request);
        if off.asked.len() == count {
            return;
        }
        off.generation = off.generation.max(generation.unwrap_or(0));
        if off.asked.is_empty() && off.generation == 0 {
            self.0 = None;
        }
    }

    /// The service has told its settings. Those of another connection come from
    /// a later one, which nothing of the earlier one reaches any more.
    fn learn(&mut self, connection: Uuid, generation: u64, runs: bool) {
        let Some(off) = &mut self.0 else {
            return;
        };
        if off.connection == connection {
            if !off.asked.is_empty() || generation < off.generation {
                return;
            }
            if !runs {
                off.generation = generation;
                return;
            }
        }
        self.0 = None;
    }
}

/// Whether the user has turned it off, as far as the settings do not tell yet.
pub(super) fn holds(cx: &App) -> bool {
    cx.try_global::<HtmlOff>()
        .is_some_and(|off| off.0.is_some())
}

pub(super) fn ask(connection: Uuid, request: Uuid, cx: &mut App) {
    cx.default_global::<HtmlOff>().ask(connection, request);
}

/// Also for a window that has closed since.
pub(crate) fn answer(result: &SettingsWriteResult, cx: &mut App) {
    // The service has seen everything else, and may have saved it.
    let was_sent = result.generation() > 0
        || !matches!(result.outcome(), SettingsWriteOutcome::Rejected { .. });
    let generation = was_sent.then(|| result.generation().max(1));
    let off = cx.default_global::<HtmlOff>();
    off.answer(result.request_id(), generation);
}

pub(super) fn never_sent(request: Uuid, cx: &mut App) {
    cx.default_global::<HtmlOff>().answer(request, None);
}

pub(super) fn learn(told: &AppearanceSnapshot, cx: &mut App) {
    let (connection, generation) = (told.connection_id(), told.generation());
    let runs = told.value(SettingsField::RunHtml) == Some(SettingsValue::Bool(true));
    let off = cx.default_global::<HtmlOff>();
    off.learn(connection, generation, runs);
}

#[cfg(test)]
mod tests {
    use super::HtmlOff;
    use uuid::Uuid;

    /// settings, HTML Files That Run By Themselves: "off" ends with settings
    /// from after the change that say "on", and with nothing else.
    #[test]
    fn off_holds_until_later_settings_say_on() {
        let (here, first, second) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let mut off = HtmlOff::default();
        off.learn(here, 1, true);
        assert!(off.0.is_none());
        off.ask(here, first);
        off.learn(here, 9, true);
        assert!(off.0.is_some(), "there is no answer yet");
        // Another window has asked for the same, and the service was busy.
        off.ask(here, second);
        off.answer(first, Some(10));
        off.learn(here, 10, true);
        off.answer(second, None);
        off.answer(Uuid::new_v4(), None);
        off.learn(here, 9, true);
        assert!(off.0.is_some(), "these are from before");
        // What was read then says so as well, and what was read before that
        // counts no more.
        off.learn(here, 12, false);
        off.learn(here, 11, true);
        assert!(off.0.is_some());
        off.learn(here, 13, true);
        assert!(off.0.is_none());

        off.ask(here, first);
        off.answer(first, None);
        assert!(off.0.is_none(), "it was never sent");
        // The connection has ended with the answer.
        off.ask(here, first);
        off.learn(second, 1, true);
        assert!(off.0.is_none());
        off.ask(here, first);
        off.ask(second, second);
        off.answer(second, Some(2));
        off.learn(second, 2, true);
        assert!(off.0.is_none());
    }
}
