//! Per-Screen desktop lifetime. Native owner carriers are replaceable, while the
//! mux, control endpoint, terminal parsers and PTYs stay in one process.
mod broker;
mod lifetime;
mod terminal;

use crate::native::{endpoint, invalid};
pub use broker::start_broker;
use broker::Request;
use splitty_core::config;
use std::{
    io,
    os::fd::{AsFd, AsRawFd, OwnedFd},
    path::PathBuf,
    process::Stdio,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixStream,
};

/// Accept failures, including temporary descriptor exhaustion, say nothing
/// about the lifetime of retained PTYs or the broker. Keep the retry timer
/// inside this select branch so owners and existing connections stay live.
/// The caller keeps the deadline across cancellations by other branches.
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
                    tracing::warn!(%error, "handoff listener could not accept a connection, retrying");
                }
                *retry = Some(tokio::time::Instant::now() + delay);
            }
        }
    }
}

fn valid_instance(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}
fn directory(id: &str) -> io::Result<PathBuf> {
    if !valid_instance(id) {
        return Err(invalid("invalid desktop instance"));
    }
    Ok(config::run_dir().join("d").join(id))
}

pub async fn transfer(screen: Option<String>, keep: bool) -> io::Result<String> {
    let missing = || invalid("run this in a local Splitty desktop terminal");
    let path = PathBuf::from(std::env::var_os("SPLITTY_SOCK").ok_or_else(missing)?);
    let id = path
        .parent()
        .and_then(|d| d.file_name())
        .and_then(|id| id.to_str())
        .ok_or_else(missing)?;
    if !valid_instance(id) || path != directory(id)?.join("c") {
        return Err(missing());
    }
    // A shell's environment predates moves between Screens. Fail closed
    // when the original Screen no longer contains this shell.
    let origin = if screen.is_none() {
        Some(std::env::var("SPLITTY_SESSION_ID").map_err(|_| missing())?)
    } else {
        None
    };
    let screen = screen
        .or_else(|| std::env::var("SPLITTY_SCREEN_ID").ok())
        .filter(|s| !s.is_empty())
        .ok_or_else(missing)?;
    let instance = id.to_owned();
    change_retention(instance, screen, origin, None, keep).await?;
    Ok(id.to_owned())
}

async fn change_retention(
    instance: String,
    screen: String,
    origin: Option<String>,
    revision: Option<u64>,
    keep: bool,
) -> io::Result<()> {
    if keep {
        broker::call(Request::Keep {
            instance,
            screen,
            origin,
            revision,
        })
        .await?;
    } else {
        // The helper owns both retention and the attachment guard. Returning
        // a Screen must also work if the independent broker has stopped.
        broker::helper(
            &instance,
            &Request::Take {
                instance: instance.clone(),
                screen,
                origin,
                revision,
            },
        )
        .await?;
    }
    Ok(())
}

pub async fn list() -> io::Result<String> {
    let (_, reply) = broker::call(Request::List {}).await?;
    Ok(serde_json::to_string(&reply.screens)?)
}
pub async fn attach(instance: String, session: String) -> io::Result<UnixStream> {
    Ok(broker::call(Request::Attach { instance, session }).await?.0)
}

pub async fn worker() -> io::Result<()> {
    let socket =
        std::os::unix::net::UnixStream::from(std::io::stdin().as_fd().try_clone_to_owned()?);
    endpoint::verify_peer(&socket)?;
    socket.set_nonblocking(true)?;
    let null = std::fs::File::open("/dev/null")?;
    nix::unistd::dup2(null.as_raw_fd(), 0)?;
    lifetime::run(UnixStream::from_std(socket)?).await
}

/// Normal startup never needs a running daemon. Only a detached helper
/// with retained Screens can accept an owner, including after an upgrade.
pub async fn open() -> io::Result<()> {
    match broker::resume_available().await? {
        Some(stream) => relay(stream).await,
        None => launch(None).await,
    }
}

pub async fn launch(instance: Option<String>) -> io::Result<()> {
    let stream = if let Some(id) = instance {
        broker::helper(
            &id,
            &Request::Resume {
                instance: id.clone(),
                lost: false,
            },
        )
        .await?
        .0
    } else {
        let (relay, child) = std::os::unix::net::UnixStream::pair()?;
        relay.set_nonblocking(true)?;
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
        UnixStream::from_std(relay)?
    };
    relay(stream).await
}

async fn relay(stream: UnixStream) -> io::Result<()> {
    let (mut read, mut write) = stream.into_split();
    let mut input = tokio::io::stdin();
    let mut output = tokio::io::stdout();
    let downstream = async {
        let mut buf = vec![0; 64 * 1024];
        loop {
            let count = read.read(&mut buf).await?;
            if count == 0 {
                return Ok(());
            }
            output.write_all(&buf[..count]).await?;
            output.flush().await?;
        }
    };
    tokio::pin!(downstream);
    tokio::select! {
        result=&mut downstream=>result,
        result=tokio::io::copy(&mut input,&mut write)=>{
            result?;
            write.shutdown().await?;
            downstream.await
        }
    }
}
