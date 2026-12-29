mod component_metrics;
mod dashboard;
mod monitor;
mod process_actions;
mod process_details;
mod smc;
mod traffic;

pub use dashboard::{Dashboard, Snapshot};
pub use monitor::{Process, Status};
pub use process_actions::{Action, stop_process};
pub use process_details::{Details, process_details, reveal_process};
pub mod layout;

fn run_command(
    executable: &str,
    args: &[String],
    cancelled: &std::sync::atomic::AtomicBool,
    timeout: std::time::Duration,
) -> Result<crate::process_wait::CommandOutput, String> {
    let mut command = std::process::Command::new(executable);
    command.args(args);
    crate::process_wait::run_prepared(command, cancelled, timeout)
}

pub fn icon_bytes(icon: &str) -> Option<Vec<u8>> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    STANDARD
        .decode(icon.strip_prefix("data:image/png;base64,")?)
        .ok()
}

pub mod menu_bar;

pub(crate) fn signal_identity(pid: i32) -> Option<String> {
    let start = monitor::process_start(pid)?;
    process_actions::detailed_process_info(pid)?
        .can_signal(pid)
        .then(|| format!("{pid}:{start}"))
}
