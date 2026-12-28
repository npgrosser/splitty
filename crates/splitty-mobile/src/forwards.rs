//! What the system shows about the ports the app forwards. The system freezes
//! an app soon after another one is shown, and the browser that uses a forward
//! is such another one. As long as there is a forward, a foreground service
//! with a notification keeps the app running.
use splitty_gpui::Forward;

/// The system's notification of the forwards.
pub trait Notice {
    /// Shows this notice, or takes it away.
    fn show(&self, text: Option<&Text>);
    /// Resolves when the user stops the forwards from the notice.
    fn stopped(&self) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()>>>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Text {
    pub title: String,
    pub lines: String,
}

impl Text {
    pub fn of(forwards: &[Forward]) -> Option<Self> {
        let title = match forwards.len() {
            0 => return None,
            1 => "Forwarding a port".into(),
            count => format!("Forwarding {count} ports"),
        };
        // No host: the notification is there also while the app is locked.
        let line = |forward: &Forward| format!("localhost:{}", forward.local);
        let lines: Vec<_> = forwards.iter().map(line).collect();
        Some(Self {
            title,
            lines: lines.join("\n"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_notice_names_the_ports_of_the_device_but_no_host() {
        let forward = |host: &str, remote, local| Forward {
            host: host.into(),
            remote,
            local,
        };
        assert_eq!(Text::of(&[]), None);
        let one = Text::of(&[forward("vm1", 3000, 3000)]).unwrap();
        assert_eq!(one.title, "Forwarding a port");
        assert_eq!(one.lines, "localhost:3000");
        let two = Text::of(&[forward("vm1", 3000, 3000), forward("vm2", 80, 8080)]).unwrap();
        assert_eq!(two.title, "Forwarding 2 ports");
        assert_eq!(two.lines, "localhost:3000\nlocalhost:8080");
    }
}
