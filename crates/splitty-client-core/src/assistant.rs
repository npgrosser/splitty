//! What the assistant knows of a window and what it can do there. A model asks
//! for actions. Here is decided which of them exist, what they are about now,
//! which of them wait for the user, and what is still to be done.
//!
//! What a user can reach without saying more is a command of the application,
//! and the model runs that one. It has an action of its own where it has to say
//! more: which one, or which words.
mod action;
mod files;
mod gate;
mod goals;
mod prompt;
mod scene;
mod words;

pub use action::{Action, Beside, Place, Shot, Stroke, Target, View, Wish, NO_AGENT, NO_PROGRAM};
pub use files::{became, Back, Explorer, Files, LastMove, Those};
pub use gate::{
    answered, gives_a_task, question, Deed, Gate, CHANGED, PICTURED, RESTLESS, UNSEEN, UNSTEADY,
};
pub use goals::{asks_something, is_among, is_same, Goal, Goals, Outcome, Stage, Told};
pub use prompt::{instructions, search_rules, tools};
pub use scene::{exact, Content, Fact, Host, Ids, Link, Pane, Scene, Screen, Template};
pub use words::{is_stop, reply, typed};

use crate::keymap::Command;
use crate::settings::SettingsField;

/// The commands that the model can run. The others have an action that says
/// more, type, end the application, or let the model do more by itself.
fn commands() -> impl Iterator<Item = Command> {
    use Command::*;
    let commands = Command::all().into_iter();
    commands.filter(|command| {
        !matches!(
            command,
            NewScreen
                | SelectScreen(_)
                | RenameScreen
                | CloseScreen
                | CloseTab
                | MoveTabToScreen
                | SplitRight
                | SplitDown
                | TerminalInAgentFolder
                | Paste
                | FileExplorer
                | NewFolder
                | RenameFile
                | Download
                | ReviewChanges
                | CompareBranch
                | Assistant
                | AskWhenRisky
                | Dictate
                | SaveTemplate
                | CloseWindow
                | Quit
        )
    })
}

/// The settings that the model can change. The others are about what may run
/// or connect by itself, or have no value that can be said.
fn settings() -> impl Iterator<Item = SettingsField> {
    use SettingsField::*;
    let fields = SettingsField::ALL.into_iter();
    fields.filter(|field| {
        !matches!(
            field,
            RunHtml
                | ReconnectHosts
                | AutoForwardPorts
                | ReachOpenScreens
                | AgentsEnabled
                | BackgroundImage
        )
    })
}

#[cfg(test)]
mod tests;
