use alacritty_terminal::{
    event::VoidListener,
    grid::Dimensions,
    term::{Config, Term},
    vte::ansi::Processor,
};
use rakit_terminal::Size;

fn footprint() -> u64 {
    let mut usage: libc::rusage_info_v2 = unsafe { std::mem::zeroed() };
    let status = unsafe {
        libc::proc_pid_rusage(
            libc::getpid(),
            libc::RUSAGE_INFO_V2,
            (&raw mut usage).cast(),
        )
    };
    assert_eq!(status, 0, "proc_pid_rusage failed");
    usage.ri_phys_footprint
}

fn main() {
    let baseline = footprint();
    let grids: Vec<_> = (0..9)
        .map(|index| {
            let mut term = Term::new(
                Config {
                    scrolling_history: 20_000,
                    ..Config::default()
                },
                &Size {
                    cols: 120,
                    rows: 40,
                },
                VoidListener,
            );
            let mut parser: Processor = Processor::new();
            let text = match index % 3 {
                0 => "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz",
                1 => "\x1b[38;2;90;180;230mABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789\x1b[0m",
                _ => "語界 café → 終端 🌏",
            };
            for line in 0..20_040 {
                let row = format!("{line:06} {}\r\n", text.repeat(2));
                parser.advance(&mut term, row.as_bytes());
            }
            assert_eq!(term.columns(), 120);
            assert_eq!(term.history_size(), 20_000);
            term
        })
        .collect();
    std::hint::black_box(&grids);
    let total = footprint();
    let delta = total.saturating_sub(baseline);
    println!("baseline_bytes={baseline} total_bytes={total} grid_delta_bytes={delta}");
    assert!(delta <= 150_000_000);
}
