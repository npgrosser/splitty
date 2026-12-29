//! What a [`Connector`](super::Connector) runs on a host before the bridge,
//! over any SSH client that runs a command there: the install, the handshake
//! and the ends of an older daemon.

use splitty_remote::handshake::{self, Handshake, HandshakeError, RunningDaemon};
use splitty_remote::install::{self, Prepared, Running, Server};
use splitty_remote::ssh::{run_checked, Executor, SshError};
use splitty_transport::{budget::Charged, queue};

use super::{HubError, VERSION};

/// See [`Connector::prepare`](super::Connector::prepare).
pub async fn prepare(
    ssh: &impl Executor,
    running: Running,
    on_install: impl FnOnce(&str) + Send,
) -> Result<Prepared, HubError> {
    let prepared = install::prepare(ssh, VERSION, running, install::payload_for, |probe| {
        on_install(&probe.arch)
    })
    .await?;
    Ok(prepared)
}

/// See [`Connector::handshake`](super::Connector::handshake).
pub async fn handshake(
    ssh: &impl Executor,
    prepared: &Prepared,
    ensure_daemon: bool,
    context: &queue::Context,
) -> Result<Charged<Handshake>, HubError> {
    match handshake::handshake(ssh, &prepared.server, ensure_daemon).await {
        // `prepare` found neither this version installed nor a payload
        // for the host, and the host's `PATH` has no splitty either.
        Err(HandshakeError::Ssh(SshError::NotFound {
            host,
            allocation: _source_allocation,
        })) if prepared.server == Server::Path => {
            let storage = context
                .budget
                .reserve(
                    host.capacity()
                        + prepared.probe.arch.len()
                        + std::mem::size_of::<HubError>()
                        + std::mem::size_of::<splitty_transport::budget::Lease>(),
                    false,
                )
                .map_err(|error| {
                    HubError::NativeBridge(std::io::Error::new(
                        std::io::ErrorKind::WouldBlock,
                        error,
                    ))
                })?;
            Err(HubError::Retained {
                error: Box::new(HubError::NoServer {
                    host,
                    arch: prepared.probe.arch.clone(),
                }),
                allocation: Box::new(storage),
            })
        }
        answer => Ok(answer?),
    }
}

/// See [`Connector::stop_daemon`](super::Connector::stop_daemon).
pub async fn stop_daemon(
    ssh: &impl Executor,
    server: &Server,
    daemon: &RunningDaemon,
) -> Result<(), HubError> {
    let instance = daemon
        .instance
        .as_deref()
        .ok_or_else(|| HubError::NativeTransport {
            host: ssh.host().into(),
        })?;
    let line = server
        .command()
        .word("daemon")
        .word("stop")
        .word("--if-instance")
        .value(instance);
    run_checked(ssh, &line, None)
        .await
        .map_err(HubError::Stop)?;
    Ok(())
}

/// See [`Connector::migrate_legacy`](super::Connector::migrate_legacy).
pub async fn migrate_legacy(
    ssh: &impl Executor,
    server: &Server,
    daemon: &RunningDaemon,
) -> Result<(), HubError> {
    let Some(handshake::LegacyMigration::Ready { token, .. }) = &daemon.legacy_migration else {
        return Err(HubError::MigrationUnavailable {
            message: "Legacy migration is unavailable.".into(),
        });
    };
    let line = server
        .command()
        .word("remote-migrate")
        .word("--expected")
        .value(token);
    run_checked(ssh, &line, None)
        .await
        .map_err(HubError::Stop)?;
    Ok(())
}
