//! The hub's way to hosts over the app's own SSH connections. Every host takes
//! the path it takes in the desktop app: install, handshake, bridge.
use crate::{
    device_key::DeviceKey,
    ssh::{on_runtime_until, Commands, Connection, Pins},
};
use splitty_remote::{
    bridge::{self, NativeBridge},
    handshake::{Handshake, RunningDaemon},
    install::{Prepared, Running, Server},
    ssh::{ConnectionCause, ConnectionError, SshError, SshTarget},
    tunnel::{exposure::Share, PortReservation, PortTunnelError},
};
use splitty_server::hub::{steps, Connector, Forwarding, HubError};
use splitty_transport::{admission, budget::Charged, negotiation, queue, wire};
use std::{
    collections::HashMap,
    future::Future,
    io,
    pin::Pin,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};

type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// How long a connection without a command stays open, so that the steps to a
/// host share one login.
const LINGER: Duration = Duration::from_secs(20);

/// The connection to one host. Its lock makes streams that start together wait
/// for one login.
type Slot = Arc<tokio::sync::Mutex<Weak<Connection>>>;

struct Shared {
    key: Arc<DeviceKey>,
    pins: Arc<dyn Pins>,
    linger: Duration,
    hosts: Mutex<HashMap<String, Slot>>,
}

#[derive(Clone)]
pub struct AppConnector(Arc<Shared>);

impl AppConnector {
    pub fn new(key: Arc<DeviceKey>, pins: Arc<dyn Pins>) -> Self {
        Self::lingering(key, pins, LINGER)
    }

    /// A connector whose unused connections end after `linger`.
    pub fn lingering(key: Arc<DeviceKey>, pins: Arc<dyn Pins>, linger: Duration) -> Self {
        Self(Arc::new(Shared {
            key,
            pins,
            linger,
            hosts: Mutex::default(),
        }))
    }

    /// The open connection to `target`, or a new one.
    pub async fn connection(&self, target: &SshTarget) -> Result<Arc<Connection>, ConnectionError> {
        self.connection_until(std::future::pending(), target).await
    }

    /// Like [`Self::connection`], until `cancelled` resolves. A login can wait
    /// for the user for as long as the app is locked, and the hub, which cancels
    /// it, wants to see its end.
    async fn connection_until(
        &self,
        cancelled: impl Future<Output = ()>,
        target: &SshTarget,
    ) -> Result<Arc<Connection>, ConnectionError> {
        let unreachable = |reason: &dyn std::fmt::Display| ConnectionError {
            cause: ConnectionCause::Unreachable,
            message: format!("{} was not connected: {reason}", target.as_str()),
            hint: None,
        };
        tokio::pin!(cancelled);
        let slot = {
            let mut hosts = self.0.hosts.lock().expect("hosts");
            hosts.retain(|_, slot| {
                Arc::strong_count(slot) > 1
                    || slot.try_lock().is_ok_and(|open| open.strong_count() > 0)
            });
            hosts.entry(target.as_str().to_owned()).or_default().clone()
        };
        let mut open = tokio::select! {
            biased;
            () = &mut cancelled => return Err(unreachable(&"cancelled")),
            open = slot.lock() => open,
        };
        if let Some(connection) = open.upgrade().filter(|connection| !connection.is_closed()) {
            return Ok(connection);
        }
        let (shared, host) = (self.0.clone(), target.clone());
        let connection = on_runtime_until(cancelled, async move {
            let connection =
                Connection::open(&host, shared.key.clone(), shared.pins.as_ref()).await?;
            let connection = Arc::new(connection);
            let held = connection.clone();
            tokio::spawn(async move {
                tokio::time::sleep(shared.linger).await;
                drop(held);
            });
            Ok(connection)
        })
        .await
        .unwrap_or_else(|error| Err(unreachable(&error)))?;
        *open = Arc::downgrade(&connection);
        Ok(connection)
    }

    /// The connection to `target` that something else already opened.
    fn open_connection(&self, target: &SshTarget) -> Option<Arc<Connection>> {
        let slot = {
            let hosts = self.0.hosts.lock().expect("hosts");
            hosts.get(target.as_str())?.clone()
        };
        // Held while a login is under way.
        let open = slot.try_lock().ok()?;
        open.upgrade().filter(|connection| !connection.is_closed())
    }

