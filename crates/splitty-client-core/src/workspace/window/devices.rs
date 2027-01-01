//! Who uses the Screens of this app from another device, as its service tells.
//! The names are what the devices say about themselves.
use super::*;
use splitty_core::protocol::session::{DepartedDevice, Device, SessionMessage};

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Devices {
    connected: Vec<Device>,
    left: Option<DepartedDevice>,
}

/// Each name once: a device may have several connections.
fn names<'a>(devices: impl Iterator<Item = &'a Device>) -> Vec<&'a str> {
    let mut names: Vec<&str> = Vec::new();
    for device in devices {
        if !names.contains(&device.name.as_str()) {
            names.push(&device.name);
        }
    }
    names
}

impl WindowWorkspace {
    /// The names of the devices that have a terminal of this app open.
    pub fn devices_at_work(&self) -> Vec<&str> {
        let devices = self.devices.connected.iter();
        names(devices.filter(|device| !device.sessions.is_empty()))
    }
    /// The names of those that have one of this Screen open.
    pub fn devices_on(&self, screen: &ScreenKey) -> Vec<&str> {
        if self.devices.connected.is_empty() || screen.source_id() != self.local.source_id() {
            return Vec::new();
        }
        let snapshot = self.local.screen(screen.screen_id());
        let Some(snapshot) = snapshot.and_then(ScreenModel::snapshot) else {
            return Vec::new();
        };
        let has = |session: &String| {
            let mut panes = snapshot.panes.values();
            panes.any(|pane| {
                pane.session_id
                    .as_ref()
                    .is_some_and(|id| id.as_str() == session)
            })
        };
        let devices = self.devices.connected.iter();
        names(devices.filter(|device| device.sessions.iter().any(has)))
    }
    /// The device that left last, until it is back.
    pub fn departed_device(&self) -> Option<&DepartedDevice> {
        self.devices.left.as_ref()
    }
    /// Returns whether this is another state.
    pub(crate) fn set_devices(&mut self, message: &serde_json::Value) -> bool {
        use serde::Deserialize;
        let Ok(SessionMessage::DesktopDevices { devices, left }) =
            SessionMessage::deserialize(message)
        else {
            return false;
        };
        let devices = Devices {
            connected: devices,
            left,
        };
        let changed = *self.devices != devices;
        self.devices = Arc::new(devices);
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// server-modes, Devices Shown In The App.
    #[test]
    fn a_device_is_named_at_the_screens_that_it_has_open() {
        let mut window = WindowWorkspace::new(Uuid::new_v4());
        let screens = window.ui_test_local_screens_fixture(&["a", "b"]).unwrap();
        let (remote, _) = window.ui_test_remote_terminal_fixture("vm1").unwrap();
        let device =
            |name: &str, sessions: &[&str]| serde_json::json!({"name":name,"sessions":sessions});
        let mut tell = |devices: Vec<serde_json::Value>, left: serde_json::Value| {
            let mut message = serde_json::json!({"type":"desktop.devices","devices":devices});
            if !left.is_null() {
                message["left"] = left;
            }
            (window.set_devices(&message), window.clone())
        };
        // Two connections of one device, and one that only looks at the list.
        let here = vec![
            device("laptop", &["s-a"]),
            device("laptop", &["s-a", "s-gone"]),
            device("phone", &[]),
        ];
        let (changed, shown) = tell(here.clone(), serde_json::Value::Null);
        assert!(changed);
        assert_eq!(shown.devices_on(&screens[0]), ["laptop"]);
        assert!(shown.devices_on(&screens[1]).is_empty());
        assert!(shown.devices_on(&remote).is_empty());
        assert_eq!(shown.devices_at_work(), ["laptop"]);
        assert!(!tell(here, serde_json::Value::Null).0, "nothing is new");

        let left = serde_json::json!({"name":"laptop","until":2});
        let (changed, shown) = tell(Vec::new(), left);
        assert!(changed && shown.devices_at_work().is_empty());
        assert_eq!(shown.departed_device().unwrap().name, "laptop");

        // Nobody is connected to a service that has ended.
        tell(vec![device("phone", &["s-b"])], serde_json::Value::Null);
        window.end_service("gone", Vec::new());
        assert!(window.devices_at_work().is_empty());
    }
}
