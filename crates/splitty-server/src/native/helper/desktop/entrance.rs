//! What reaches the private service of a desktop app beside the application
//! that has started it: the question which Screens are open, a device, and an
//! application that takes over a service whose own one was lost. Each asks with
//! one request at the service's private socket. The last two turn the
//! connection into that of a client or of an application.
use super::*;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use splitty_remote::handshake::OpenDesktop;
use std::{path::Path, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    task::JoinSet,
    time::timeout,
};

const DEADLINE: Duration = Duration::from_secs(5);
/// How long a launch waits for the answer of one service.
pub(super) const CLAIM: Duration = Duration::from_millis(450);
/// How long the answers of all services together may take, for somebody who
/// wants to know what is open. One that is left out counts as closed, also on a
/// busy computer.
const ANSWERS: Duration = Duration::from_secs(2);
const REQUEST: usize = 4096;
const RESPONSE: usize = 1024 * 1024;
/// More than this at once is no use of desktops. Sockets that a killed service
/// has left count as well, until another one removes them.
const CANDIDATES: usize = 64;

#[derive(Deserialize, Serialize, Debug)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Request {
    Describe {},
    /// Go on as the connection of a client on another device.
    Enter {
        instance: String,
        device: String,
    },
    /// Go on as the connection of an application.
    Resume {
        instance: String,
        /// Only if the desktop waits for an application that was lost. An
        /// earlier version also gives back one that it has kept beyond a quit.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        lost: bool,
    },
}

#[derive(Deserialize, Serialize, Default, Debug)]
pub(super) struct Reply {
    pub instance: Option<String>,
    pub error: Option<String>,
    /// An application of an earlier version reads this list, which is empty
    /// for what it asks.
    #[serde(default)]
    pub screens: [(); 0],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desktop: Option<OpenDesktop>,
}

impl Reply {
    fn open(self, instance: &str) -> io::Result<OpenDesktop> {
        let desktop = self.desktop.filter(|open| open.instance == instance);
        desktop.ok_or_else(|| invalid("the desktop does not say what is open"))
    }
}

async fn read<T: DeserializeOwned>(stream: &mut UnixStream, limit: usize) -> io::Result<T> {
    let len = stream.read_u32().await? as usize;
    if len > limit {
        return Err(invalid("oversized desktop message"));
    }
    let mut bytes = vec![0; len];
    stream.read_exact(&mut bytes).await?;
    Ok(serde_json::from_slice(&bytes)?)
}

async fn write(stream: &mut UnixStream, value: &impl Serialize, limit: usize) -> io::Result<()> {
    let bytes = serde_json::to_vec(value)?;
    if bytes.len() > limit {
        return Err(invalid("oversized desktop message"));
    }
    stream.write_u32(bytes.len() as u32).await?;
    stream.write_all(&bytes).await
}

pub(super) async fn receive(mut stream: UnixStream) -> io::Result<(UnixStream, Request)> {
    endpoint::verify_peer(&stream)?;
    let request = timeout(DEADLINE, read(&mut stream, REQUEST)).await??;
    Ok((stream, request))
}

pub(super) async fn respond(stream: &mut UnixStream, result: io::Result<Reply>) -> io::Result<()> {
    let message = result.unwrap_or_else(|e| Reply {
        error: Some(e.to_string()),
        ..Reply::default()
    });
    timeout(DEADLINE, write(stream, &message, RESPONSE)).await?
}

pub(super) async fn exchange(
    mut stream: UnixStream,
    request: &Request,
) -> io::Result<(UnixStream, Reply)> {
    timeout(DEADLINE, async {
        write(&mut stream, request, REQUEST).await?;
        let reply: Reply = read(&mut stream, RESPONSE).await?;
        if let Some(error) = reply.error {
            return Err(io::Error::other(error));
        }
        Ok((stream, reply))
    })
    .await?
}

/// Asks the service of `instance` in `desktops`.
async fn ask(
    desktops: &Path,
    instance: &str,
    request: &Request,
) -> io::Result<(UnixStream, Reply)> {
    if !valid_instance(instance) {
        return Err(invalid("invalid desktop instance"));
    }
    let stream = endpoint::connect(&desktops.join(instance).join(SOCKET)).await?;
    let (stream, reply) = exchange(stream, request).await?;
    if reply.instance.as_deref() != Some(instance) {
        return Err(invalid("another desktop has answered"));
    }
    Ok((stream, reply))
}

