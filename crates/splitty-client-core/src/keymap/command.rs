//! The registry: every command a key can run, with its stable id, title,
//! category and default keys per platform.
use super::{Chord, Platform};

/// A neighbor of the focused pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

/// The groups the commands are listed in, in this order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Category {
    Screens,
    Tabs,
    Panes,
    Terminal,
    Files,
    Voice,
    View,
    Window,
}

impl Category {
    pub fn title(self) -> &'static str {
        match self {
            Self::Screens => "Screens",
            Self::Tabs => "Tabs",
            Self::Panes => "Panes",
            Self::Terminal => "Terminal",
            Self::Files => "Files",
            Self::Voice => "Voice",
            Self::View => "View",
            Self::Window => "Window",
        }
    }
}

/// A command of the window. The declaration order is the registry's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Command {
    NewScreen,
    NextScreen,
    PreviousScreen,
    /// Screen 1 to 9 of the Drawer's order.
    SelectScreen(u8),
    CloseScreen,
    RenameScreen,
    MoveScreenUp,
    MoveScreenDown,
    /// Hand the shown Screen to a new window of the application.
    MoveScreenToNewWindow,
    /// Hand the shown Screen to the application's next window.
    MoveScreenToNextWindow,
    /// Hand every Screen of the shown Screen's group (the local Screens, or
    /// those of its host) to a new window.
    MoveScreenGroupToNewWindow,
    /// Hand that group to the application's next window.
    MoveScreenGroupToNextWindow,
    NewTab,
    NewTabWithProfile,
    CloseTab,
    CloseOtherTabs,
    NextTab,
    PreviousTab,
    /// The tabs of all Screens, the one used last first.
    RecentTabs,
    MoveTabRight,
    MoveTabLeft,
    MoveTabToScreen,
    SplitRight,
    SplitDown,
    FocusPane(Direction),
    /// See the focused tab group alone, or the whole layout again.
    MaximizePane,
    /// Put the focused tab group aside.
    MinimizeGroup,
    /// Have the group back that was put aside last.
    RestoreMinimized,
    FloatPane,
    ArrangePanes,
    /// Take room from the group beside the focused one, or give it some.
    WidenGroup,
    NarrowGroup,
    HeightenGroup,
    ShortenGroup,
    /// Give all groups of each split the same size.
    EqualizeGroups,
    ToggleScratchpad,
    /// Give the scratchpad of the focused pane more of it, or less.
    HeightenScratchpad,
    ShortenScratchpad,
    ToggleAgentChat,
    /// A new terminal in the folder in which the agent of the focused pane works.
    TerminalInAgentFolder,
    /// A picture of the focused pane as the window draws it.
    CopyPaneScreenshot,
    SavePaneScreenshot,
    Find,
    Copy,
    Paste,
    ClearBuffer,
    ScrollPageUp,
    ScrollPageDown,
    ScrollTop,
    ScrollBottom,
    CopyWorkingDirectory,
    OpenSelectionInViewer,
    /// The folder of the focused pane, in a file explorer.
    FileExplorer,
    /// The files that the window has shown of the focused pane's machine.
    RecentFiles,
    /// In the explorer in use, as are the next ones.
    NewFile,
    NewFolder,
    RenameFile,
    /// Save what is chosen, or the file of the focused pane, on this computer.
    Download,
    UploadFiles,
    UploadFolder,
    /// Take back the last move or new name of this window.
    UndoMove,
    /// What Git knows as changed in the folder of the focused pane.
    ReviewChanges,
    /// The same against a branch or worktree that the user chooses.
    CompareBranch,
    /// List only what has changed, or everything again.
    ChangedFilesOnly,
    /// The field that takes a request in writing, or a spoken one while its
    /// key is held.
    Assistant,
    /// How much the assistant asks about before it does it.
    AskWhenRisky,
    ReviewMessages,
    AskEveryTime,
    /// Write what is spoken where the keyboard is.
    Dictate,
    ToggleDrawer,
    FocusDrawer,
    Agents,
    Hosts,
    Templates,
    /// Keep the layout of the shown Screen in the library.
    SaveTemplate,
    Settings,
    CommandPalette,
    KeyboardShortcuts,
    ConnectHost,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    ToggleFullScreen,
    MaximizeWindow,
    MinimizeWindow,
    /// Give the window its normal size, also from the full screen.
    RestoreWindow,
    CopyWindowScreenshot,
    SaveWindowScreenshot,
    /// Another window of the application, with a new local Screen.
    NewWindow,
    /// Close the window; its Screens go to another window while there is one.
    CloseWindow,
    Quit,
}

