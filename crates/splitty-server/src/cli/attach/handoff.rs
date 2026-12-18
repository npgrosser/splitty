//! Interactive attach on a broker-authorized, single-session connection.

use super::{
    native_error, refuse_own_session, show_native, terminal, CliError, DetachKey, Outcome,
};

pub async fn handoff(stream: tokio::net::UnixStream, session: String) -> Result<Outcome, CliError> {
    if !terminal::is_terminal() {
        return Err(CliError::Failed("splitty attach needs a terminal".into()));
    }
    refuse_own_session(&session, std::env::var("SPLITTY_SESSION_ID").ok())?;
    let client = crate::native::client::Connector::default()
        .handoff(stream)
        .await
        .map_err(native_error)?;
    show_native(client, session, DetachKey::default()).await
}
