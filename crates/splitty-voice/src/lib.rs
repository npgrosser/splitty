//! Speech for the desktop app, without a window: the microphone, a dictation,
//! the session with the service and the settings of all that. Nothing here
//! opens a microphone or a connection before it is asked to.
pub mod capture;
pub mod dictation;
pub mod hold;
pub mod pcm;
pub mod service;
pub mod settings;
#[cfg(any(test, feature = "test-util"))]
pub mod testing;

mod worker;
