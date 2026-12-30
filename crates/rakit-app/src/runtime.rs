//! One lazily initialized Tokio runtime for database, AI and update jobs.
use std::sync::OnceLock;
use tokio::runtime::Runtime;

pub(crate) fn get() -> Option<&'static Runtime> {
    static RUNTIME: OnceLock<Option<Runtime>> = OnceLock::new();
    RUNTIME
        .get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .enable_all()
                .build()
                .ok()
        })
        .as_ref()
}
