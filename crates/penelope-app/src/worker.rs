//! Execution permit for one resumable turn.
use std::{cell::RefCell, future::Future};
use tokio::sync::OwnedSemaphorePermit;
tokio::task_local! {
    static WORKER: RefCell<Option<OwnedSemaphorePermit>>;
}

/// Suspend the caller, keeping its cancellation token, receipts and heartbeat.
/// Outside the daemon (tests, child processes) there is no shared worker pool.
pub async fn inference<T>(request: impl Future<Output = T>) -> T {
    let Some(permit) = WORKER.try_with(|cell| cell.take()).ok().flatten() else {
        return request.await;
    };
    let pool = permit.semaphore().clone();
    drop(permit);
    let result = request.await;
    let permit = pool.acquire_owned().await.expect("private pool");
    WORKER.with(|cell| cell.replace(Some(permit)));
    result
}

pub(crate) async fn execute<T>(permit: OwnedSemaphorePermit, f: impl Future<Output = T>) -> T {
    WORKER.scope(RefCell::new(Some(permit)), f).await
}