const DIRECTIONS: [Direction; 4] = [
    Direction::Left,
    Direction::Right,
    Direction::Up,
    Direction::Down,
];

impl Command {
    /// Commands supported by this desktop, in registry order.
    pub fn all() -> Vec<Command> {
        use Command::*;
        let mut all = vec![NewScreen, NextScreen, PreviousScreen];
        all.extend((1..=9).map(SelectScreen));
        all.extend([
            CloseScreen,
            RenameScreen,
            MoveScreenUp,
            MoveScreenDown,
            MoveScreenToNewWindow,
            MoveScreenToNextWindow,
            MoveScreenGroupToNewWindow,
            MoveScreenGroupToNextWindow,
            NewTab,
            NewTabWithProfile,
            CloseTab,
            CloseOtherTabs,
            NextTab,
            PreviousTab,
            RecentTabs,
            MoveTabRight,
            MoveTabLeft,
            MoveTabToScreen,
            SplitRight,
            SplitDown,
        ]);
        all.extend(DIRECTIONS.map(FocusPane));
        all.extend([
            MaximizePane,
            MinimizeGroup,
            RestoreMinimized,
            FloatPane,
            ArrangePanes,
            WidenGroup,
            NarrowGroup,
            HeightenGroup,
            ShortenGroup,
            EqualizeGroups,
            ToggleScratchpad,
            HeightenScratchpad,
            ShortenScratchpad,
            ToggleAgentChat,
            TerminalInAgentFolder,
            CopyPaneScreenshot,
            SavePaneScreenshot,
            Find,
            Copy,
            Paste,
            ClearBuffer,
            ScrollPageUp,
            ScrollPageDown,
            ScrollTop,
            ScrollBottom,
            CopyWorkingDirectory,
            OpenSelectionInViewer,
            FileExplorer,
            RecentFiles,
            NewFile,
            NewFolder,
            RenameFile,
            Download,
            UploadFiles,
            UploadFolder,
            UndoMove,
            ReviewChanges,
            CompareBranch,
            ChangedFilesOnly,
        ]);
        // The app for Android has no speech.
        if !cfg!(target_os = "android") {
            all.extend([
                Assistant,
                AskWhenRisky,
                ReviewMessages,
                AskEveryTime,
                Dictate,
            ]);
        }
        all.extend([
            ToggleDrawer,
            FocusDrawer,
            Agents,
            Hosts,
            Templates,
            SaveTemplate,
            Settings,
            CommandPalette,
            KeyboardShortcuts,
            ConnectHost,
            ZoomIn,
            ZoomOut,
            ZoomReset,
            ToggleFullScreen,
            MaximizeWindow,
            MinimizeWindow,
            RestoreWindow,
            CopyWindowScreenshot,
            SaveWindowScreenshot,
            NewWindow,
            CloseWindow,
            Quit,
        ]);
        all
    }

