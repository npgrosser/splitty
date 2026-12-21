//! Text-free write-ahead receipts. Recovery has no path to send_exact.
use super::*;
use sha2::{Digest, Sha256};
use std::{
    io,
    path::{Path, PathBuf},
};
use tokio::{fs, io::AsyncWriteExt};

#[derive(Clone)]
pub(super) struct Store(pub Option<PathBuf>);

impl Store {
    pub fn local() -> Self {
        let dir = std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| {
                std::env::var_os("HOME")
                    .map(PathBuf::from)
                    .filter(|p| p.is_absolute())
                    .map(|p| p.join(".local/state"))
            });
        Self(dir.map(|p| p.join("splitty/agent-receipts")))
    }

    fn folder(&self, to: &Address) -> Option<PathBuf> {
        let digest = Sha256::digest(to.to_string().as_bytes());
        Some(self.0.as_ref()?.join(format!("{digest:x}")))
    }

    async fn save(dir: &Path, receipt: &SendReceipt) -> io::Result<()> {
        let path = dir.join(&receipt.message_id);
        let temp = dir.join(format!(".{}", libagentctl::new_message_id()));
        let mut file = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&temp)
            .await?;
        file.write_all(&serde_json::to_vec(receipt)?).await?;
        file.sync_all().await?;
        fs::rename(&temp, path).await?;
        fs::File::open(dir).await?.sync_all().await
    }

    pub async fn submit(
        &self,
        ctl: &AgentCtl,
        to: &Address,
        text: String,
        id: String,
    ) -> Result<(), &'static str> {
        const STORAGE: &str = "Cannot save receipt. Nothing sent.";
        let dir = self.folder(to).ok_or(STORAGE)?;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)
            .await
            .map_err(|_| STORAGE)?;

        let pending = SendReceipt::new(
            to.clone(),
            &id,
            true,
            libagentctl::now_rfc3339(),
            TransportEvidence::Uncertain,
        );
        Self::save(&dir, &pending).await.map_err(|_| STORAGE)?;
        let mut input = MessageSendInput::new(to.to_string(), text);
        input.client_message_id = Some(id.clone());
        let receipt = match ctl.send_exact(input).await {
            Ok(out) => SendReceipt::from_send(&out),
            Err(err) if err.as_protocol().request_sent => {
                SendReceipt::from_error(err.as_protocol(), true).unwrap_or(pending)
            }
            Err(_) => {
                let _ = fs::remove_file(dir.join(id)).await;
                return Err("Not sent. Check the session and its inbox.");
            }
        };
        // A failed update leaves the original uncertain attempt in place.
        if Self::save(&dir, &receipt).await.is_err()
            || receipt.transport == TransportEvidence::Uncertain
        {
            return Err("Delivery uncertain. Check history before sending again.");
        }
        Ok(())
    }

    pub async fn inspect(&self, ctl: &AgentCtl, to: &Address) -> Vec<DeliveryRow> {
        let Some(dir) = self.folder(to) else {
            return vec![];
        };
        let Ok(mut entries) = fs::read_dir(&dir).await else {
            return vec![];
        };
        let mut ids = Vec::new();
        while let Ok(Some(entry)) = entries.next_entry().await {
            let name = entry.file_name();
            if let Some(id) = name.to_str().filter(|id| valid_message_id(id)) {
                // IDs can be reserved by two open panels in the opposite
                // order to actual sends. Order by receipt write time.
                let Ok(meta) = entry.metadata().await else {
                    continue;
                };
                if meta.is_file() && meta.len() <= 64 * 1024 {
                    ids.push((meta.modified().ok(), id.to_owned()));
                }
            }
        }
        ids.sort_unstable();
        let mut rows = Vec::new();
        for (_, id) in ids.into_iter().rev().take(3) {
            let path = dir.join(id.as_str());
            let Ok(meta) = fs::symlink_metadata(&path).await else {
                continue;
            };
            if !meta.is_file() || meta.len() > 64 * 1024 {
                continue;
            }
            let Ok(bytes) = fs::read(path).await else {
                continue;
            };
            let Ok(receipt) = serde_json::from_slice::<SendReceipt>(&bytes) else {
                continue;
            };
            if &receipt.to != to || receipt.message_id != id {
                continue;
            }
            let label = OffsetDateTime::parse(&receipt.sent_at, &Rfc3339)
                .ok()
                .map(local_time)
                .and_then(|t| {
                    t.format(time::macros::format_description!(
                        "[hour]:[minute]:[second]"
                    ))
                    .ok()
                })
                .unwrap_or_default();
            let transport = receipt.transport;
            let (matched, evidence) =
                match ctl.inspect_attempt(AttemptInspectInput::new(receipt)).await {
                    Ok(r) => {
                        let mut parts = vec![r.transport.to_string()];
                        if r.queue != QueueState::NotObservable {
                            parts.push(r.queue.to_string());
                        }
                        parts.push(r.history.to_string());
                        if r.attribution != Attribution::Unbound {
                            parts.push(r.attribution.to_string());
                        }
                        parts.push(r.outcome.to_string());
                        (r.matched_entry_id, parts.join(" · ").replace('_', " "))
                    }
                    Err(_) => (None, format!("{transport} · tracking unavailable")),
                };
            rows.push(DeliveryRow {
                message_id: id,
                matched,
                label: format!("{label}  {evidence}"),
            });
        }
        rows
    }
}
