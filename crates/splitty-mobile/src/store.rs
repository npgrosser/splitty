//! What the app keeps in its private directory: the public half of the device's
//! key, the pinned host keys and the files of the workspace's service.
use crate::ssh::Pins;
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    path::PathBuf,
    sync::Mutex,
};

const PUBLIC_KEY: &str = "device_key_2.pub";
/// Files of the keys of earlier previews: the first ones kept the private key
/// here in the clear, later ones had a key that signed without the user.
const FORMER_KEYS: [&str; 3] = ["id_ed25519", "id_ed25519.new", "device_key.pub"];

pub struct Store {
    directory: PathBuf,
    /// Held while the pins are read and written back.
    pins: Mutex<()>,
}

impl Store {
    pub fn new(directory: PathBuf) -> Self {
        for name in FORMER_KEYS {
            let _ = fs::remove_file(directory.join(name));
        }
        Self {
            directory,
            pins: Mutex::new(()),
        }
    }

    /// Whether this app already had a key on this device.
    pub fn had_key(&self) -> bool {
        self.directory.join(PUBLIC_KEY).exists()
    }

    /// Keeps the public half, to notice when the key store has lost the key.
    pub fn remember_key(&self, line: &str) {
        self.report(self.write(PUBLIC_KEY, line.as_bytes()));
    }

    /// Where the workspace's own service keeps its files.
    pub fn service(&self) -> PathBuf {
        self.directory.join("config")
    }

    fn pins(&self) -> io::Result<BTreeMap<String, String>> {
        match fs::read(self.directory.join("hosts.json")) {
            Ok(json) => Ok(serde_json::from_slice(&json)?),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(BTreeMap::new()),
            Err(error) => Err(error),
        }
    }

    /// Replaces a file as a whole, readable by this app only.
    fn write(&self, name: &str, bytes: &[u8]) -> io::Result<()> {
        fs::create_dir_all(&self.directory)?;
        let new = self.directory.join(format!("{name}.new"));
        let _ = fs::remove_file(&new);
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&new)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::rename(new, self.directory.join(name))
    }

    fn report(&self, result: io::Result<()>) {
        if let Err(error) = result {
            log::warn!("not saved: {error}");
        }
    }
}

impl Pins for Store {
    fn pinned(&self, address: &str) -> io::Result<Option<String>> {
        Ok(self.pins()?.remove(address))
    }

    fn pin(&self, address: &str, fingerprint: &str) -> io::Result<()> {
        let _guard = self.pins.lock().expect("pins");
        let mut pins = self.pins()?;
        pins.insert(address.into(), fingerprint.into());
        self.write("hosts.json", &serde_json::to_vec(&pins)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unreadable_pins_are_neither_empty_nor_replaced() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::new(directory.path().into());
        assert_eq!(store.pinned("a:22").unwrap(), None);
        store.pin("a:22", "SHA256:a").unwrap();
        store.pin("b:22", "SHA256:b").unwrap();
        assert_eq!(store.pinned("a:22").unwrap().as_deref(), Some("SHA256:a"));

        let file = directory.path().join("hosts.json");
        fs::write(&file, "{\"a:22\":").unwrap();
        assert!(store.pinned("a:22").is_err());
        assert!(store.pin("c:22", "SHA256:c").is_err());
        assert_eq!(fs::read_to_string(file).unwrap(), "{\"a:22\":");
    }
}
