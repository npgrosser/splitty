//! A key store without a device: the formats of Android's, and the key in
//! memory.
use p256::{
    ecdsa::{signature::Signer as _, Signature, SigningKey},
    pkcs8::EncodePublicKey as _,
};
use russh::keys::key::safe_rng;
use splitty_mobile::{
    device_key::{KeyState, KeyStore},
    lock::{Answer, Asker, Lock},
};
use std::{
    future::Future as _,
    pin::pin,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    task::{Context, Waker},
};

#[derive(Default)]
pub struct Software {
    pub key: Mutex<Option<SigningKey>>,
    /// Refuses to sign, as a key store in trouble does.
    pub broken: bool,
    /// Signs only once `User` answered.
    pub locked: Option<Arc<AtomicBool>>,
}

/// The user of a device: gives the answers in turn, then confirms every
/// question. A confirmed one opens the key store.
pub struct User {
    pub answers: Mutex<Vec<Answer>>,
    pub locked: Arc<AtomicBool>,
}

impl Asker for User {
    fn ask(&self, answered: Box<dyn FnOnce(Answer) + Send>) {
        let answer = self.answers.lock().unwrap().pop().unwrap_or(Ok(()));
        if answer.is_ok() {
            self.locked.store(false, Ordering::SeqCst);
        }
        answered(answer);
    }
}

/// The open lock of an app whose user confirms every question.
pub fn lock() -> Arc<Lock> {
    let user = User {
        answers: Mutex::default(),
        locked: Arc::default(),
    };
    let lock = Lock::new(Box::new(user), Default::default);
    // The user answers at once, so there is nothing to wait for.
    let mut context = Context::from_waker(Waker::noop());
    assert!(pin!(lock.confirm()).poll(&mut context).is_ready());
    assert!(!lock.locked());
    lock
}

pub fn random_key() -> SigningKey {
    use p256::elliptic_curve::Generate as _;
    SigningKey::generate_from_rng(&mut safe_rng())
}

fn der(key: &SigningKey) -> Vec<u8> {
    let public = key.verifying_key().to_public_key_der();
    public.expect("a public key").into_vec()
}

impl KeyStore for Software {
    fn public(&self) -> anyhow::Result<Option<Vec<u8>>> {
        Ok(self.key.lock().unwrap().as_ref().map(der))
    }

    fn create(&self) -> anyhow::Result<Vec<u8>> {
        let key = random_key();
        let public = der(&key);
        *self.key.lock().unwrap() = Some(key);
        Ok(public)
    }

    fn state(&self) -> anyhow::Result<KeyState> {
        let locked = (self.locked.as_ref()).is_some_and(|locked| locked.load(Ordering::SeqCst));
        Ok(if locked {
            KeyState::NeedsUser
        } else {
            KeyState::Ready
        })
    }

    fn sign(&self, data: &[u8]) -> anyhow::Result<Vec<u8>> {
        anyhow::ensure!(!self.broken, "the key store is in trouble");
        let key = self.key.lock().unwrap();
        let signature: Signature = key.as_ref().expect("a key").sign(data);
        Ok(signature.to_der().as_bytes().to_vec())
    }
}