    /// The stable id a keybindings file stores, such as `screen.select.3`.
    pub fn id(self) -> String {
        use Command::*;
        let id = match self {
            SelectScreen(index) => return format!("screen.select.{index}"),
            FocusPane(direction) => {
                return format!(
                    "pane.focus-{}",
                    match direction {
                        Direction::Left => "left",
                        Direction::Right => "right",
                        Direction::Up => "up",
                        Direction::Down => "down",
                    }
                )
            }
            NewScreen => "screen.new",
            NextScreen => "screen.next",
            PreviousScreen => "screen.previous",
            CloseScreen => "screen.close",
            RenameScreen => "screen.rename",
            MoveScreenUp => "screen.move-up",
            MoveScreenDown => "screen.move-down",
            MoveScreenToNewWindow => "screen.move-to-new-window",
            MoveScreenToNextWindow => "screen.move-to-next-window",
            MoveScreenGroupToNewWindow => "screen.move-group-to-new-window",
            MoveScreenGroupToNextWindow => "screen.move-group-to-next-window",
            NewTab => "tab.new",
            NewTabWithProfile => "tab.new-with-profile",
            CloseTab => "tab.close",
            CloseOtherTabs => "tab.close-others",
            NextTab => "tab.next",
            PreviousTab => "tab.previous",
            RecentTabs => "tab.recent",
            MoveTabRight => "tab.move-right",
            MoveTabLeft => "tab.move-left",
            MoveTabToScreen => "tab.move-to-screen",
            SplitRight => "pane.split-right",
            SplitDown => "pane.split-down",
            MaximizePane => "pane.maximize",
            MinimizeGroup => "pane.minimize",
            RestoreMinimized => "pane.restore-minimized",
            FloatPane => "pane.float",
            ArrangePanes => "pane.arrange",
            WidenGroup => "pane.widen",
            NarrowGroup => "pane.narrow",
            HeightenGroup => "pane.heighten",
            ShortenGroup => "pane.shorten",
            EqualizeGroups => "pane.equalize",
            ToggleScratchpad => "pane.scratchpad",
            HeightenScratchpad => "pane.heighten-scratchpad",
            ShortenScratchpad => "pane.shorten-scratchpad",
            ToggleAgentChat => "pane.toggle-agent-chat",
            TerminalInAgentFolder => "pane.terminal-in-agent-folder",
            CopyPaneScreenshot => "pane.copy-screenshot",
            SavePaneScreenshot => "pane.save-screenshot",
            Find => "terminal.find",
            Copy => "terminal.copy",
            Paste => "terminal.paste",
            ClearBuffer => "terminal.clear",
            ScrollPageUp => "terminal.scroll-page-up",
            ScrollPageDown => "terminal.scroll-page-down",
            ScrollTop => "terminal.scroll-top",
            ScrollBottom => "terminal.scroll-bottom",
            CopyWorkingDirectory => "terminal.copy-directory",
            OpenSelectionInViewer => "terminal.open-viewer",
            FileExplorer => "file.explorer",
            RecentFiles => "file.recent",
            NewFile => "file.new",
            NewFolder => "file.new-folder",
            RenameFile => "file.rename",
            Download => "file.download",
            UploadFiles => "file.upload",
            UploadFolder => "file.upload-folder",
            UndoMove => "file.undo",
            ReviewChanges => "terminal.review-changes",
            CompareBranch => "file.compare-branch",
            ChangedFilesOnly => "file.changed-only",
            Assistant => "voice.assistant",
            AskWhenRisky => "voice.ask-when-risky",
            ReviewMessages => "voice.review-messages",
            AskEveryTime => "voice.ask-every-time",
            Dictate => "voice.dictate",
            ToggleDrawer => "drawer.toggle",
            FocusDrawer => "drawer.focus",
            Agents => "view.agents",
            Hosts => "view.hosts",
            Templates => "view.templates",
            SaveTemplate => "template.save",
            Settings => "view.settings",
            CommandPalette => "view.palette",
            KeyboardShortcuts => "view.keyboard",
            ConnectHost => "host.connect",
            ZoomIn => "zoom.in",
            ZoomOut => "zoom.out",
            ZoomReset => "zoom.reset",
            ToggleFullScreen => "window.fullscreen",
            MaximizeWindow => "window.maximize",
            MinimizeWindow => "window.minimize",
            RestoreWindow => "window.restore",
            CopyWindowScreenshot => "window.copy-screenshot",
            SaveWindowScreenshot => "window.save-screenshot",
            NewWindow => "window.new",
            CloseWindow => "window.close",
            Quit => "window.quit",
        };
        id.to_owned()
    }

    /// The command a stored id names.
    pub fn from_id(id: &str) -> Option<Command> {
        Self::all().into_iter().find(|command| command.id() == id)
    }

