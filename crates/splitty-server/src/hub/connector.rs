//! The hub's way to hosts: the system `ssh`, as `splitty connect` uses it,
//! over connections that carry only the commands of the install, the
//! handshake, the update, the bridge and the relay preparation and their
//! standard input and output, only one port forward, or only one remote
//! forward and the relay that serves it.

use futures::future::BoxFuture;
use splitty_remote::bridge::{command_line, desktop_command_line, NativeBridge};
use splitty_remote::handshake::Handshake;
use splitty_remote::handshake::RunningDaemon;
use splitty_remote::install::{self, Prepared, Running, Server};
use splitty_remote::ssh::{run_checked, Ssh, SshTarget};
use splitty_remote::tunnel::{
    parse_prepared, prepare_command, PortReservation, PortTunnel, ReverseTunnel,
};
use splitty_transport::{admission, negotiation, wire};

use super::{steps, Connector, Forwarding, HubError, VERSION};

/// Hosts reached with the system `ssh`, which get this client's own server
/// when they lack it.
pub struct SshConnector;

impl Connector for SshConnector {
    /// On macOS a daemon that was started over SSH has its record elsewhere.
    fn has_own_daemon(&self) -> bool {
        cfg!(target_os = "macos") || matches!(crate::host::running_daemon(), Ok(Some(_)))
    }

    fn prepare<'a>(
        &'a self,
        target: &'a SshTarget,
        running: Running,
        on_install: Box<dyn FnOnce(&str) + Send + 'a>,
        context: &'a splitty_transport::queue::Context,
    ) -> BoxFuture<'a, Result<Prepared, HubError>> {
        Box::pin(async move {
            let ssh = Ssh::stdio_only(target.clone()).with_context(context.clone());
            if target.is_own_machine() {
                let cli = splitty_core::pty::cli_path::current_cli_dir();
                let cli = cli.map(|dir| dir.join("splitty"));
                return Ok(install::prepare_own(
                    &ssh,
                    VERSION,
                    running,
                    cli.as_deref(),
                    install::payload_for,
                    |probe| on_install(&probe.arch),
                )
                .await?);
            }
            steps::prepare(&ssh, running, on_install).await
        })
    }

    fn handshake<'a>(
        &'a self,
        target: &'a SshTarget,
        prepared: &'a Prepared,
        ensure_daemon: bool,
        context: &'a splitty_transport::queue::Context,
    ) -> BoxFuture<'a, Result<splitty_transport::budget::Charged<Handshake>, HubError>> {
        Box::pin(async move {
            let ssh = Ssh::stdio_only(target.clone()).with_context(context.clone());
            steps::handshake(&ssh, prepared, ensure_daemon, context).await
        })
    }

    fn stop_daemon<'a>(
        &'a self,
        target: &'a SshTarget,
        server: &'a Server,
        daemon: &'a RunningDaemon,
        context: &'a splitty_transport::queue::Context,
    ) -> BoxFuture<'a, Result<(), HubError>> {
        Box::pin(async move {
            let ssh = Ssh::stdio_only(target.clone()).with_context(context.clone());
            steps::stop_daemon(&ssh, server, daemon).await
        })
    }

    fn migrate_legacy<'a>(
        &'a self,
        target: &'a SshTarget,
        server: &'a Server,
        daemon: &'a RunningDaemon,
        context: &'a splitty_transport::queue::Context,
    ) -> BoxFuture<'a, Result<(), HubError>> {
        Box::pin(async move {
            let ssh = Ssh::stdio_only(target.clone()).with_context(context.clone());
            steps::migrate_legacy(&ssh, server, daemon).await
        })
    }

    fn bridge<'a>(
        &'a self,
        target: &'a SshTarget,
        server: &'a Server,
        daemon: &'a RunningDaemon,
        capacity: (admission::Carrier, admission::Opening),
        context: &'a splitty_transport::queue::Context,
    ) -> BoxFuture<'a, Result<NativeBridge, HubError>> {
        Box::pin(async move {
            let line = match target.desktop() {
                Some(instance) => desktop_command_line(server, instance, &computer_name()),
                None => command_line(server),
            };
            NativeBridge::open_context(
                &target.machine(),
                &line,
                capacity,
                context.clone(),
                negotiation::Expected {
                    instance: daemon.instance.as_deref(),
                    purpose: &wire::Purpose::Direct,
                    mux_protocol: daemon.protocol,
                    preparation: wire::HANDSHAKE_TIMEOUT,
                },
            )
            .await
            .map_err(HubError::NativeBridge)
        })
    }

    fn forward<'a>(
        &'a self,
        target: &'a SshTarget,
        local: PortReservation,
        remote: u16,
    ) -> BoxFuture<'a, Result<Box<dyn Forwarding>, HubError>> {
        Box::pin(async move {
            let ssh = Ssh::forward_only(target.clone());
            let tunnel = PortTunnel::open(&ssh, local, remote)
                .await
                .map_err(HubError::Forward)?;
            Ok(Box::new(tunnel) as Box<dyn Forwarding>)
        })
    }

    fn reserve_share(
        &self,
        local: u16,
    ) -> BoxFuture<'_, Result<Option<splitty_remote::tunnel::exposure::Share>, HubError>> {
        Box::pin(async move {
            splitty_remote::tunnel::exposure::Share::reserve(local)
                .await
                .map(Some)
                .map_err(|error| HubError::LocalShare { port: local, error })
        })
    }

    fn reverse<'a>(
        &'a self,
        target: &'a SshTarget,
        local: u16,
        port: u16,
        share: Option<&'a splitty_remote::tunnel::exposure::Share>,
    ) -> BoxFuture<'a, Result<Box<dyn Forwarding>, HubError>> {
        Box::pin(async move {
            let share = share.ok_or_else(|| HubError::LocalShare {
                port: local,
                error: std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "reverse forwarding has no reservation",
                ),
            })?;
            share
                .check(local)
                .await
                .map_err(|error| HubError::LocalShare { port: local, error })?;
            let tunnel = self.reverse_tunnel(target, local, port, share).await?;
            Ok(Box::new(tunnel) as Box<dyn Forwarding>)
        })
    }
}

