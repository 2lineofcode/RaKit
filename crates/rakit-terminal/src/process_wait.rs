//! Bounded child process execution with cancellation and process-group cleanup.

mod command;
pub(crate) use command::collect_child;
pub use command::{run_prepared, run_prepared_grouped};
