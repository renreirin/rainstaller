use std::{future::Future, sync::OnceLock};

use rainstaller_core::{CoreEngine, CoreEvent};

static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();

/// Shared multi-threaded Tokio runtime backing `rainstaller-core` operations from GPUI.
pub fn runtime() -> &'static tokio::runtime::Runtime {
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_name("rainstaller-tokio")
            .build()
            .expect("failed to build rainstaller tokio runtime")
    })
}

/// Spawn a future on the shared Tokio runtime and return a bounded-1 receiver for its result.
pub fn spawn_tokio<F, T>(fut: F) -> async_channel::Receiver<T>
where
    F: Future<Output = T> + Send + 'static,
    T: Send + 'static,
{
    let (tx, rx) = async_channel::bounded(1);
    runtime().spawn(async move {
        let res = fut.await;
        let _ = tx.send(res).await;
    });
    rx
}

/// Subscribe to `CoreEngine` broadcast events and forward them over an `async-channel` receiver.
pub fn bridge_core_events(engine: &CoreEngine) -> async_channel::Receiver<CoreEvent> {
    let mut core_rx = engine.subscribe_events();
    let (tx, rx) = async_channel::bounded(128);
    runtime().spawn(async move {
        loop {
            match core_rx.recv().await {
                Ok(ev) => {
                    if tx.send(ev).await.is_err() {
                        break;
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(label: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "rainstaller-ui-{label}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn spawn_tokio_returns_value_from_tokio_reactor() {
        let rx = spawn_tokio(async {
            tokio::task::yield_now().await;
            42usize
        });
        assert_eq!(rx.recv_blocking().expect("receive result"), 42);
    }

    #[test]
    fn bridge_core_events_handles_receiver_drop_cleanly() {
        let dir = unique_temp_dir("bridge");
        let engine = CoreEngine::with_base_dir(dir.clone()).expect("create core engine");
        let rx = bridge_core_events(&engine);
        drop(rx);
        drop(engine);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