/// The instances with a socket below `desktops`, of services that run or have
/// run, the newest first.
async fn with_socket(desktops: &Path) -> Vec<String> {
    let desktops = desktops.to_owned();
    let found = tokio::task::spawn_blocking(move || {
        let entries = std::fs::read_dir(desktops).into_iter().flatten().flatten();
        let begun = |entry: std::fs::DirEntry| {
            let id = entry.file_name().into_string().ok()?;
            let socket = std::fs::symlink_metadata(entry.path().join(SOCKET)).ok()?;
            valid_instance(&id).then_some((socket.modified().ok()?, id))
        };
        let mut found: Vec<_> = entries.filter_map(begun).collect();
        found.sort_unstable_by(|a, b| b.cmp(a));
        found.into_iter().map(|(_, id)| id).collect::<Vec<_>>()
    });
    found.await.unwrap_or_default()
}

async fn instances(desktops: &Path) -> Vec<String> {
    let mut found = with_socket(desktops).await;
    if found.len() > CANDIDATES {
        // Most of them belong to services that were killed.
        for id in &found {
            let _ = remove_if_abandoned(&desktops.join(id)).await;
        }
        found = with_socket(desktops).await;
    }
    found.truncate(CANDIDATES);
    found
}

/// Who holds the lock of a directory is alive.
async fn remove_if_abandoned(directory: &Path) -> io::Result<()> {
    let lock = endpoint::InstanceLock::acquire(directory)?;
    for socket in [SOCKET, CONTROL] {
        lock.cleanup_socket(&directory.join(socket)).await?;
    }
    std::fs::remove_file(directory.join(endpoint::LOCK_NAME))?;
    std::fs::remove_dir(directory)
}

/// The open desktops of this account that admit devices, the oldest first. One
/// that refuses, hangs or does not know the question is left out.
pub(super) async fn open_in(places: &[PathBuf]) -> Vec<OpenDesktop> {
    let mut asked = JoinSet::new();
    for desktops in places {
        for instance in instances(desktops).await {
            let desktops = desktops.clone();
            asked.spawn(async move {
                let (_, reply) = ask(&desktops, &instance, &Request::Describe {}).await?;
                reply.open(&instance)
            });
        }
    }
    let mut open = Vec::new();
    let answers = async {
        while let Some(answer) = asked.join_next().await {
            open.extend(answer.ok().and_then(Result::ok));
        }
    };
    let _ = timeout(ANSWERS, answers).await;
    open.sort_by(|a, b| (&a.started_at, &a.instance).cmp(&(&b.started_at, &b.instance)));
    open.truncate(splitty_remote::handshake::MAX_DESKTOPS);
    open
}

/// The connection of `device` to the open desktop `instance`, and what that is.
pub(super) async fn enter_in(
    places: &[PathBuf],
    instance: &str,
    device: &str,
) -> io::Result<(UnixStream, OpenDesktop)> {
    let request = Request::Enter {
        instance: instance.to_owned(),
        device: device.to_owned(),
    };
    let closed = "Splitty is not open here any more.";
    let mut failure = io::Error::new(io::ErrorKind::NotFound, closed);
    for desktops in places {
        match ask(desktops, instance, &request).await {
            Ok((stream, reply)) => return Ok((stream, reply.open(instance)?)),
            Err(error) if absent(&error) => {}
            Err(error) => failure = error,
        }
    }
    Err(failure)
}

fn absent(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
    )
}

