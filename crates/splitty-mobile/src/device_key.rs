//! The device's key: a P-256 key that the system's key store made and keeps.
//! The app learns its public half and lets the key store sign, which needs the
//! user's fingerprint or screen lock from a while ago at most.
use crate::{
    lock::{Lock, Refusal},
    store::Store,
};
use anyhow::Context as _;
use p256::{ecdsa, pkcs8::DecodePublicKey as _};
use russh::{
    keys::{
        agent::AgentIdentity,
        ssh_key::{public::EcdsaPublicKey, Signature},
        HashAlg, PublicKey,
    },
    Signer,
};
use std::sync::{Arc, Mutex};

/// What tells this key's line from others in a host's `authorized_keys`.
const COMMENT: &str = "splitty-mobile";

/// What the key store says of its key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyState {
    Ready,
    /// It signs once the user confirmed who they are.
    NeedsUser,
    /// It never signs again, as after the device's screen lock was removed.
    Gone,
}

/// Where the private half lives. It signs there, and nothing reads it out.
pub trait KeyStore: Send + Sync {
    /// The public half as an X.509 `SubjectPublicKeyInfo` in DER, `None` where
    /// the key store has no key of this app.
    fn public(&self) -> anyhow::Result<Option<Vec<u8>>>;
    /// Makes a key, in place of a former one, and returns its public half.
    fn create(&self) -> anyhow::Result<Vec<u8>>;
    /// Whether the key signs now.
    fn state(&self) -> anyhow::Result<KeyState>;
    /// The ECDSA signature over the SHA-256 of `data`, in DER.
    fn sign(&self, data: &[u8]) -> anyhow::Result<Vec<u8>>;
}

pub struct DeviceKey {
    keys: Box<dyn KeyStore>,
    store: Arc<Store>,
    lock: Arc<Lock>,
    /// The public half, or why there is none.
    public: Mutex<Result<PublicKey, String>>,
}

impl DeviceKey {
    /// The key of this device, made on the first start. One that is gone later
    /// is not replaced here: every host would refuse the app from then on, and
    /// nobody would know why.
    pub fn open(keys: Box<dyn KeyStore>, store: Arc<Store>, lock: Arc<Lock>) -> Self {
        let public = match keys.public() {
            Ok(Some(_)) if matches!(keys.state(), Ok(KeyState::Gone)) => Err(GONE.into()),
            Ok(Some(der)) => public_key(&der).map_err(|error| failed(&error)),
            Ok(None) if store.had_key() => {
                Err("The system's key store no longer has this device's key.".into())
            }
            Ok(None) => made(keys.as_ref()).map_err(|error| failed(&error)),
            Err(error) => Err(failed(&error)),
        };
        if let Ok(public) = &public {
            store.remember_key(&line(public));
        }
        Self {
            keys,
            store,
            lock,
            public: Mutex::new(public),
        }
    }

    /// Whether a key can be made without asking: the app never had one, as when
    /// the device had no screen lock at the first start.
    pub fn never_made(&self) -> bool {
        self.missing().is_some() && !self.store.had_key()
    }

    /// Makes a new key in place of the missing one, which the hosts still list.
    /// Without success `missing` says why.
    pub fn renew(&self) {
        let made = made(self.keys.as_ref()).map_err(|error| failed(&error));
        if let Ok(public) = &made {
            self.store.remember_key(&line(public));
        }
        *self.public.lock().expect("device key") = made;
    }

    pub fn public(&self) -> Option<PublicKey> {
        self.public.lock().expect("device key").clone().ok()
    }

    /// The line a host needs in `~/.ssh/authorized_keys`.
    pub fn line(&self) -> Option<String> {
        self.public().as_ref().map(line)
    }

    /// Waits until the key signs. Asks the user where the key store wants to know
    /// who holds the device, but not while the app is locked or away: the user
    /// is asked on their return, and that answer serves the login too.
    pub async fn usable(self: &Arc<Self>) -> Result<(), Unusable> {
        self.lock.available().await;
        if self.state().await? == KeyState::Ready {
            return Ok(());
        }
        self.lock.confirm().await.map_err(Unusable::Refused)?;
        match self.state().await? {
            KeyState::Ready => Ok(()),
            _ => Err(Unusable::Broken(
                "The key store does not accept the confirmation.".into(),
            )),
        }
    }

