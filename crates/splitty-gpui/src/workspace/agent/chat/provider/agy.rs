use super::*;

pub(super) const CHAT: Provider = Provider {
    name: "Antigravity",
    commands: &[
        (
            "/model",
            "Choose a model · a model name changes the default",
        ),
        ("/effort", "Adjust reasoning effort"),
        ("/goal", "Inspect or set a goal"),
        ("/context", "Inspect context usage"),
        ("/agents", "Inspect agents"),
        ("/permissions", "Review tool permissions"),
        ("/resume", "Resume a conversation"),
        ("/plan", "Switch to planning"),
        ("/compact", "Summarize earlier messages"),
        ("/usage", "Inspect usage"),
        ("/diff", "Inspect workspace changes"),
    ],
    shortcuts: &["/agents", "/model", "/effort", "/context", "/permissions"],
    settings: &[
        Setting {
            command: "/model",
            description: "Model",
            prefix: "",
            values: &[],
            catalog: false,
        },
        Setting {
            command: "/effort",
            description: "Reasoning effort",
            prefix: "",
            values: &["none", "low", "medium", "high", "xhigh", "max"],
            catalog: false,
        },
    ],
    sessions: true,
    lifetime: |_| Some((false, "Runs in this terminal and ends with it.")),
    ..DEFAULT
};
