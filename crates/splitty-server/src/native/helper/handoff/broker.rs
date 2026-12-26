//! The daemon holds no durable registration. Every query is resolved at
//! the helper which still owns the terminal. Only attach switches to a
//! duplex terminal stream and the broker never accepts owner connections.
use super::*;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::time::Duration;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    task::{JoinHandle, JoinSet},
    time::timeout,
};

const DEADLINE: Duration = Duration::from_secs(5);
/// How long a launch waits for the answer of one helper.
pub(super) const CLAIM: Duration = Duration::from_millis(450);
const REQUEST: usize = 4096;
const RESPONSE: usize = 1024 * 1024;

#[derive(Deserialize, Serialize, Debug)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Request {
    Keep {
        instance: String,
        screen: String,
        origin: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        revision: Option<u64>,
    },
    Take {
        instance: String,
        screen: String,
        origin: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        revision: Option<u64>,
    },
    List {},
    Attach {
        instance: String,
        session: String,
    },
    Resume {
        instance: String,
        /// Only if the desktop waits for an application that was lost. Helpers
        /// that do not know this refuse it.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        lost: bool,
    },
}
#[derive(Deserialize, Serialize)]
pub(super) struct Row {
    pub instance: String,
    pub screen: String,
    pub name: Option<String>,
    pub sessions: Vec<String>,
}

#[derive(Deserialize, Serialize, Default)]
pub(super) struct Reply {
    pub instance: Option<String>,
    pub error: Option<String>,
    pub screens: Vec<Row>,
}

async fn read<T: DeserializeOwned>(stream: &mut UnixStream, limit: usize) -> io::Result<T> {
    let len = stream.read_u32().await? as usize;
    if len > limit {
        return Err(invalid("oversized handoff message"));
    }
    let mut bytes = vec![0; len];
    stream.read_exact(&mut bytes).await?;
    Ok(serde_json::from_slice(&bytes)?)
}
async fn write(stream: &mut UnixStream, value: &impl Serialize, limit: usize) -> io::Result<()> {
    let bytes = serde_json::to_vec(value)?;
    if bytes.len() > limit {
        return Err(invalid("oversized handoff message"));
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
pub(super) async fn helper(instance: &str, request: &Request) -> io::Result<(UnixStream, Reply)> {
    let stream = endpoint::connect(&directory(instance)?.join("s")).await?;
    let (stream, reply) = exchange(stream, request).await?;
    if reply.instance.as_deref() != Some(instance) {
        return Err(invalid("wrong desktop helper"));
    }
    Ok((stream, reply))
}

fn socket() -> PathBuf {
    config::run_dir().join("h/b")
}

fn absent(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
    )
}

pub(super) async fn call(request: Request) -> io::Result<(UnixStream, Reply)> {
    let stream = match endpoint::connect(&socket()).await {
        Ok(stream) => stream,
        Err(e) if absent(&e) && matches!(request, Request::Keep { .. }) => {
            let output = tokio::process::Command::new(std::env::current_exe()?)
                .args(["daemon", "start"])
                .env_remove("SPLITTY_SOCK")
                .output()
                .await?;
            endpoint::connect(&socket()).await.map_err(|_| {
                io::Error::other(format!(
                    "handoff broker unavailable, check the installed daemon version. {}",
                    String::from_utf8_lossy(&output.stderr)
                ))
            })?
        }
        Err(e) => return Err(e),
    };
    exchange(stream, &request).await
}

// Do not use the broker catalog for startup. It requires a daemon, and
// two launchers reading the same list have not established ownership.
// The existing Resume transaction checks the instance and grants the
// stream exclusively inside the helper, including for legacy helpers.
// A desktop that has lost its application does not wait for long, so it comes
// before one that was left with kept Screens.
pub(super) async fn resume_available() -> io::Result<Option<UnixStream>> {
    // Leave time for the owner handshake even with abandoned socket files.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    let mut entries = match tokio::fs::read_dir(config::run_dir().join("d")).await {
        Ok(entries) => entries,
        Err(e) if absent(&e) => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut candidates = Vec::new();
    while let Some(entry) = entries.next_entry().await? {
        if tokio::time::Instant::now() >= deadline {
            break;
        }
        let name = entry.file_name();
        if let Some(id) = name.to_str().filter(|v| valid_instance(v)) {
            candidates.push(id.to_owned());
        }
    }
    candidates.sort_unstable();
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
            // A busy helper refuses the claim. An unresponsive or stale peer
            // must not prevent a later live desktop from being reached.
            match tokio::time::timeout_at(until, helper(&instance, &claim)).await {
                Ok(Ok((stream, _))) => return Ok(Some(stream)),
                Ok(Err(_)) => responsive.push(instance),
                Err(_) => {}
            }
        }
        candidates = responsive;
    }
    Ok(None)
}

