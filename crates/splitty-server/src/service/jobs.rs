//! The same managed-job operations for UI and scoped control adapters.
use super::reply::{job, Reply};
use crate::jobs::{Actor, JobError, Jobs, WeakJobs};
use http::StatusCode;
use serde::{de::Error, Deserialize, Deserializer};
use serde_json::{Map, Value};
use splitty_core::ids::JobId;
use splitty_core::mux::jobs::{JobLaunch, StartedFrom};
use splitty_core::pty::output::{LogFormat, OutputQuery};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone)]
pub struct Context {
    pub jobs: WeakJobs,
    pub actor: Actor,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    pub data: String,
}

/// A launch with the label that says where it comes from.
pub struct Launch {
    launch: JobLaunch,
    started_from: Option<StartedFrom>,
}

/// The launch rejects unknown fields, which rules out `serde(flatten)`.
impl<'de> Deserialize<'de> for Launch {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut launch = Map::deserialize(deserializer)?;
        let started_from = launch.remove("startedFrom").unwrap_or_default();
        Ok(Self {
            launch: serde_json::from_value(Value::Object(launch)).map_err(D::Error::custom)?,
            started_from: serde_json::from_value(started_from).map_err(D::Error::custom)?,
        })
    }
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Wait {
    pub since: Option<String>,
    #[serde(default)]
    pub wait_ms: u64,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Logs {
    pub cursor: Option<String>,
    pub tail: Option<usize>,
    pub limit: Option<usize>,
    #[serde(default)]
    pub wait_ms: u64,
    #[serde(default)]
    pub format: LogFormat,
}

impl Context {
    fn service(&self) -> Result<Arc<Jobs>, JobError> {
        self.jobs
            .upgrade()
            .ok_or_else(|| JobError::new(503, "shutting_down", "server has stopped"))
    }

    pub async fn launch(&self, request: Launch) -> Result<Reply, JobError> {
        let (access, replay) = self
            .service()?
            .launch(self.actor.clone(), request.launch, request.started_from)
            .await?;
        Ok(job(
            access,
            if replay {
                StatusCode::OK
            } else {
                StatusCode::CREATED
            },
        ))
    }

    pub async fn list(&self) -> Result<Reply, JobError> {
        Ok(job(
            self.service()?.list(&self.actor).await?,
            StatusCode::OK,
        ))
    }

    pub async fn inspect(&self, id: String) -> Result<Reply, JobError> {
        Ok(job(
            self.service()?
                .inspect(&self.actor, &JobId::from(id))
                .await?,
            StatusCode::OK,
        ))
    }

    pub async fn wait(&self, id: String, args: Wait) -> Result<Reply, JobError> {
        let wait = Duration::from_millis(args.wait_ms);
        Ok(job(
            self.service()?
                .wait(&self.actor, &JobId::from(id), args.since.as_deref(), wait)
                .await?,
            StatusCode::OK,
        ))
    }

    pub async fn stop(&self, id: String) -> Result<Reply, JobError> {
        Ok(job(
            self.service()?.stop(&self.actor, &JobId::from(id)).await?,
            StatusCode::OK,
        ))
    }

    pub async fn forget(&self, id: String) -> Result<Reply, JobError> {
        Ok(job(
            self.service()?
                .forget(&self.actor, &JobId::from(id))
                .await?,
            StatusCode::OK,
        ))
    }

    pub async fn input(&self, id: String, input: Input) -> Result<Reply, JobError> {
        Ok(job(
            self.service()?
                .input(&self.actor, &JobId::from(id), input.data)
                .await?,
            StatusCode::OK,
        ))
    }

    pub async fn logs(&self, id: String, args: Logs) -> Result<Reply, JobError> {
        let query = OutputQuery {
            cursor: args.cursor,
            tail: args.tail,
            limit: args.limit.unwrap_or(65536),
            format: args.format,
        };
        Ok(job(
            self.service()?
                .logs(
                    &self.actor,
                    &JobId::from(id),
                    query,
                    Duration::from_millis(args.wait_ms),
                )
                .await?,
            StatusCode::OK,
        ))
    }
}