/// The connection of an application to a desktop that has lost its own, or to
/// one that an earlier version has left with kept Screens. The first one does
/// not wait for long, so it comes first. The service itself grants the claim,
/// so that two launches at once cannot both have it.
pub(super) async fn resume_available(desktops: &Path) -> Option<UnixStream> {
    // Leave time for the owner handshake even with abandoned socket files.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    let mut candidates = instances(desktops).await;
    for lost in [true, false] {
        let mut responsive = Vec::new();
        for instance in candidates {
            let now = tokio::time::Instant::now();
            if now >= deadline {
                break;
            }
            let claim = Request::Resume {
                instance: instance.clone(),
                lost,
            };
            let until = deadline.min(now + CLAIM);
            // A busy service refuses the claim. An unresponsive or stale peer
            // must not prevent a later live desktop from being reached.
            match tokio::time::timeout_at(until, ask(desktops, &instance, &claim)).await {
                Ok(Ok((stream, _))) => return Some(stream),
                Ok(Err(_)) => responsive.push(instance),
                Err(_) => {}
            }
        }
        candidates = responsive;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    #[tokio::test]
    async fn what_is_no_request_is_refused_before_it_is_read_as_one() {
        let (mut client, server) = UnixStream::pair().unwrap();
        client.write_u32(u32::MAX).await.unwrap();
        assert!(receive(server).await.is_err());
        for request in [
            json!({"op":"list"}),
            json!({"op":"describe","instance":"a"}),
            json!({"op":"enter","instance":"a"}),
        ] {
            let (mut client, server) = UnixStream::pair().unwrap();
            write(&mut client, &request, REQUEST).await.unwrap();
            assert!(receive(server).await.is_err(), "{request}");
        }
        for invalid in ["../../daemon", "", &"A".repeat(32)] {
            let asked = ask(Path::new("/"), invalid, &Request::Describe {}).await;
            assert_eq!(asked.unwrap_err().kind(), io::ErrorKind::InvalidData);
        }
    }

    /// An application of an earlier version takes over a desktop of this one.
    #[test]
    fn the_answer_to_a_claim_has_what_earlier_versions_read() {
        let reply = Reply {
            instance: Some("a".into()),
            ..Reply::default()
        };
        let reply = serde_json::to_value(reply).unwrap();
        assert_eq!(reply, json!({"instance":"a","error":null,"screens":[]}));
        let claim = json!({"op":"resume","instance":"a"});
        let claim = serde_json::from_value::<Request>(claim).unwrap();
        assert!(matches!(claim, Request::Resume { lost: false, .. }));
    }

    /// A computer that is switched off while an app is open keeps its directory,
    /// every time.
    #[tokio::test]
    async fn what_killed_services_leave_hides_no_live_one_and_goes() {
        use std::os::unix::fs::PermissionsExt;
        let directory = tempfile::tempdir().unwrap();
        let name = |number: usize| format!("{number:032x}");
        let place = |number: usize| directory.path().join(name(number));
        let is_private = |path: &Path| {
            let mode = std::fs::Permissions::from_mode(0o600);
            std::fs::set_permissions(path, mode).unwrap();
        };
        let live = endpoint::bind(&place(500).join(SOCKET)).await.unwrap();
        std::thread::sleep(Duration::from_millis(20));
        for number in 0..CANDIDATES {
            assert_eq!(instances(directory.path()).await.len(), number + 1);
            splitty_core::config::ensure_private_dir(&place(number)).unwrap();
            for socket in [SOCKET, CONTROL].map(|socket| place(number).join(socket)) {
                drop(std::os::unix::net::UnixListener::bind(&socket).unwrap());
                is_private(&socket);
            }
            let lock = place(number).join(endpoint::LOCK_NAME);
            std::fs::write(&lock, "").unwrap();
            is_private(&lock);
        }
        // It is the oldest of all.
        assert_eq!(instances(directory.path()).await, [name(500)]);
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 1);
        drop(live);
    }

    /// remote-hosts, Open Desktops Of A Host (App of an earlier version, A
    /// service that hangs).
    #[tokio::test]
    async fn only_desktops_that_answer_for_themselves_are_open() {
        let directory = tempfile::tempdir().unwrap();
        let mut services = JoinSet::new();
        let mut guards = Vec::new();
        let instance = |digit: char| digit.to_string().repeat(32);
        let desktop = |instance: &str, started: &str| {
            json!({"instance":instance,"error":null,"screens":[],"desktop":{
                "instance":instance,"version":"0.8.0","protocol":1,"transportVersion":1,
                "pid":1,"startedAt":started,"screens":[]}})
        };
        let refusal = json!({"instance":null,"error":"this desktop admits no other device"});
        let answers: [(char, Option<Value>); 6] = [
            ('a', Some(desktop(&instance('a'), "20"))),
            ('b', Some(desktop(&instance('b'), "10"))),
            ('c', Some(desktop(&instance('a'), "30"))),
            ('d', Some(refusal)),
            ('e', Some(json!({"instance":instance('e'),"error":null}))),
            // It says nothing.
            ('f', None),
        ];
        for (digit, answer) in answers {
            let path = directory.path().join(instance(digit)).join(SOCKET);
            let bound = endpoint::bind(&path).await.unwrap();
            guards.push(bound.guard);
            services.spawn(async move {
                let mut open = Vec::new();
                while let Ok((mut stream, _)) = bound.listener.accept().await {
                    if let Some(answer) = &answer {
                        let _ = read::<Value>(&mut stream, REQUEST).await;
                        let _ = write(&mut stream, answer, RESPONSE).await;
                    }
                    open.push(stream);
                }
            });
        }
        std::fs::create_dir(directory.path().join("no instance")).unwrap();
        let places = [directory.path().to_owned(), directory.path().join("absent")];
        let started = tokio::time::Instant::now();
        let open = open_in(&places).await;
        assert!(
            started.elapsed() < 2 * ANSWERS,
            "one that hangs is left out"
        );
        let open: Vec<_> = open.into_iter().map(|open| open.instance).collect();
        assert_eq!(open, [instance('b'), instance('a')]);

        let entered = enter_in(&places, &instance('d'), "laptop").await;
        let refused = entered.unwrap_err().to_string();
        assert_eq!(refused, "this desktop admits no other device");
        let closed = enter_in(&places, &instance('0'), "laptop").await;
        assert_eq!(closed.unwrap_err().kind(), io::ErrorKind::NotFound);
        services.shutdown().await;
    }
}
