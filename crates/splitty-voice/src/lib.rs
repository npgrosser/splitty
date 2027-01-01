//! Speech for the desktop app, without a window: the microphone, the model
//! behind the assistant, the sessions with the service and the settings of all
//! that. Nothing here opens a microphone or a connection before it is asked to.
pub mod capture;
pub mod costs;
pub mod dictation;
pub mod ear;
pub mod hold;
pub mod mind;
pub mod pcm;
pub mod plan;
pub mod scribe;
pub mod service;
pub mod settings;
#[cfg(any(test, feature = "test-util"))]
pub mod testing;

mod web;
mod worker;