    /// The name shown in the palette and the settings.
    pub fn title(self) -> String {
        use Command::*;
        let title = match self {
            SelectScreen(index) => return format!("Switch to Screen {index}"),
            FocusPane(direction) => {
                return format!(
                    "Focus Pane {}",
                    match direction {
                        Direction::Left => "Left",
                        Direction::Right => "Right",
                        Direction::Up => "Above",
                        Direction::Down => "Below",
                    }
                )
            }
            NewScreen => "New Screen",
            NextScreen => "Next Screen",
            PreviousScreen => "Previous Screen",
            CloseScreen => "Close Screen",
            RenameScreen => "Rename Screen",
            MoveScreenUp => "Move Screen Up",
            MoveScreenDown => "Move Screen Down",
            MoveScreenToNewWindow => "Move Screen to New Window",
            MoveScreenToNextWindow => "Move Screen to Next Window",
            MoveScreenGroupToNewWindow => "Move Screen Group to New Window",
            MoveScreenGroupToNextWindow => "Move Screen Group to Next Window",
            NewTab => "New Tab",
            NewTabWithProfile => "New Tab with Profile…",
            CloseTab => "Close Tab",
            CloseOtherTabs => "Close Other Tabs",
            NextTab => "Next Tab",
            PreviousTab => "Previous Tab",
            RecentTabs => "Recent Tabs",
            MoveTabRight => "Move Tab Right",
            MoveTabLeft => "Move Tab Left",
            MoveTabToScreen => "Move Tab to Screen…",
            SplitRight => "Split Right",
            SplitDown => "Split Down",
            MaximizePane => "Maximize Group",
            MinimizeGroup => "Minimize Group",
            RestoreMinimized => "Restore Minimized Group",
            FloatPane => "Float or Dock Pane",
            ArrangePanes => "Arrange Panes",
            WidenGroup => "Make Group Wider",
            NarrowGroup => "Make Group Narrower",
            HeightenGroup => "Make Group Taller",
            ShortenGroup => "Make Group Shorter",
            EqualizeGroups => "Make Groups Equal",
            ToggleScratchpad => "Toggle Scratchpad",
            HeightenScratchpad => "Make Scratchpad Taller",
            ShortenScratchpad => "Make Scratchpad Shorter",
            ToggleAgentChat => "Toggle Agent Chat",
            TerminalInAgentFolder => "Open Terminal in Agent's Folder",
            CopyPaneScreenshot => "Copy Screenshot of Pane",
            SavePaneScreenshot => "Save Screenshot of Pane…",
            Find => "Find in Pane",
            Copy => "Copy",
            Paste => "Paste",
            ClearBuffer => "Clear Buffer",
            ScrollPageUp => "Scroll Page Up",
            ScrollPageDown => "Scroll Page Down",
            ScrollTop => "Scroll to Top",
            ScrollBottom => "Scroll to Bottom",
            CopyWorkingDirectory => "Copy Working Directory",
            OpenSelectionInViewer => "Open Selection in Viewer",
            FileExplorer => "File Explorer",
            RecentFiles => "Recent Files",
            NewFile => "New File…",
            NewFolder => "New Folder…",
            RenameFile => "Rename File or Folder…",
            Download => "Download",
            UploadFiles => "Upload Files…",
            UploadFolder => "Upload Folder…",
            UndoMove => "Undo Move or Rename",
            ReviewChanges => "Review Changes",
            CompareBranch => "Compare with Branch or Worktree…",
            ChangedFilesOnly => "Toggle Changed Files Only",
            Assistant => "Assistant",
            AskWhenRisky => "Assistant: Auto",
            ReviewMessages => "Assistant: Review Messages",
            AskEveryTime => "Assistant: Ask Every Time",
            Dictate => "Dictate",
            ToggleDrawer => "Toggle Drawer",
            FocusDrawer => "Focus Drawer",
            Agents => "Agents Overview",
            Hosts => "Hosts and Ports",
            Templates => "Templates…",
            SaveTemplate => "Save Screen as Template…",
            Settings => "Settings",
            CommandPalette => "Command Palette",
            KeyboardShortcuts => "Keyboard Shortcuts",
            ConnectHost => "Connect to Host…",
            ZoomIn => "Zoom In",
            ZoomOut => "Zoom Out",
            ZoomReset => "Reset Zoom",
            ToggleFullScreen => "Toggle Full Screen",
            MaximizeWindow => "Maximize Window",
            MinimizeWindow => "Minimize Window",
            RestoreWindow => "Restore Window",
            CopyWindowScreenshot => "Copy Screenshot of Window",
            SaveWindowScreenshot => "Save Screenshot of Window…",
            NewWindow => "New Window",
            CloseWindow => "Close Window",
            Quit => "Quit",
        };
        title.to_owned()
    }

