#[cfg(unix)]
mod unix {
    use crate::{AgentCtl, Error, Result};
    use agentctl_protocol::{Address, ErrorCode};
    use serde::{Deserialize, Serialize};
    use std::{
        fs::{DirBuilder, File},
        io::{Read, Seek, Write},
        os::unix::fs::{DirBuilderExt, MetadataExt},
    };

    #[derive(Serialize, Deserialize)]
    struct Record {
        sender: String,
        target: String,
        at: u64,
    }
    pub(crate) async fn reserve(ctl: &AgentCtl, sender: &Address, target: &Address) -> Result<()> {
        let path = ctl.inner.state_dir.clone().ok_or_else(|| {
            Error::invalid("state_dir", "No private state directory is configured")
        })?;
        let sender = sender.to_string();
        let target = target.to_string();
        let maximum = ctl.inner.max_sends;
        tokio::task::spawn_blocking(move || {
            DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&path)
                .map_err(|_| {
                    Error::new(ErrorCode::Internal, "Cannot create sender-limit directory")
                })?;
            let meta = std::fs::symlink_metadata(&path).map_err(|_| {
                Error::new(ErrorCode::Internal, "Cannot inspect sender-limit directory")
            })?;
            if !meta.is_dir()
                || meta.uid() != rustix::process::geteuid().as_raw()
                || meta.mode() & 0o077 != 0
            {
                return Err(Error::new(
                    ErrorCode::Internal,
                    "Sender-limit directory must be private and owned by the current user",
                ));
            }
            use rustix::fs::{Mode, OFlags, open};
            let fd = open(
                path.join("sends.json"),
                OFlags::RDWR | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::RUSR | Mode::WUSR,
            )
            .map_err(|_| Error::new(ErrorCode::Internal, "Cannot open sender-limit state"))?;
            let mut file = File::from(fd);
            file.lock()
                .map_err(|_| Error::new(ErrorCode::Internal, "Cannot lock sender-limit state"))?;
            let mut raw = String::new();
            file.read_to_string(&mut raw)
                .map_err(|_| Error::new(ErrorCode::Internal, "Cannot read sender-limit state"))?;
            let mut records: Vec<Record> = if raw.is_empty() {
                vec![]
            } else {
                serde_json::from_str(&raw).map_err(|_| {
                    Error::new(
                        ErrorCode::Internal,
                        "Invalid sender-limit state; refusing to reset the guard",
                    )
                })?
            };
            let at = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|_| {
                    Error::new(ErrorCode::Internal, "System clock precedes the Unix epoch")
                })?
                .as_millis()
                .try_into()
                .unwrap_or(u64::MAX);
            records.retain(|r| r.at > at.saturating_sub(600_000));
            let count = records
                .iter()
                .filter(|r| r.sender == sender && r.target == target)
                .count();
            if count >= maximum {
                let retry = records
                    .iter()
                    .filter(|r| r.sender == sender && r.target == target)
                    .map(|r| r.at.saturating_add(600_000).saturating_sub(at))
                    .min()
                    .unwrap_or(600_000);
                return Err(
                    Error::new(ErrorCode::RateLimited, "Sender-to-target limit reached")
                        .detail("retry_after_ms", retry),
                );
            }
            records.push(Record { sender, target, at });
            let data = serde_json::to_vec(&records)
                .map_err(|_| Error::new(ErrorCode::Internal, "Cannot encode sender-limit state"))?;
            file.rewind()
                .and_then(|_| file.set_len(0))
                .and_then(|_| file.write_all(&data))
                .and_then(|_| file.sync_data())
                .map_err(|_| Error::new(ErrorCode::Internal, "Cannot save sender-limit state"))?;
            Ok(())
        })
        .await
        .map_err(|_| Error::new(ErrorCode::Internal, "Sender-limit task failed"))?
    }
}
#[cfg(unix)]
pub(crate) use unix::reserve;

#[cfg(not(unix))]
pub(crate) async fn reserve(
    _: &crate::AgentCtl,
    _: &agentctl_protocol::Address,
    _: &agentctl_protocol::Address,
) -> crate::Result<()> {
    Err(crate::Error::new(
        agentctl_protocol::ErrorCode::Unsupported,
        "Native agent sender guards require a Unix host",
    ))
}
