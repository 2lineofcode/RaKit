//! Bounded child process execution with cancellation and process-group cleanup.

pub(crate) use rakit_core::process_wait::collect_child;
pub use rakit_core::process_wait::{run_prepared, run_prepared_grouped};
