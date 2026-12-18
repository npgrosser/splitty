//! Linux/WSL lifetime experiment. Run via scripts/testing/handoff.py only.
//! No daemon, persistent marker, discovery, or public handoff endpoint.
#[cfg(target_os = "linux")]
mod probe {
    use serde_json::{json, Value};
    use splitty_core::pty::{terminal::LocalTerminals, Backend};
    use splitty_server::{
        client_session::codec::decode_binary_frame,
        control,
        native::client::{Client, Connector},
        service::{
            catalog::{Operation, Role},
            runtime::{self, Runtime},
        },
    };
    use splitty_transport::wire::Kind;
    use std::{
        fs, io,
        path::Path,
        sync::Arc,
        time::{Duration, Instant},
    };
    use tokio::{
        io::{AsyncBufReadExt, BufReader},
        time::{sleep, timeout},
    };

    async fn operation(api: &mut Client, screen: &str, op: Value) -> io::Result<()> {
        if op["type"] == "apply_template" {
            let count = op["paneIds"].as_object().unwrap().len();
            api.sender().json(
                Kind::Text,
                &json!({"type":"mux.op","screenId":screen,"op":op}),
            )?;
            let mut spawned = 0;
            while spawned < count {
                let frame = api
                    .recv()
                    .await
                    .ok_or_else(|| io::Error::other("connection lost"))?;
                if frame.frame.kind == Kind::Text {
                    let event: Value = frame.frame.decode()?;
                    match event["type"].as_str() {
                        Some("mux.pane_spawned") => spawned += 1,
                        Some("error" | "mux.error") => {
                            return Err(io::Error::other(event.to_string()))
                        }
                        _ => {}
                    }
                }
            }
            return Ok(());
        }
        let args = json!({"body":{"screenId":screen,"op":op}});
        let reply = api
            .request(Operation::MuxOp, args.as_object().unwrap().clone())
            .await?;
        if reply.status != 200 {
            return Err(io::Error::other(format!(
                "mux.op {}: {}",
                reply.status, reply.body
            )));
        }
        Ok(())
    }

    async fn wait(name: &str) {
        while !Path::new(name).exists() {
            sleep(Duration::from_millis(10)).await;
        }
    }

