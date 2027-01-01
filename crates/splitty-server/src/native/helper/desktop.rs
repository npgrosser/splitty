//! The private service of a desktop app, a process of its own, so that the
//! Screens outlast an app that is lost. It ends with its application, and as
//! long as it runs it admits devices of the same account (`server-modes`).
mod entrance;
mod lifetime;

use super::owner;
use crate::{
    native::{self, busy, endpoint, invalid, Assignment},
    service::catalog::Role,
};
use splitty_core::config;
use splitty_remote::{handshake::OpenDesktop, ssh::valid_instance};
use std::{
    io,
    os::fd::{AsFd, AsRawFd, OwnedFd},
    path::PathBuf,
    process::Stdio,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::UnixStream,
};

/// The name of a service's socket in its directory. Like the directories it is
/// the same in every version, which is how they find each other.
const SOCKET: &str = "s";
/// That of its control socket.
const CONTROL: &str = "c";

/// Where each service has a directory, named by its instance.
fn desktops() -> PathBuf {
    config::run_dir().join("d")
}

/// Where desktops of this account may be. On macOS the server that a client has
/// installed has a configuration directory of its own, apart from that of the
/// desktop app.
fn places() -> Vec<PathBuf> {
    let mut places = vec![desktops()];
    if cfg!(target_os = "macos") {
        places.push(config::default_run_dir().join("d"));
        places.dedup();
    }
    places
}

/// The desktops that are open for this account and admit devices.
pub async fn open_desktops() -> Vec<OpenDesktop> {
    entrance::open_in(&places()).await
}

/// The connection of a client on `device` to an open desktop, and what that is.
pub async fn enter(instance: &str, device: &str) -> io::Result<(UnixStream, OpenDesktop)> {
    entrance::enter_in(&places(), instance, device).await
}

/// Accept failures, including temporary descriptor exhaustion, say nothing
/// about the lifetime of the Screens. Keep the retry timer inside this select
/// branch so owners and existing connections stay live. The caller keeps the
/// deadline across cancellations by other branches.
async fn accept(
    listener: &tokio::net::UnixListener,
    retry: &mut Option<tokio::time::Instant>,
) -> UnixStream {
    loop {
        if let Some(deadline) = *retry {
            tokio::time::sleep_until(deadline).await;
        }
        match listener.accept().await {
            Ok((stream, _)) => {
                *retry = None;
                return stream;
            }
            Err(error) => {
                let Some(delay) = splitty_transport::admission::accept_backoff(&error) else {
                    tokio::task::yield_now().await;
                    continue;
                };
                if retry.is_none() {
                    tracing::warn!(%error, "desktop listener could not accept a connection, retrying");
                }
                *retry = Some(tokio::time::Instant::now() + delay);
            }
        }
    }
}

pub async fn worker(shutdown: impl std::future::Future<Output = ()>) -> io::Result<()> {
    let socket =
        std::os::unix::net::UnixStream::from(std::io::stdin().as_fd().try_clone_to_owned()?);
    endpoint::verify_peer(&socket)?;
    socket.set_nonblocking(true)?;
    let null = std::fs::File::open("/dev/null")?;
    nix::unistd::dup2(null.as_raw_fd(), 0)?;
    lifetime::run(UnixStream::from_std(socket)?, shutdown).await
}

/// An ordinary start of the app. It takes over what another one has left, and
/// otherwise starts a service of its own.
pub async fn open() -> io::Result<()> {
    match entrance::resume_available(&desktops()).await {
        Some(stream) => relay(stream).await,
        None => start().await,
    }
}

pub async fn start() -> io::Result<()> {
    let (relayed, child) = std::os::unix::net::UnixStream::pair()?;
    relayed.set_nonblocking(true)?;
    let mut command = tokio::process::Command::new(std::env::current_exe()?);
    command
        .args(["desktop-handoff", "worker"])
        .stdin(OwnedFd::from(child))
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: setsid is async-signal-safe and touches no shared Rust state.
    unsafe {
        command.pre_exec(|| nix::unistd::setsid().map(|_| ()).map_err(io::Error::from));
    }
    let _child = command.spawn()?;
    relay(UnixStream::from_std(relayed)?).await
}

async fn relay(stream: UnixStream) -> io::Result<()> {
    relay_between(stream, tokio::io::stdin(), tokio::io::stdout()).await
}

/// Until the helper has ended, which may be before the application has. An
/// application that quits lets it end on its last word.
async fn relay_between(
    stream: UnixStream,
    mut input: impl AsyncRead + Unpin,
    mut output: impl AsyncWrite + Unpin,
) -> io::Result<()> {
    let (mut read, mut write) = stream.into_split();
    let downstream = async {
        let mut buf = vec![0; 64 * 1024];
        loop {
            let count = match read.read(&mut buf).await {
                // It has left something unread.
                Err(error) if error.kind() == io::ErrorKind::ConnectionReset => 0,
                count => count?,
            };
            if count == 0 {
                return Ok(());
            }
            output.write_all(&buf[..count]).await?;
            output.flush().await?;
        }
    };
    let upstream = async {
        // What the helper has sent still arrives if it reads nothing any more.
        let _ = tokio::io::copy(&mut input, &mut write).await;
        let _ = write.shutdown().await;
    };
    tokio::pin!(downstream);
    tokio::select! {
        result = &mut downstream => result,
        () = upstream => downstream.await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As after a quit: the helper ends on the last word of the application,
    /// and does not read what comes after that.
    #[tokio::test]
    async fn a_helper_that_ends_first_is_no_failure() {
        let (stream, mut helper) = UnixStream::pair().unwrap();
        let (mut application, input) = tokio::io::duplex(64);
        let mut output = Vec::new();
        let ends = async {
            application.write_all(b"unread").await.unwrap();
            helper.readable().await.unwrap();
            helper.write_all(b"last").await.unwrap();
            drop(helper);
        };
        let both = async { tokio::join!(relay_between(stream, input, &mut output), ends) };
        let both = tokio::time::timeout(std::time::Duration::from_secs(10), both);
        both.await.expect("the relay ends").0.unwrap();
        assert_eq!(output, b"last");
    }
}
