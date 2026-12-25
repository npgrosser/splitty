//! Opt-in charged snapshots for UI integration tests only.

use super::*;
use crate::settings::SettingsMetadata;
use splitty_core::config::settings_metadata;
use splitty_transport::budget::ConnectionBudget;
use std::sync::Arc;

#[derive(Clone, Copy)]
pub enum Availability {
    Full,
    MissingMetadata,
}

/// Build the same presentation type the owned local reader publishes, with
/// a real charged lease and unchanged confirmed settings across failure cases.
pub fn settings_snapshot(
    connection_id: Uuid,
    generation: u64,
    availability: Availability,
) -> Arc<AppearanceSnapshot> {
    settings_snapshot_with_pin(connection_id, generation, availability, true)
}

/// Keep the charged settings shape while varying the authoritative Drawer pin.
pub fn settings_snapshot_with_pin(
    connection_id: Uuid,
    generation: u64,
    availability: Availability,
    pinned: bool,
) -> Arc<AppearanceSnapshot> {
    let metadata = (!matches!(availability, Availability::MissingMetadata)).then(settings_metadata);
    snapshot(connection_id, generation, metadata, pinned)
}

/// The settings metadata this build's server publishes, to change in a test.
pub fn server_metadata() -> serde_json::Value {
    settings_metadata()
}

/// A snapshot with this metadata, as from a server whose limits differ.
pub fn settings_snapshot_with_metadata(
    connection_id: Uuid,
    generation: u64,
    metadata: serde_json::Value,
) -> Arc<AppearanceSnapshot> {
    snapshot(connection_id, generation, Some(metadata), true)
}

/// A snapshot with the server's metadata whose terminal settings add these
/// values (`fontFamily`, `fontSize`, …) to the fixture's, and whose
/// appearance settings take these (`zoom`, `zoomScope`, …).
pub fn settings_snapshot_with_terminal(
    connection_id: Uuid,
    generation: u64,
    terminal: serde_json::Value,
    appearance: serde_json::Value,
) -> Arc<AppearanceSnapshot> {
    settings_snapshot_for_scheme(
        connection_id,
        generation,
        ColorScheme::Dark,
        terminal,
        appearance,
    )
}

/// [`settings_snapshot_with_terminal`], read for the operating system's
/// preference `scheme`.
pub fn settings_snapshot_for_scheme(
    connection_id: Uuid,
    generation: u64,
    scheme: ColorScheme,
    terminal: serde_json::Value,
    appearance: serde_json::Value,
) -> Arc<AppearanceSnapshot> {
    let mut stored = serde_json::json!({"theme": "default", "closeOnExit": "graceful"});
    splitty_core::config::deep_merge(&mut stored, terminal);
    let mut settings =
        serde_json::to_value(AppearanceSettings::default()).expect("default appearance");
    splitty_core::config::deep_merge(&mut settings, appearance);
    build(
        connection_id,
        generation,
        Some(settings_metadata()),
        true,
        stored,
        serde_json::from_value(settings).expect("test appearance settings"),
        scheme,
    )
}

/// A snapshot whose setting for HTML files is this one.
pub fn settings_snapshot_for_html(
    connection_id: Uuid,
    generation: u64,
    run_html: bool,
) -> Arc<AppearanceSnapshot> {
    let mut settings = presentation(
        true,
        serde_json::json!({"theme": "default", "closeOnExit": "graceful"}),
        AppearanceSettings::default(),
    );
    settings.viewer.run_html = run_html;
    charged(
        connection_id,
        generation,
        Some(settings_metadata()),
        settings,
        ColorScheme::Dark,
    )
}

fn snapshot(
    connection_id: Uuid,
    generation: u64,
    metadata: Option<serde_json::Value>,
    pinned: bool,
) -> Arc<AppearanceSnapshot> {
    build(
        connection_id,
        generation,
        metadata,
        pinned,
        serde_json::json!({"theme": "default", "closeOnExit": "graceful"}),
        AppearanceSettings::default(),
        ColorScheme::Dark,
    )
}

fn build(
    connection_id: Uuid,
    generation: u64,
    metadata: Option<serde_json::Value>,
    pinned: bool,
    terminal: serde_json::Value,
    appearance: AppearanceSettings,
    scheme: ColorScheme,
) -> Arc<AppearanceSnapshot> {
    let settings = presentation(pinned, terminal, appearance);
    charged(connection_id, generation, metadata, settings, scheme)
}

fn presentation(
    pinned: bool,
    terminal: serde_json::Value,
    appearance: AppearanceSettings,
) -> HomePresentation {
    let drawer = DrawerSettings {
        pinned,
        ..DrawerSettings::default()
    };
    HomePresentation {
        appearance,
        drawer,
        terminal: serde_json::from_value(terminal).expect("test terminal preferences"),
        remote: Default::default(),
        native_tabs: Default::default(),
        agents: Default::default(),
        viewer: Default::default(),
        editors: Default::default(),
    }
}

fn charged(
    connection_id: Uuid,
    generation: u64,
    metadata: Option<serde_json::Value>,
    settings: HomePresentation,
    scheme: ColorScheme,
) -> Arc<AppearanceSnapshot> {
    let budget = ConnectionBudget::default();
    let metadata_error = metadata
        .is_none()
        .then(|| "Metadata unavailable".to_owned());
    let metadata = metadata.map(|metadata| {
        let metadata =
            serde_json::from_value::<SettingsMetadata>(metadata).expect("test settings metadata");
        Arc::new(budget.charge(0, false, || metadata).expect("test charge"))
    });
    Arc::new(AppearanceSnapshot {
        connection_id,
        generation,
        settings: budget.charge(0, false, || settings).expect("test charge"),
        scheme,
        terminal_generation: generation,
        metadata,
        metadata_error,
    })
}