    pub fn category(self) -> Category {
        use Command::*;
        match self {
            NewScreen
            | NextScreen
            | PreviousScreen
            | SelectScreen(_)
            | CloseScreen
            | RenameScreen
            | MoveScreenUp
            | MoveScreenDown
            | MoveScreenToNewWindow
            | MoveScreenToNextWindow
            | MoveScreenGroupToNewWindow
            | MoveScreenGroupToNextWindow => Category::Screens,
            NewTab | NewTabWithProfile | CloseTab | CloseOtherTabs | NextTab | PreviousTab
            | RecentTabs | MoveTabRight | MoveTabLeft | MoveTabToScreen => Category::Tabs,
            SplitRight
            | SplitDown
            | FocusPane(_)
            | MaximizePane
            | MinimizeGroup
            | RestoreMinimized
            | FloatPane
            | ArrangePanes
            | ToggleScratchpad
            | HeightenScratchpad
            | ShortenScratchpad
            | ToggleAgentChat
            | TerminalInAgentFolder
            | WidenGroup
            | NarrowGroup
            | HeightenGroup
            | ShortenGroup
            | EqualizeGroups
            | CopyPaneScreenshot
            | SavePaneScreenshot => Category::Panes,
            Find
            | Copy
            | Paste
            | ClearBuffer
            | ScrollPageUp
            | ScrollPageDown
            | ScrollTop
            | ScrollBottom
            | CopyWorkingDirectory
            | OpenSelectionInViewer => Category::Terminal,
            FileExplorer | RecentFiles | NewFile | NewFolder | RenameFile | Download
            | UploadFiles | UploadFolder | UndoMove | ReviewChanges | CompareBranch
            | ChangedFilesOnly => Category::Files,
            Assistant | AskWhenRisky | ReviewMessages | AskEveryTime | Dictate => Category::Voice,
            ToggleDrawer | FocusDrawer | Agents | Hosts | Templates | SaveTemplate | Settings
            | CommandPalette | KeyboardShortcuts | ConnectHost => Category::View,
            ZoomIn | ZoomOut | ZoomReset | ToggleFullScreen | MaximizeWindow | MinimizeWindow
            | RestoreWindow | CopyWindowScreenshot | SaveWindowScreenshot | NewWindow
            | CloseWindow | Quit => Category::Window,
        }
    }
}

/// The keys a command has until the user changes them; `mod` is Cmd on macOS
/// and Alt elsewhere.
pub fn defaults(platform: Platform, command: Command) -> Vec<Chord> {
    default_texts(platform, command)
        .iter()
        .map(|text| Chord::parse(text).expect("a default key combination"))
        .collect()
}