async fn catalog() -> io::Result<Reply> {
    let mut result = Reply::default();
    let mut entries = match tokio::fs::read_dir(config::run_dir().join("d")).await {
        Ok(entries) => entries,
        Err(e) if absent(&e) => return Ok(result),
        Err(e) => return Err(e),
    };
    while let Some(entry) = entries.next_entry().await? {
        let name = entry.file_name();
        let Some(instance) = name.to_str().filter(|v| valid_instance(v)) else {
            continue;
        };
        match helper(instance, &Request::List {}).await {
            Ok((_, reply)) => result.screens.extend(reply.screens),
            Err(e) if absent(&e) => continue,
            Err(e) => return Err(e),
        }
    }
    result
        .screens
        .sort_by(|a, b| (&a.instance, &a.screen).cmp(&(&b.instance, &b.screen)));
    Ok(result)
}

async fn forward(stream: UnixStream) -> io::Result<()> {
    let (mut client, request) = receive(stream).await?;
    let instance = match &request {
        Request::List {} => return respond(&mut client, catalog().await).await,
        Request::Resume { .. } => {
            return respond(&mut client, Err(invalid("cannot resume through broker"))).await
        }
        Request::Keep { instance, .. }
        | Request::Take { instance, .. }
        | Request::Attach { instance, .. } => instance,
    };
    let (mut upstream, reply) = match helper(instance, &request).await {
        Ok(pair) => pair,
        Err(e) => return respond(&mut client, Err(e)).await,
    };
    respond(&mut client, Ok(reply)).await?;
    if matches!(request, Request::Attach { .. }) {
        tokio::io::copy_bidirectional(&mut client, &mut upstream).await?;
    }
    Ok(())
}

pub async fn start_broker() -> io::Result<JoinHandle<()>> {
    let bound = endpoint::bind(&socket()).await?;
    Ok(tokio::spawn(async move {
        let _guard = bound.guard;
        let mut retry = None;
        let mut tasks = JoinSet::new();
        loop {
            tokio::select! {
                Some(_) = tasks.join_next() => {},
                stream = accept(&bound.listener, &mut retry), if tasks.len() < 64 => {
                    tasks.spawn(forward(stream));
                }
            }
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn malformed_requests_stop_before_routing() {
        assert!(directory("../../daemon").is_err());
        assert!(directory(&"A".repeat(32)).is_err());
        assert!(directory(&"1".repeat(32)).is_ok());
        let (mut client, server) = UnixStream::pair().unwrap();
        client.write_u32(u32::MAX).await.unwrap();
        assert!(receive(server).await.is_err());
        let (mut client, server) = UnixStream::pair().unwrap();
        write(
            &mut client,
            &serde_json::json!({"op":"list","instance":"unused"}),
            REQUEST,
        )
        .await
        .unwrap();
        assert!(receive(server).await.is_err());
        let (client, server) = UnixStream::pair().unwrap();
        let resume = Request::Resume {
            instance: "x".into(),
            lost: false,
        };
        let (result, served) = tokio::join!(exchange(client, &resume), forward(server));
        assert!(result.is_err());
        served.unwrap();
    }
}