/// What the user of another computer sees of this one.
fn computer_name() -> String {
    #[cfg(unix)]
    let name = nix::unistd::gethostname().ok();
    #[cfg(not(unix))]
    let name = std::env::var_os("COMPUTERNAME");
    name.and_then(|name| name.into_string().ok())
        .unwrap_or_default()
}

impl SshConnector {
    async fn reverse_tunnel(
        &self,
        target: &SshTarget,
        local: u16,
        port: u16,
        share: &splitty_remote::tunnel::exposure::Share,
    ) -> Result<ReverseTunnel, HubError> {
        // The relay is this client's: a kept server of another version
        // may not have it.
        let prepared = self
            .prepare(
                target,
                Running::Install,
                Box::new(|_| {}),
                &Default::default(),
            )
            .await?;
        if prepared.probe.kernel != "Linux" {
            return Err(HubError::ReverseUnsupported {
                host: target.as_str().to_owned(),
                kernel: prepared.probe.kernel,
            });
        }
        let ssh = Ssh::stdio_only(target.clone());
        let output = run_checked(&ssh, &prepare_command(&prepared.server), None)
            .await
            .map_err(HubError::RelayPrepare)?;
        let dir = parse_prepared(&output.stdout).map_err(|detail| HubError::RelayAnswer {
            host: target.as_str().to_owned(),
            detail,
        })?;
        // The directory is the user's own; the name needs only to differ
        // from the other forwards' and from earlier attempts'.
        let name = format!("{:016x}.sock", rand::random::<u64>());
        ReverseTunnel::open_reserved(
            &Ssh::relay_only(target.clone()),
            &prepared.server,
            &dir,
            &name,
            local,
            port,
            share.clone(),
        )
        .await
        .map_err(HubError::Reverse)
    }
}

impl Forwarding for ReverseTunnel {
    fn ended(&mut self) -> BoxFuture<'_, String> {
        Box::pin(self.closed())
    }

    fn stop(&mut self) -> BoxFuture<'_, ()> {
        Box::pin(self.close())
    }
}

impl Forwarding for PortTunnel {
    fn ended(&mut self) -> BoxFuture<'_, String> {
        Box::pin(self.closed())
    }

    fn stop(&mut self) -> BoxFuture<'_, ()> {
        Box::pin(self.close())
    }
}

#[cfg(test)]
mod tests {
    /// A hub names the configuration directory of the server it installed on
    /// a macOS host by the variable that server reads.
    #[test]
    fn the_hub_sets_the_variable_the_server_reads() {
        assert_eq!(
            splitty_remote::install::CONFIG_DIR_VARIABLE,
            splitty_core::config::CONFIG_DIR_VARIABLE
        );
    }
}