    /// Waits until the app is open and on the screen. A key that still signs
    /// from the last confirmation is no reason to log in for a locked app.
    pub async fn available(&self) {
        self.lock.available().await;
    }

    /// The key store's answer. A key that is gone counts as missing from here on.
    async fn state(self: &Arc<Self>) -> Result<KeyState, Unusable> {
        let key = self.clone();
        // Secure hardware can take a while.
        let state = tokio::task::spawn_blocking(move || key.keys.state()).await;
        let state = state.map_err(|error| Unusable::Broken(error.to_string()))?;
        let state = state.map_err(|error| Unusable::Broken(format!("{error:#}")))?;
        if state == KeyState::Gone {
            *self.public.lock().expect("device key") = Err(GONE.into());
            return Err(Unusable::Broken(GONE.into()));
        }
        Ok(state)
    }

    /// Why this device has no key.
    pub fn missing(&self) -> Option<String> {
        self.public.lock().expect("device key").clone().err()
    }
}

/// Why the key does not sign a login.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unusable {
    Refused(Refusal),
    Broken(String),
}

const GONE: &str =
    "This device's key no longer works, because the device's screen lock was removed or reset.";

fn failed(error: &anyhow::Error) -> String {
    format!(
        "The system's key store gave this app no key ({error:#}). Starting the app again may help."
    )
}

fn made(keys: &dyn KeyStore) -> anyhow::Result<PublicKey> {
    public_key(&keys.create()?)
}

fn public_key(der: &[u8]) -> anyhow::Result<PublicKey> {
    let key = ecdsa::VerifyingKey::from_public_key_der(der).context("not a P-256 key")?;
    let mut key = PublicKey::from(EcdsaPublicKey::from(key));
    key.set_comment(COMMENT);
    Ok(key)
}

fn line(key: &PublicKey) -> String {
    key.to_openssh().unwrap_or_default()
}

/// Appends a signature to the data it covers, as an SSH login carries it:
/// `r` and `s` as SSH integers behind the algorithm's name, where the key store
/// has them in DER.
fn append_signature(data: &mut Vec<u8>, der: &[u8]) -> anyhow::Result<()> {
    let signature = ecdsa::Signature::from_der(der).context("not an ECDSA signature")?;
    let blob = Vec::<u8>::try_from(Signature::try_from(signature)?)?;
    data.extend(u32::try_from(blob.len())?.to_be_bytes());
    data.extend(blob);
    Ok(())
}

/// Signs one login with the device's key.
pub struct LoginSigner(pub Arc<DeviceKey>);

impl Signer for LoginSigner {
    type Error = anyhow::Error;

    async fn auth_sign(
        &mut self,
        _: &AgentIdentity,
        _: Option<HashAlg>,
        mut data: Vec<u8>,
    ) -> anyhow::Result<Vec<u8>> {
        let key = self.0.clone();
        // Secure hardware can take a while.
        tokio::task::spawn_blocking(move || {
            let signature = key.keys.sign(&data)?;
            append_signature(&mut data, &signature)?;
            Ok(data)
        })
        .await?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn bytes(hex: &str) -> Vec<u8> {
        let digits: Vec<u8> = hex.bytes().filter(u8::is_ascii_hexdigit).collect();
        let pair =
            |pair: &[u8]| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).expect("hex");
        digits.chunks(2).map(pair).collect()
    }

    /// The generator of P-256, which is the public half of the private key 1.
    fn generator() -> Vec<u8> {
        bytes(
            "3059301306072a8648ce3d020106082a8648ce3d030107034200
             04
             6b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c296
             4fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5",
        )
    }

    /// Hands out what it is told to.
    #[derive(Default)]
    struct Fixed {
        key: Mutex<Option<Vec<u8>>>,
        broken: bool,
        gone: bool,
        made: Arc<AtomicUsize>,
    }

