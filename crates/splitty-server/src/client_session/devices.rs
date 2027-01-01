//! The devices that are connected to the service of a desktop app, as its
//! application shows them (`server-modes`, Devices Shown In The App). What a
//! device says about itself is a name to show and decides nothing.

use std::{
    collections::{BTreeMap, HashSet},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{SystemTime, UNIX_EPOCH},
};

use splitty_core::protocol::session::{DepartedDevice, Device, SessionMessage};
use tokio::sync::watch;

/// So much is kept of a name.
const MAX_NAME: usize = 64;

struct Connected {
    device: Device,
    /// Whether it has attached a session at some time. One that has only looked
    /// at the list leaves nothing to tell.
    has_used: bool,
}

#[derive(Default)]
struct Known {
    last_id: u64,
    connected: BTreeMap<u64, Connected>,
    left: Option<DepartedDevice>,
}

#[derive(Default)]
pub struct Devices {
    known: Mutex<Known>,
    changes: watch::Sender<()>,
}

/// The name as plain text on one line.
fn plain(name: &str) -> String {
    let seen = |c: &char| {
        !c.is_control()
            && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
    };
    let name: String = name.chars().filter(seen).take(MAX_NAME).collect();
    match name.trim() {
        "" => "another device".to_owned(),
        name => name.to_owned(),
    }
}

fn now() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| since.as_millis() as u64)
}

impl Devices {
    fn known(&self) -> MutexGuard<'_, Known> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Connected until the guest is dropped.
    pub fn enter(self: &Arc<Self>, name: &str) -> Guest {
        let name = plain(name);
        let mut known = self.known();
        known.last_id += 1;
        let id = known.last_id;
        // It is here again.
        known.left.take_if(|left| left.name == name);
        let device = Device {
            name,
            sessions: Vec::new(),
        };
        let connected = Connected {
            device,
            has_used: false,
        };
        known.connected.insert(id, connected);
        drop(known);
        self.changes.send_replace(());
        Guest {
            devices: self.clone(),
            id,
        }
    }

    /// Changes that come after this, and the first one at once where there is
    /// something to tell.
    pub fn changes(&self) -> watch::Receiver<()> {
        let mut changes = self.changes.subscribe();
        let known = self.known();
        if known.left.is_some() || !known.connected.is_empty() {
            changes.mark_changed();
        }
        changes
    }

    pub fn message(&self) -> SessionMessage {
        let known = self.known();
        let devices = known.connected.values();
        SessionMessage::DesktopDevices {
            devices: devices.map(|entry| entry.device.clone()).collect(),
            left: known.left.clone(),
        }
    }
}

pub struct Guest {
    devices: Arc<Devices>,
    id: u64,
}

impl Guest {
    pub fn attached(&self, sessions: HashSet<String>) {
        let mut sessions: Vec<_> = sessions.into_iter().collect();
        sessions.sort();
        let mut known = self.devices.known();
        let Some(entry) = known.connected.get_mut(&self.id) else {
            return;
        };
        if entry.device.sessions == sessions {
            return;
        }
        entry.has_used |= !sessions.is_empty();
        entry.device.sessions = sessions;
        drop(known);
        self.devices.changes.send_replace(());
    }
}

impl Drop for Guest {
    fn drop(&mut self) {
        let mut known = self.devices.known();
        let Some(Connected { device, has_used }) = known.connected.remove(&self.id) else {
            return;
        };
        // A device that connects anew may be here twice for a moment.
        let mut others = known.connected.values_mut();
        let again = others.find(|other| other.device.name == device.name);
        if let Some(again) = again {
            again.has_used |= has_used;
        } else if has_used {
            known.left = Some(DepartedDevice {
                name: device.name,
                until: now(),
            });
        }
        drop(known);
        self.devices.changes.send_replace(());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(devices: &Devices) -> (Vec<(String, usize)>, Option<String>) {
        let SessionMessage::DesktopDevices { devices, left } = devices.message() else {
            unreachable!("it makes no other message");
        };
        let connected = devices.into_iter();
        let connected = connected.map(|device| (device.name, device.sessions.len()));
        (connected.collect(), left.map(|left| left.name))
    }

    fn attached(sessions: &[&str]) -> HashSet<String> {
        sessions.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn who_is_there_and_who_was_last_is_told() {
        let devices = Arc::new(Devices::default());
        assert!(!devices.changes().has_changed().unwrap(), "nobody is there");
        let laptop = devices.enter("laptop");
        let mut changes = devices.changes();
        assert!(
            changes.has_changed().unwrap(),
            "what was before comes at once"
        );
        changes.borrow_and_update();
        laptop.attached(attached(&["s1", "s2"]));
        assert!(changes.has_changed().unwrap());
        changes.borrow_and_update();
        laptop.attached(attached(&["s2", "s1"]));
        assert!(!changes.has_changed().unwrap(), "these are the same");
        let phone = devices.enter("phone");
        assert_eq!(
            told(&devices),
            (vec![("laptop".into(), 2), ("phone".into(), 0)], None)
        );
        drop(phone);
        assert_eq!(told(&devices).1, None, "it has used nothing");
        // It connects anew before the service knows that the old link is dead.
        let again = devices.enter("laptop");
        again.attached(attached(&["s1"]));
        drop(laptop);
        assert_eq!(told(&devices), (vec![("laptop".into(), 1)], None));
        drop(again);
        assert_eq!(told(&devices), (vec![], Some("laptop".into())));
        assert!(devices.changes().has_changed().unwrap());
        let back = devices.enter("laptop");
        assert_eq!(told(&devices), (vec![("laptop".into(), 0)], None));
        // The newer connection leaves before it has attached anything again.
        back.attached(attached(&["s1"]));
        let newer = devices.enter("laptop");
        drop(back);
        drop(newer);
        assert_eq!(told(&devices), (vec![], Some("laptop".into())));
    }

    #[test]
    fn a_name_is_one_line_of_plain_text() {
        for (said, shown) in [
            ("  my laptop ", "my laptop"),
            ("a\u{202e}b\u{200b}\n\u{1b}[31mc", "ab[31mc"),
            ("", "another device"),
            ("\u{feff} \t", "another device"),
        ] {
            assert_eq!(plain(said), shown, "{said:?}");
        }
        assert_eq!(plain(&"ä".repeat(100)).chars().count(), MAX_NAME);
    }
}
