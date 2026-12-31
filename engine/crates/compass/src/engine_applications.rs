//! The engine's applications, for an attached launcher to start with instead
//! of scanning every `.desktop` file a second time.
//!
//! Nothing here is fatal: without an answer the launcher scans for itself.

use std::thread::JoinHandle;
use std::time::Duration;

use compass_ipc::{Request, Response, SocketPath};
use compass_ui::EngineApplications;

/// How long the launcher's start waits for the engine's answer.
const TIMEOUT: Duration = Duration::from_secs(2);

/// [`fetch`] on a thread of its own, since the launcher starts outside any
/// runtime. `None` when no thread could be started.
pub(crate) fn fetch_in_background(socket: SocketPath) -> JoinHandle<Option<EngineApplications>> {
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .inspect_err(|error| tracing::warn!(%error, "scanning for applications here"))
            .ok()?;
        runtime.block_on(fetch(&socket, TIMEOUT))
    })
}

/// The engine's applications, or `None`, logged, when there is no engine at
/// `socket`, it does not answer within `timeout`, or its answer does not decode.
pub async fn fetch(socket: &SocketPath, timeout: Duration) -> Option<EngineApplications> {
    match tokio::time::timeout(timeout, ask(socket)).await {
        Ok(Ok(applications)) => Some(applications),
        Ok(Err(error)) => {
            tracing::warn!(%error, "no applications from the engine; scanning for them here");
            None
        }
        Err(_) => {
            tracing::warn!("the engine did not send its applications; scanning for them here");
            None
        }
    }
}

async fn ask(socket: &SocketPath) -> anyhow::Result<EngineApplications> {
    match compass_ipc::Client::oneshot(socket.as_path(), Request::ApplicationSnapshot).await? {
        Response::ApplicationSnapshot {
            generation,
            snapshot,
        } => Ok(EngineApplications {
            snapshot: postcard::from_bytes(&snapshot)?,
            generation,
        }),
        other => anyhow::bail!("unexpected answer from the engine: {other:?}"),
    }
}
