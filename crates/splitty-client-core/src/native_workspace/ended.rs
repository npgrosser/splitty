//! What is left once the service of this computer has ended. The windows keep
//! their pictures, and the user can go through all of them before the
//! application starts again. Nothing else is carried out any more.
use super::*;

/// Runs until the application ends. `returning` are the hosts that it had yet
/// to open again.
pub(super) async fn show_what_is_left(
    mut window: WindowWorkspace,
    returning: Vec<String>,
    mut commands: mpsc::Receiver<Command>,
    updates: &Outbox,
    reason: &str,
    stop: &AtomicBool,
) -> anyhow::Result<()> {
    window.end_service(reason, returning);
    updates.enter(None);
    publish_model(updates, &mut window, stop).await?;
    // What led through the service has ended with it: the forwards, whose ports
    // anybody can listen at from now on, and the connections that SSH asks for.
    let forwards = ForwardSnapshot::ended(window.lifecycle_token());
    publish(updates, Update::Forwards(Arc::new(forwards)), stop).await?;
    publish(updates, Update::SshPrompts(Arc::default()), stop).await?;
    while !stop.load(Ordering::Acquire) {
        let command = tokio::select! {
            command = commands.recv() => command,
            () = tokio::time::sleep(Duration::from_millis(16)) => continue,
        };
        let Some(command) = command else {
            break;
        };
        let (sender, owner) = (command.window(), window.lifecycle_token());
        // It is open already, whatever has become of the one that asked for it.
        if let CommandKind::OpenWindow { window: opened, .. } = command.kind {
            let closed = Update::WindowClosed { window: opened };
            publish_to(updates, opened, closed, stop).await?;
            continue;
        }
        if !window.enter(sender) {
            continue;
        }
        let looks_elsewhere = match &command.kind {
            CommandKind::Focus { screen, route } => window.focus_terminal(screen, route).is_ok(),
            CommandKind::Select { screen, pane } => (command.source)
                .and_then(|source| window.select_tab_while_away(source, screen, pane))
                .unwrap_or_default(),
            CommandKind::SwitchScreen(screen) => window.select(owner, screen).is_ok(),
            CommandKind::CycleScreen { step } => adjacent_screen(&window, *step)
                .is_some_and(|screen| window.select(owner, &screen).is_ok()),
            kind => {
                let reason = "The terminal service has ended".to_owned();
                match outdated_command(command.source, kind, reason) {
                    // The window says so all the time.
                    None | Some(Update::Status(_) | Update::AppearanceError { .. }) => {}
                    Some(answer) => publish_to(updates, sender, answer, stop).await?,
                }
                false
            }
        };
        if looks_elsewhere {
            publish_model(updates, &mut window, stop).await?;
        }
    }
    Ok(())
}