fn default_texts(platform: Platform, command: Command) -> Vec<String> {
    use Command::*;
    let mac = platform.is_mac();
    let primary = if mac { "cmd" } else { "alt" };
    let with = |rest: &str| vec![format!("{primary}+{rest}")];
    let fixed =
        |texts: &[&str]| -> Vec<String> { texts.iter().map(|text| (*text).to_owned()).collect() };
    let either = |other: &[&str], on_mac: &[&str]| fixed(if mac { on_mac } else { other });
    match command {
        NewScreen => fixed(&["ctrl+shift+space"]),
        NextScreen => fixed(&["ctrl+tab"]),
        PreviousScreen => fixed(&["ctrl+shift+tab"]),
        SelectScreen(index) if mac => vec![format!("cmd+{index}")],
        SelectScreen(index) => vec![format!("alt+{index}"), format!("alt+shift+{index}")],
        CloseScreen => with("shift+w"),
        RenameScreen => with("shift+r"),
        MoveScreenUp
        | MoveScreenDown
        | MoveScreenToNewWindow
        | MoveScreenToNextWindow
        | MoveScreenGroupToNewWindow
        | MoveScreenGroupToNextWindow
        | CloseWindow
        | CloseOtherTabs
        | MinimizeGroup
        | RestoreMinimized
        | CopyWorkingDirectory
        | OpenSelectionInViewer
        | FileExplorer
        | RecentFiles
        | NewFile
        | NewFolder
        | RenameFile
        | Download
        | UploadFiles
        | UploadFolder
        | UndoMove
        | ReviewChanges
        | CompareBranch
        | ChangedFilesOnly
        | AskWhenRisky
        | ReviewMessages
        | AskEveryTime
        | SaveTemplate
        | ConnectHost
        | MaximizeWindow
        | MinimizeWindow
        | RestoreWindow
        | WidenGroup
        | NarrowGroup
        | HeightenGroup
        | HeightenScratchpad
        | ShortenScratchpad
        | ShortenGroup
        | EqualizeGroups
        | TerminalInAgentFolder
        | CopyPaneScreenshot
        | SavePaneScreenshot
        | CopyWindowScreenshot
        | SaveWindowScreenshot => Vec::new(),
        NewTab => with("t"),
        NewTabWithProfile => with("shift+t"),
        CloseTab => with("w"),
        NextTab => with("pagedown"),
        PreviousTab => with("pageup"),
        RecentTabs => with("e"),
        MoveTabRight => with("shift+pagedown"),
        MoveTabLeft => with("shift+pageup"),
        MoveTabToScreen => with("shift+m"),
        SplitRight => with("d"),
        SplitDown => with("shift+d"),
        FocusPane(direction) => with(match direction {
            Direction::Left => "shift+left",
            Direction::Right => "shift+right",
            Direction::Up => "shift+up",
            Direction::Down => "shift+down",
        }),
        MaximizePane => with("m"),
        FloatPane => with("shift+f"),
        ArrangePanes => with("r"),
        ToggleScratchpad => with("j"),
        Find => either(&["ctrl+shift+f"], &["cmd+f"]),
        Copy => either(&["ctrl+shift+c", "super+c"], &["cmd+c"]),
        Paste => either(&["ctrl+shift+v", "super+v"], &["cmd+v"]),
        ClearBuffer => with("k"),
        ScrollPageUp => fixed(&["shift+pageup"]),
        ScrollPageDown => fixed(&["shift+pagedown"]),
        ScrollTop => fixed(&["shift+home"]),
        ScrollBottom => fixed(&["shift+end"]),
        Assistant => either(&["alt+s"], &["cmd+alt+s"]),
        Dictate => with("shift+s"),
        ToggleDrawer => with("shift+b"),
        FocusDrawer => with("shift+e"),
        Agents => either(&["alt+a"], &["cmd+alt+a"]),
        ToggleAgentChat => with("shift+a"),
        Hosts => either(&["alt+h"], &["cmd+shift+h"]),
        Templates => with("p"),
        Settings => either(&["ctrl+,"], &["cmd+,"]),
        CommandPalette => with("shift+p"),
        KeyboardShortcuts => with("shift+k"),
        ZoomIn => either(&["ctrl+=", "ctrl+plus"], &["cmd+=", "cmd+plus"]),
        ZoomOut => either(&["ctrl+-"], &["cmd+-"]),
        ZoomReset => either(&["ctrl+0"], &["cmd+0"]),
        ToggleFullScreen => either(&["f11"], &["ctrl+cmd+f"]),
        NewWindow => either(&["ctrl+shift+n"], &["cmd+n"]),
        Quit => either(&[], &["cmd+q"]),
    }
}
