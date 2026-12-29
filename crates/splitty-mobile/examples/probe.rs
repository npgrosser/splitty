//! Drives the app's service without an interface, as the workspace does:
//! `probe <user@host[:port]> <private directory>`. Its key lies in the directory,
//! as nothing here has a key store, and must be authorized on the host; the
//! host's key is confirmed when asked. Opens a host
//! stream, lists the Screens and says what the host's agents offer.
#[path = "../tests/common/software.rs"]
mod software;

use p256::ecdsa::SigningKey;
use software::{random_key, Software};
use splitty_client_core::embedded::{EmbeddedService, RemoteOnly};
use splitty_mobile::{connector::AppConnector, device_key::DeviceKey, store::Store};
use splitty_remote::{askpass, ssh::SshTarget};
use splitty_transport::queue;
use std::{
    io::Write as _, os::unix::fs::OpenOptionsExt as _, path::Path, sync::Arc, time::Duration,
};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [target, directory] = args.as_slice() else {
        anyhow::bail!("probe <user@host[:port]> <private directory>");
    };
    tokio::spawn(async {
        let mut changes = askpass::changes();
        while changes.changed().await.is_ok() {
            for question in askpass::prompts() {
                println!("asked: {}", question.prompt.replace('\n', " | "));
                let answer = question.confirm.then(|| "yes".to_owned());
                askpass::respond(&question.id, answer);
            }
        }
    });
    let store = Arc::new(Store::new(Path::new(directory).into()));
    let file = Path::new(directory).join("probe_key");
    let key = match std::fs::read(&file) {
        Ok(bytes) => SigningKey::from_slice(&bytes)?,
        Err(_) => {
            let key = random_key();
            let mut options = std::fs::OpenOptions::new();
            let mut file = options
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&file)?;
            file.write_all(&key.to_bytes())?;
            key
        }
    };
    let keys = Software {
        key: Some(key).into(),
        ..Software::default()
    };
    let key = Arc::new(DeviceKey::open(
        Box::new(keys),
        store.clone(),
        software::lock(),
    ));
    println!("key: {}", key.line().unwrap_or_default());
    let connector = AppConnector::new(key, store.clone());
    let service = EmbeddedService::remote_only(RemoteOnly {
        config_dir: store.service(),
        connector: Box::new(connector),
    });
    let started = std::time::Instant::now();
    let mut client = service
        .host_stream(
            SshTarget::parse(target)?,
            false,
            queue::Context::default(),
            |progress| println!("{}: {}", progress.phase, progress.message),
        )
        .await?;
    println!("open after {} ms", started.elapsed().as_millis());
    let end = tokio::time::Instant::now() + Duration::from_secs(3);
    while let Ok(event) = tokio::time::timeout_at(end, client.next_event()).await {
        match event? {
            Some(event) => {
                if let Some(json) = event.json() {
                    println!("{:.4000}", json.to_string());
                }
            }
            None => anyhow::bail!("the host ended the stream"),
        }
    }
    service.close().await?;
    Ok(())
}