    /// Runs commands on `target`. A failure to reach it is that of the first
    /// command, as with the system's `ssh`.
    pub async fn commands<'a>(
        &self,
        target: &'a SshTarget,
        context: &'a queue::Context,
    ) -> Result<Commands<'a>, SshError> {
        let mut closing = context.closing();
        let cancelled = async move {
            let _ = closing.wait_for(|closed| *closed).await;
        };
        let connection = self.connection_until(cancelled, target).await;
        let connection = connection.map_err(SshError::Connection)?;
        Ok(Commands {
            target,
            connection,
            context,
        })
    }
}

/// What the user of a computer sees of this device while it uses the Screens of
/// an app that is open there.
fn device_name() -> String {
    #[cfg(target_os = "android")]
    if let Some(model) = system_property(c"ro.product.model") {
        return model;
    }
    "Phone".into()
}

#[cfg(target_os = "android")]
fn system_property(name: &std::ffi::CStr) -> Option<String> {
    let mut value = [0; libc::PROP_VALUE_MAX as usize];
    // SAFETY: the name ends with a zero, and the system writes at most
    // `PROP_VALUE_MAX` bytes with theirs.
    let length = unsafe { libc::__system_property_get(name.as_ptr(), value.as_mut_ptr().cast()) };
    let value = value.get(..usize::try_from(length).ok()?)?;
    let value = String::from_utf8_lossy(value).trim().to_owned();
    (!value.is_empty()).then_some(value)
}

/// Nothing on the device listens for a host.
fn no_shares<T>(port: u16) -> Result<T, HubError> {
    Err(HubError::LocalShare {
        port,
        error: io::Error::new(
            io::ErrorKind::Unsupported,
            "this app shares no port of the device",
        ),
    })
}

impl Connector for AppConnector {
    fn has_own_daemon(&self) -> bool {
        false
    }

    fn prepare<'a>(
        &'a self,
        target: &'a SshTarget,
        running: Running,
        on_install: Box<dyn FnOnce(&str) + Send + 'a>,
        context: &'a queue::Context,
    ) -> BoxFuture<'a, Result<Prepared, HubError>> {
        Box::pin(async move {
            let commands = (self.commands(target, context).await)
                .map_err(|error| HubError::Install(error.into()))?;
            steps::prepare(&commands, running, on_install).await
        })
    }

    fn handshake<'a>(
        &'a self,
        target: &'a SshTarget,
        prepared: &'a Prepared,
        ensure_daemon: bool,
        context: &'a queue::Context,
    ) -> BoxFuture<'a, Result<Charged<Handshake>, HubError>> {
        Box::pin(async move {
            let commands = (self.commands(target, context).await)
                .map_err(|error| HubError::Handshake(error.into()))?;
            steps::handshake(&commands, prepared, ensure_daemon, context).await
        })
    }

    fn stop_daemon<'a>(
        &'a self,
        target: &'a SshTarget,
        server: &'a Server,
        daemon: &'a RunningDaemon,
        context: &'a queue::Context,
    ) -> BoxFuture<'a, Result<(), HubError>> {
        Box::pin(async move {
            let commands = (self.commands(target, context).await).map_err(HubError::Stop)?;
            steps::stop_daemon(&commands, server, daemon).await
        })
    }

    fn migrate_legacy<'a>(
        &'a self,
        target: &'a SshTarget,
        server: &'a Server,
        daemon: &'a RunningDaemon,
        context: &'a queue::Context,
    ) -> BoxFuture<'a, Result<(), HubError>> {
        Box::pin(async move {
            let commands = (self.commands(target, context).await).map_err(HubError::Stop)?;
            steps::migrate_legacy(&commands, server, daemon).await
        })
    }

    fn bridge<'a>(
        &'a self,
        target: &'a SshTarget,
        server: &'a Server,
        daemon: &'a RunningDaemon,
        capacity: (admission::Carrier, admission::Opening),
        context: &'a queue::Context,
    ) -> BoxFuture<'a, Result<NativeBridge, HubError>> {
        Box::pin(async move {
            // An app that is open on a host is reached over the connection of
            // the host, which the user has logged in to.
            let host = target.machine();
            let commands = (self.commands(&host, context).await).map_err(HubError::Bridge)?;
            let line = match target.desktop() {
                Some(instance) => bridge::desktop_command_line(server, instance, &device_name()),
                None => bridge::command_line(server),
            };
            let streams = (commands.connection)
                .command(&line)
                .await
                .map_err(|error| HubError::NativeBridge(aborted(error)))?;
            let expected = negotiation::Expected {
                instance: daemon.instance.as_deref(),
                purpose: &wire::Purpose::Direct,
                mux_protocol: daemon.protocol,
                preparation: wire::HANDSHAKE_TIMEOUT,
            };
            NativeBridge::over_streams(streams, capacity, expected, context.clone())
                .await
                .map_err(HubError::NativeBridge)
        })
    }

    /// Every app of the device reaches its loopback ports already.
    fn may_listen(&self, address: std::net::IpAddr) -> bool {
        address.is_loopback()
    }

    /// Uses the connection of the host's Screens and opens none. The hub starts
    /// a forward again and again, and a login may ask the user, who answers for
    /// the host once.
    fn forward<'a>(
        &'a self,
        target: &'a SshTarget,
        local: PortReservation,
        remote: u16,
    ) -> BoxFuture<'a, Result<Box<dyn Forwarding>, HubError>> {
        Box::pin(async move {
            let connection = self.open_connection(target).ok_or_else(|| {
                let error = ConnectionError {
                    cause: ConnectionCause::Unreachable,
                    message: format!("{} is not connected", target.as_str()),
                    hint: Some("Connect to the host first.".into()),
                };
                HubError::Forward(PortTunnelError::Ssh(SshError::Connection(error)))
            })?;
            let listener = local.into_listener().map_err(HubError::ForwardPort)?;
            let forward = Forward::start(connection, listener, remote);
            Ok(Box::new(forward.map_err(HubError::ForwardPort)?) as Box<dyn Forwarding>)
        })
    }

    fn reserve_share(&self, local: u16) -> BoxFuture<'_, Result<Option<Share>, HubError>> {
        Box::pin(async move { no_shares(local) })
    }

    fn reverse<'a>(
        &'a self,
        _: &'a SshTarget,
        local: u16,
        _: u16,
        _: Option<&'a Share>,
    ) -> BoxFuture<'a, Result<Box<dyn Forwarding>, HubError>> {
        Box::pin(async move { no_shares(local) })
    }
}

