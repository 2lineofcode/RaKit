//! Bounded child process execution with cancellation and process-group cleanup.

mod command;
pub use command::{run_prepared, run_prepared_grouped};
