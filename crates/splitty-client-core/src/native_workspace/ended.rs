//! What is left once the service of this computer has ended. The windows keep
//! their pictures, and the user can go through all of them before the
//! application starts again. Nothing else is carried out any more.
use super::*;

/// Runs until the application ends.
pub(super) async fn show_what_is_left(
    mut window: WindowWorkspace,
    mut commands: mpsc::Receiver<Command>,
    updates: &Outbox,
    reason: &str,
    stop: &AtomicBool,
) -> anyhow::Result<()> {
    window.end_service(reason);
    updates.enter(None);
    publish_model(updates, &mut window, stop).await?;
    // The SSH connections that asked have ended, and so have their questions.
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
            CommandKind::OpenWindow { window: opened, .. } => {
                let closed = Update::WindowClosed { window: *opened };
                publish_to(updates, *opened, closed, stop).await?;
                false
            }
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