/// A loopback port of the device whose connections go to `localhost:<remote>`
/// of the host, each in a channel of its own. It ends with the connection.
struct Forward {
    /// Accepts and carries the connections; resolves with why it ended.
    task: tokio::task::JoinHandle<String>,
}

impl Forward {
    fn start(
        connection: Arc<Connection>,
        listener: std::net::TcpListener,
        remote: u16,
    ) -> io::Result<Self> {
        listener.set_nonblocking(true)?;
        let listener = tokio::net::TcpListener::from_std(listener)?;
        let task = tokio::spawn(async move {
            let mut carried = tokio::task::JoinSet::new();
            let mut watch = tokio::time::interval(Duration::from_secs(1));
            loop {
                tokio::select! {
                    accepted = listener.accept() => match accepted {
                        Ok((mut stream, _)) => {
                            let connection = connection.clone();
                            carried.spawn(async move {
                                // A port nobody listens on closes the connection.
                                if let Ok(mut channel) = connection.dial(remote).await {
                                    let _ = tokio::io::copy_bidirectional(&mut stream, &mut channel).await;
                                }
                            });
                        }
                        Err(error) => return format!("the local port failed: {error}"),
                    },
                    Some(_) = carried.join_next() => {}
                    _ = watch.tick() => if connection.is_closed() {
                        return "the connection to the host ended".into();
                    },
                }
            }
        });
        Ok(Self { task })
    }
}

impl Forwarding for Forward {
    fn ended(&mut self) -> BoxFuture<'_, String> {
        Box::pin(async {
            (&mut self.task)
                .await
                .unwrap_or_else(|error| error.to_string())
        })
    }

    fn stop(&mut self) -> BoxFuture<'_, ()> {
        Box::pin(async {
            self.task.abort();
            // Waits until the task dropped the listener.
            let _ = (&mut self.task).await;
        })
    }
}

impl Drop for Forward {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// A channel that could not be opened: the connection ended meanwhile, and
/// the next attempt opens another one.
fn aborted(error: io::Error) -> io::Error {
    io::Error::new(io::ErrorKind::ConnectionAborted, error)
}
