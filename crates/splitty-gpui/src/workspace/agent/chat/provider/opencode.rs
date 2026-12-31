use super::*;

pub(super) const CHAT: Provider = Provider {
    name: "OpenCode",
    commands: &[
        ("/models", "Choose a model"),
        ("/agents", "Choose an agent"),
        ("/sessions", "Browse sessions"),
        ("/new", "Start a new session"),
        ("/editor", "Edit in your configured editor"),
        ("/undo", "Undo the previous change"),
        ("/redo", "Reapply an undone change"),
    ],
    shortcuts: &["/agents", "/models", "/sessions"],
    settings: &[Setting {
        command: "/models",
        description: "Model",
        prefix: "",
        values: &[],
        catalog: false,
    }],
    ..DEFAULT
};