    // A real, independently negotiated client. Capture the VT snapshot and
    // subsequent live bytes separately so replay alone cannot pass this check.
    async fn observe(mut client: Client, id: &str, phase: &str, cols: u16) -> io::Result<()> {
        let sender = client.sender();
        sender.json(
            Kind::Text,
            &json!({"type":"attach","id":id,"terminalState":true}),
        )?;
        let mut revision = None;
        let mut ready = false;
        let mut resized = false;
        let mut snapshot = Vec::new();
        let mut live = Vec::new();
        loop {
            let frame = client
                .recv()
                .await
                .ok_or_else(|| io::Error::other("client lost"))?;
            match frame.frame.kind {
                Kind::Binary => {
                    let (_, bytes) = decode_binary_frame(frame.frame.application()?.1).unwrap();
                    if ready {
                        live.extend_from_slice(bytes);
                        if resized && live.iter().filter(|b| **b == b'\n').count() >= 5 {
                            break;
                        }
                    } else {
                        assert!(revision.is_some());
                        snapshot.extend_from_slice(bytes);
                    }
                }
                Kind::Text => {
                    let event: Value = frame.frame.decode()?;
                    match event["type"].as_str() {
                        Some("terminal.snapshot") => {
                            revision = Some(event["revision"].as_u64().unwrap());
                        }
                        Some("terminal.ready") => {
                            assert_eq!(revision, event["revision"].as_u64());
                            ready = true;
                        }
                        Some("attached") => {
                            assert!(ready && !snapshot.is_empty(), "expected a VT snapshot");
                            sender.json(
                                Kind::Text,
                                &json!({"type":"resize","id":id,"cols":cols,"rows":40}),
                            )?;
                        }
                        Some("size") if event["cols"] == cols => resized = true,
                        Some("error") => return Err(io::Error::other(event.to_string())),
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        fs::write(format!("{phase}.vt"), snapshot)?;
        fs::write(format!("{phase}.live"), live)?;
        fs::write(format!("{phase}.revision"), revision.unwrap().to_string())?;
        client.finish().await
    }

    async fn exercise(service: &Runtime, start: Instant) -> io::Result<()> {
        let connector = Connector::default();
        let connect = || connector.embedded(service.state.clone(), Role::Main);
        let mut desktop = connect().await?;
        if std::env::args().nth(1).as_deref() == Some("--benchmark") {
            let in_process = start.elapsed();
            desktop.finish().await?;
            let start = Instant::now();
            let mut command = tokio::process::Command::new("./splitty");
            command.args([
                "desktop-backend",
                "--transport",
                "native-v1",
                "--backend",
                "embedded",
                "--owner",
            ]);
            let owner = splitty_remote::owner::Owner::spawn(
                command,
                splitty_core::protocol::PROTOCOL_VERSION,
            )
            .await?;
            let client = owner
                .open_context(None, false, Default::default(), |_| {})
                .await?;
            println!("{} {}", in_process.as_micros(), start.elapsed().as_micros());
            client.finish().await?;
            owner.close_result().await?;
            return Ok(());
        }
        operation(&mut desktop, "work", json!({
            "type":"apply_template","createScreen":true,
            "paneIds":{"feed":"feed","idle":"idle"},
            "template":{"name":"Work","layout":{"split":"horizontal","children":[{"slot":"feed"},{"slot":"idle"}]},
                "panes":{"feed":{"command":"exec /bin/sh $HOME/feed.sh","restore_mode":"close"},
                         "idle":{"command":"exec /bin/sh $HOME/idle.sh","restore_mode":"close"}}}
        })).await?;
        operation(&mut desktop, "local", json!({
            "type":"apply_template","createScreen":true,"paneIds":{"temp":"temp"},
            "template":{"name":"Local","layout":{"slot":"temp"},
                "panes":{"temp":{"command":"exec /bin/sh $HOME/temp.sh","restore_mode":"close"}}}
        })).await?;
        for file in ["feed.pid", "idle.pid", "temp.pid", "producing"] {
            wait(file).await;
        }
        let store = &service.state.mux_store;
        let session = || store.session_id_for_pane(&"feed".into()).unwrap();
        let id = session();
        let idle = store.session_id_for_pane(&"idle".into()).unwrap();
        let blocked = service.pty.get(idle.as_str()).unwrap();
        let writer = tokio::spawn(async move { blocked.write(&vec![b'x'; 256 * 1024]).await });
        observe(connect().await?, id.as_str(), "before", 94).await?;
        assert!(!writer.is_finished(), "expected input backpressure");
        fs::write("ready", id.as_str())?;

        // Test-only stand-in for an acknowledged handoff. EOF alone never
        // promotes anything. Desktop commands stop before another client opens.
        let mut owner = BufReader::new(tokio::io::stdin()).lines();
        let keep = owner.next_line().await?.as_deref() == Some("keep work");
        if keep {
            fs::write("accepted", id.as_str())?;
            assert!(owner.next_line().await?.is_none());
        }
        desktop.finish().await?;
        if !keep {
            return Ok(());
        }

        let mut manager = connect().await?;
        let remaining = store.get_workspace_state().screens;
        for screen in remaining.keys().filter(|key| key.as_str() != "work") {
            operation(
                &mut manager,
                screen.as_str(),
                json!({"type":"close_screen"}),
            )
            .await?;
        }
        assert_eq!(store.screen_count(), 1);
        assert_eq!(session(), id);
        fs::write("retained", id.as_str())?;
        wait("reconnect").await;
        observe(connect().await?, id.as_str(), "after", 108).await?;
        assert!(!writer.is_finished(), "blocked pane lost its pending write");
        assert_eq!(store.session_id_for_pane(&"idle".into()), Some(idle));
        manager.finish().await?;
        let mut changes = store.changes();
        fs::write("observed", id.as_str())?;
        // Closing the last Screen via the original shell socket ends the
        // helper. No test command tells this process to exit on success.
        while store.screen_count() != 0 {
            changes.changed().await.map_err(io::Error::other)?;
        }
        assert!(
            writer.await?.is_err(),
            "pending input outlived its terminal"
        );
        Ok(())
    }

    #[tokio::main(worker_threads = 3)]
    pub async fn run() -> io::Result<()> {
        let start = Instant::now();
        let home = std::env::current_dir()?;
        assert_eq!(std::env::var_os("HOME").as_deref(), Some(home.as_os_str()));
        assert_eq!(
            std::env::var_os("SPLITTY_CONFIG_DIR"),
            Some(home.join("config").into_os_string())
        );
        assert!(home.join("feed.sh").is_file());
        let path = control::socket_path();
        let service = runtime::build("embedded", None, Arc::new(LocalTerminals), &path);
        let channel = control::spawn_at(service.state.clone(), path);
        fs::write("helper.pid", std::process::id().to_string())?;
        let result = tokio::select! {
            result = timeout(Duration::from_secs(30), exercise(&service, start)) => result,
            _ = wait("abort") => Ok(Err(io::Error::other("aborted by harness"))),
        };
        service.close().await?;
        channel.shutdown();
        result.map_err(io::Error::other)??;
        fs::write("closed", "ok")
    }
}

#[cfg(target_os = "linux")]
fn main() -> std::io::Result<()> {
    probe::run()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("This experiment requires Linux or WSL.");
}