    fn lock() -> Arc<Lock> {
        struct Nobody;
        impl crate::lock::Asker for Nobody {
            fn ask(&self, _: Box<dyn FnOnce(crate::lock::Answer) + Send>) {}
        }
        Lock::new(Box::new(Nobody), std::time::Duration::default)
    }

    impl KeyStore for Fixed {
        fn public(&self) -> anyhow::Result<Option<Vec<u8>>> {
            anyhow::ensure!(!self.broken, "locked");
            Ok(self.key.lock().unwrap().clone())
        }
        fn create(&self) -> anyhow::Result<Vec<u8>> {
            self.made.fetch_add(1, Ordering::SeqCst);
            *self.key.lock().unwrap() = Some(generator());
            Ok(generator())
        }
        fn state(&self) -> anyhow::Result<KeyState> {
            Ok(if self.gone {
                KeyState::Gone
            } else {
                KeyState::Ready
            })
        }
        fn sign(&self, _: &[u8]) -> anyhow::Result<Vec<u8>> {
            anyhow::bail!("not here")
        }
    }

    #[test]
    fn a_public_key_becomes_the_line_for_a_host() {
        assert_eq!(
            line(&public_key(&generator()).unwrap()),
            "ecdsa-sha2-nistp256 AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTYAAABBBGsX0fLhLEJH+Lzm5WOkQPJ3A32BLeszoPShOUXYmMKWT+NC4v4af5uO5+tKfA+eFivOM1drMV7Oy7ZAaDe/UfU= splitty-mobile"
        );
        assert!(public_key(&generator()[1..]).is_err());
    }

    #[test]
    fn a_signature_is_appended_as_ssh_has_it() {
        // `r` has its highest bit set, so that DER and SSH both put a zero
        // before it. `s` is short, which neither fills up.
        let r = "80112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
        let s = "0102030405060708090a0b0c0d0e0f";
        let der = bytes(&format!("3034 022100{r} 020f{s}"));
        let mut data = b"login".to_vec();
        append_signature(&mut data, &der).unwrap();
        let name = "00000013 65636473612d736861322d6e69737470323536";
        let expected = bytes(&format!(
            "6c6f67696e 00000053 {name} 00000038 00000021 00{r} 0000000f {s}"
        ));
        assert_eq!(data, expected);

        assert!(append_signature(&mut data, &der[..der.len() - 1]).is_err());
        assert_eq!(data, expected, "nothing of a broken signature is sent");
    }

    #[test]
    fn a_key_is_made_once_and_a_lost_one_is_not_replaced_silently() {
        let directory = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::new(directory.path().into()));
        let made = Arc::new(AtomicUsize::new(0));
        let keys = |key: Option<Vec<u8>>, broken| {
            Box::new(Fixed {
                key: Mutex::new(key),
                broken,
                gone: false,
                made: made.clone(),
            })
        };

        let first = DeviceKey::open(keys(None, false), store.clone(), lock());
        assert!(first.line().is_some() && first.missing().is_none());
        let next = DeviceKey::open(keys(Some(generator()), false), store.clone(), lock());
        assert_eq!(next.line(), first.line());
        assert_eq!(made.load(Ordering::SeqCst), 1);

        let broken = DeviceKey::open(keys(Some(generator()), true), store.clone(), lock());
        assert!(broken.missing().unwrap().contains("locked"));
        let lost = DeviceKey::open(keys(None, false), store, lock());
        assert!(lost.public().is_none() && lost.missing().is_some());
        assert_eq!(made.load(Ordering::SeqCst), 1, "only the user replaces it");
        lost.renew();
        assert!(lost.line().is_some() && lost.missing().is_none());
        assert_eq!(made.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_key_that_never_signs_again_is_missing() {
        let directory = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::new(directory.path().into()));
        store.remember_key("the key of before");
        let keys = Fixed {
            key: Mutex::new(Some(generator())),
            gone: true,
            ..Fixed::default()
        };
        let key = DeviceKey::open(Box::new(keys), store, lock());
        assert!(key.missing().unwrap().contains("screen lock"));
        assert!(!key.never_made(), "only the user replaces it");
    }
}
