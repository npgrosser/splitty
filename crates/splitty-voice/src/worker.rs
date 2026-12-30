//! The thread that all sessions of the application share. It starts with the
//! first one, so an application without speech has none.
use std::future::Future;
use std::sync::OnceLock;
use tokio::runtime::{Builder, Runtime};

pub(crate) fn spawn(task: impl Future<Output = ()> + Send + 'static) {
    static RUNTIME: OnceLock<Option<Runtime>> = OnceLock::new();
    let runtime = RUNTIME.get_or_init(|| {
        Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("splitty-voice")
            .enable_all()
            .build()
            .ok()
    });
    if let Some(runtime) = runtime {
        runtime.spawn(task);
    }
}
