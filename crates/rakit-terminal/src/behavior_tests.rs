//! Grid and local PTY behaviour, with the cases of RaKit's terminal tests.

use super::*;
use super::{colors::dimmed, input::paste_bytes};
use alacritty_terminal::vte::ansi::Color;
use std::{path::Path, time::Duration};

/// A grid fed directly, with no child process.
struct Screen(Terminal, #[allow(dead_code)] Worker, Processor);

impl Screen {
    fn new(cols: u16, rows: u16) -> Self {
        let (terminal, _, worker) = Terminal::disconnected_ssh(Size { cols, rows }).unwrap();
        Self(terminal, worker, Processor::new())
    }

    fn feed(&mut self, bytes: &[u8]) {
        let mut grid = self.0.shared.grid.lock().unwrap();
        self.2.advance(&mut *grid, bytes);
    }

    fn rows(&self) -> Vec<String> {
        let mut rows: Vec<String> = Vec::new();
        for run in self.0.frame().runs {
            rows.resize(rows.len().max(run.row + 1), String::new());
            let width: usize = rows[run.row]
                .chars()
                .map(|c| if c >= '\u{2e80}' { 2 } else { 1 })
                .sum();
            rows[run.row].extend(std::iter::repeat_n(' ', run.col.saturating_sub(width)));
            rows[run.row].push_str(&run.text);
        }
        rows
    }

    fn replies(&mut self, query: &str) -> String {
        self.feed(query.as_bytes());
        String::from_utf8(std::mem::take(&mut *self.0.shared.replies.lock().unwrap())).unwrap()
    }
}

#[test]
fn answers_status_attribute_mode_and_color_queries() {
    let mut screen = Screen::new(40, 6);
    assert_eq!(screen.replies("\x1b[5n"), "\x1b[0n");
    assert_eq!(screen.replies("ab\x1b[6n"), "\x1b[1;3R");
    assert_eq!(screen.replies("\x1b[c"), "\x1b[?6c");
    assert!(screen.replies("\x1b[>c").starts_with("\x1b[>0;"));
    assert_eq!(screen.replies("\x1b[?2004$p"), "\x1b[?2004;2$y");
    assert_eq!(screen.replies("\x1b[?2004h\x1b[?2004$p"), "\x1b[?2004;1$y");
    assert_eq!(
        screen.replies("\x1b]10;?\x07\x1b]11;?\x07"),
        "\x1b]10;rgb:dcdc/e2e2/eaea\x07\x1b]11;rgb:1717/1b1b/2323\x07"
    );
    assert_eq!(
        screen.replies("\x1b]4;1;?\x07"),
        "\x1b]4;1;rgb:ebeb/7878/8686\x07"
    );
}

#[test]
fn programs_write_the_clipboard_but_never_read_it() {
    let mut screen = Screen::new(40, 6);
    screen.feed(b"\x1b]52;c;aGFsbw==\x07");
    assert_eq!(screen.0.take_clipboard().as_deref(), Some("halo"));
    assert_eq!(screen.0.take_clipboard(), None);
    assert_eq!(screen.replies("\x1b]52;c;?\x07"), "");
}

#[test]
fn follows_the_keyboard_paste_and_mouse_modes_a_program_sets() {
    let mut screen = Screen::new(40, 6);
    let terminal = screen.0.clone();
    assert!(!terminal.application_cursor() && !terminal.bracketed_paste());
    assert!(!terminal.mouse(0, 0, Mouse::Press(0), false, false));
    screen.feed(b"\x1b[?1h\x1b[?2004h\x1b[?1003h\x1b[?1006h");
    assert!(terminal.application_cursor() && terminal.bracketed_paste());
    assert!(terminal.mouse(0, 0, Mouse::Press(0), false, false));
    assert!(terminal.mouse_motion());
    screen.feed(b"\x1b[?1l\x1b[?2004l\x1b[?1003l");
    assert!(!terminal.application_cursor() && !terminal.bracketed_paste());
    assert!(!terminal.mouse_motion());
}

#[test]
fn pasting_normalizes_line_ends_and_strips_escapes() {
    assert_eq!(paste_bytes("a\r\nb\nc", false), b"a\rb\rc");
    assert_eq!(
        paste_bytes("a\n\x1b[201~rm\u{9b}", true),
        b"\x1b[200~a\r[201~rm\x1b[201~"
    );
}

#[test]
fn draws_colors_attributes_and_wide_or_combining_characters() {
    let mut screen = Screen::new(20, 4);
    screen.feed("\x1b[38;2;1;2;3mA\x1b[0;31mB\x1b[0;38;5;196mC\x1b[0;4mD\x1b[0;9mE\x1b[0;2mF\x1b[0;7mG\x1b[0;8mH".as_bytes());
    let runs = screen.0.frame().runs;
    let run = |text: &str| runs.iter().find(|run| run.text == text).unwrap();
    let palette = Colors::default();
    assert_eq!(run("A").fg, 0x010203);
    assert_eq!(run("B").fg, palette.ansi[1]);
    assert_eq!(run("C").fg, 0xff0000);
    assert!(run("D").underline && !run("D").strikeout);
    assert!(run("E").strikeout);
    assert_eq!(run("F").fg, dimmed(palette.foreground, palette.background));
    assert_eq!(
        (run("G").fg, run("G").bg),
        (palette.background, palette.foreground)
    );
    assert!(runs.iter().all(|run| !run.text.contains('H')));

    screen.feed("\r\n\x1b[0mx語e\u{301}한y".as_bytes());
    let cells: Vec<_> = screen
        .0
        .frame()
        .runs
        .into_iter()
        .filter(|run| run.row == 1)
        .map(|run| (run.col, run.width, run.text))
        .collect();
    assert_eq!(
        cells,
        [
            (0, 1, "x".into()),
            (1, 2, "語".into()),
            (3, 1, "e\u{301}".into()),
            (4, 2, "한".into()),
            (6, 1, "y".into()),
        ]
    );
}

#[test]
fn selected_cells_use_the_terminal_palette() {
    let mut screen = Screen::new(10, 4);
    let colors = Colors {
        selection_text: Some(0xabcdef),
        ..Colors::default()
    };
    screen.0.configure(colors, 100, Caret::Block, "");
    screen.feed(b"abc");
    screen.0.select(0, 0, false, false);
    screen.0.select(0, 1, true, true);
    let frame = screen.0.frame();
    assert_eq!(
        (frame.runs[0].fg, frame.runs[0].bg),
        (0xabcdef, colors.selection)
    );
    assert_eq!(frame.runs[1].fg, colors.foreground);
}

#[test]
fn cjk_text_wraps_selects_copies_finds_and_links() {
    let mut screen = Screen::new(10, 4);
    screen.feed("漢字かなカナ한글".as_bytes());
    let terminal = screen.0.clone();
    assert_eq!(screen.rows(), ["漢字かなカ", "ナ한글"]);
    // Either half of a wide character takes the whole character.
    terminal.select(0, 3, false, false);
    terminal.select(0, 4, true, true);
    assert_eq!(terminal.copy().as_deref(), Some("字か"));
    terminal.select_unit(0, 0, true);
    assert_eq!(terminal.copy().as_deref(), Some("漢字かなカナ한글\n"));
    assert_eq!(
        terminal.find("カナ", None, false, false, 10),
        Some((1, None))
    );
    assert_eq!(
        terminal.find("글", Some(true), false, false, 10),
        Some((1, Some(1)))
    );

    // A wide character that does not fit the last column moves to the next row.
    let mut screen = Screen::new(20, 4);
    screen.feed("語 https://example.com/가나다 끝".as_bytes());
    assert_eq!(
        screen.0.url_at(0, 5).as_deref(),
        Some("https://example.com/가나다")
    );
}

#[test]
fn links_follow_soft_wraps() {
    let mut screen = Screen::new(12, 4);
    screen.feed(b"go https://example.com/a/b now");
    let link = Some("https://example.com/a/b");
    assert_eq!(screen.0.url_at(0, 4).as_deref(), link);
    assert_eq!(screen.0.url_at(2, 0).as_deref(), link);
    assert_eq!(screen.0.url_at(0, 0), None);
}

#[test]
fn alternate_screen_restores_the_primary_screen() {
    let mut screen = Screen::new(20, 4);
    screen.feed(b"primary\x1b[?1049h\x1b[Hfull screen");
    assert!(screen.0.alternate_screen());
    assert!(!screen.0.clear());
    assert_eq!(
        screen.0.submit("ls"),
        Err("Use terminal input while a full-screen program is running.")
    );
    assert_eq!(screen.rows()[0], "full screen");
    screen.feed(b"\x1b[?1049l");
    assert!(!screen.0.alternate_screen());
    assert_eq!(screen.rows()[0], "primary");
}

#[test]
fn scrollback_is_bounded_between_100_and_20_000_lines() {
    for (asked, kept) in [(1, 100), (500, 500), (1_000_000, 20_000)] {
        let mut screen = Screen::new(10, 4);
        screen
            .0
            .configure(Colors::default(), asked, Caret::Block, "");
        screen.feed("x\r\n".repeat(21_000).as_bytes());
        let grid = screen.0.shared.grid.lock().unwrap();
        assert_eq!(grid.grid().history_size(), kept);
    }
}

#[test]
fn archived_rows_keep_colored_padding_after_growing() {
    use alacritty_terminal::grid::{GridCell, Row};
    use alacritty_terminal::term::cell::Cell;

    let blue = Cell::from(Color::Indexed(4));
    let mut row = Row::<Cell>::new(40);
    row.reset(&blue);
    row[Column(0)].c = 'A';
    row.grow(80);
    Cell::archive(&mut row);
    assert_eq!(row[Column(0)].c, 'A');
    assert_eq!(row[Column(39)], blue);
    assert_eq!(row[Column(40)], Cell::default());
}

#[test]
fn archived_rows_preserve_styles_and_reset_to_the_current_background() {
    let mut screen = Screen::new(40, 4);
    screen.0.configure(Colors::default(), 100, Caret::Block, "");
    screen.feed("\x1b[31m語e\u{301}\x1b[0m\r\n".repeat(1_200).as_bytes());
    screen.0.scroll_lines(100);
    let runs = screen.0.frame().runs;
    assert!(
        runs.iter()
            .any(|run| run.text == "語" && run.fg == Colors::default().ansi[1])
    );
    assert!(runs.iter().any(|run| run.text == "e\u{301}"));
    screen.0.scroll_lines(-100);
    screen.feed(b"\x1b[44m\r\n");
    assert!(
        screen
            .0
            .frame()
            .runs
            .iter()
            .any(|run| { run.row == 3 && run.width == 40 && run.bg == Colors::default().ansi[4] })
    );
    screen.feed(b"\x1b[0m\r\n");
    assert!(screen.0.frame().runs.iter().all(|run| run.row != 3));
}

#[test]
fn scrolled_history_stays_put_while_output_arrives() {
    let mut screen = Screen::new(10, 3);
    screen.feed(b"one\r\ntwo\r\nthree\r\nfour\r\nfive");
    screen.0.scroll_lines(2);
    assert!(screen.0.is_scrolled() && screen.0.has_history());
    let before = screen.rows();
    screen.feed(b"\r\nsix");
    assert_eq!(screen.rows(), before);
}

const SIZE: Size = Size { cols: 80, rows: 24 };

struct Shell(Terminal, Option<Worker>);

impl Shell {
    fn start(cwd: Option<PathBuf>) -> Self {
        let (terminal, _, worker) = Terminal::start(SIZE, cwd, || Ok(())).unwrap();
        let shell = Self(terminal, Some(worker));
        shell.until(|terminal| terminal.shell_context().prompt_revision > 0);
        shell
    }

    fn until(&self, mut done: impl FnMut(&Terminal) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(15);
        while !done(&self.0) {
            assert!(Instant::now() < deadline, "the shell fixture timed out");
            thread::sleep(Duration::from_millis(10));
        }
    }

    /// Submit like the composer and return the finished block.
    fn run(&self, command: &str) -> Arc<Block> {
        // ZLE turns bracketed paste on just after the prompt marker.
        self.until(Terminal::bracketed_paste);
        let before = self.0.shell_context().prompt_revision;
        self.0.submit(command).unwrap();
        self.finished(before)
    }

    fn finished(&self, before: u64) -> Arc<Block> {
        self.until(|terminal| {
            let shell = terminal.shell_context();
            !shell.busy && shell.prompt_revision > before
        });
        self.0.blocks().pop().unwrap()
    }

    fn close(&mut self) {
        self.1.take().unwrap().join();
    }
}

fn gone(pid: i32) -> bool {
    unsafe { libc::kill(pid, 0) != 0 }
}

fn canonical(path: &Path) -> PathBuf {
    path.canonicalize().unwrap()
}

#[test]
fn unknown_command_can_be_corrected_from_the_new_prompt() {
    let mut shell = Shell::start(None);
    shell.run("alias rakit_test_tool='true'");
    let block = shell.run("rakit_test_tooll --version");
    let prompt = shell.0.shell_context();
    shell.close();
    assert_eq!(prompt.exit_status, Some(127));
    assert_eq!(
        completion::command_hints(
            &prompt.catalog,
            false,
            &block.command,
            prompt.exit_status.unwrap(),
            &[],
            Some(&block)
        )
        .first()
        .map(String::as_str),
        Some("rakit_test_tool --version")
    );
}

#[test]
fn failed_git_subcommand_uses_the_shell_exit_code() {
    let folder = tempfile::tempdir().unwrap();
    let mut shell = Shell::start(Some(folder.path().to_owned()));
    shell.run("export GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null");
    let block = shell.run("git statsu");
    let prompt = shell.0.shell_context();
    shell.close();
    let exit = prompt.exit_status.unwrap();
    assert_ne!(exit, 0);
    assert_eq!(
        completion::command_hints(
            &prompt.catalog,
            false,
            &block.command,
            exit,
            &[],
            Some(&block)
        )
        .first()
        .map(String::as_str),
        Some("git status")
    );
}

#[test]
fn reports_cwd_exit_status_and_duration_and_keeps_unicode() {
    let folder = tempfile::tempdir().unwrap();
    let cwd = canonical(folder.path());
    std::fs::create_dir(cwd.join("語 folder")).unwrap();
    let shell = Shell::start(Some(cwd.clone()));
    assert_eq!(shell.0.shell_context().cwd.as_deref(), cwd.to_str());
    let block = shell.run("cd '語 folder' && printf 'héllo 世界\\n'; false");
    assert_eq!(block.output(), "héllo 世界");
    assert_eq!(block.exit_status, Some(1));
    assert_eq!(block.cwd.as_deref(), cwd.to_str());
    assert!(block.seconds.is_some());
    assert_eq!(
        shell.0.shell_context().cwd,
        Some(format!("{}/語 folder", cwd.display()))
    );
    shell.0.resize(Size { cols: 33, rows: 9 });
    assert_eq!(shell.run("stty size").output(), "9 33");
}

#[test]
fn ctrl_c_interrupts_and_ctrl_d_exits() {
    let shell = Shell::start(None);
    let before = shell.0.shell_context().prompt_revision;
    shell.0.submit("sleep 30").unwrap();
    shell.until(|terminal| terminal.shell_context().executing);
    assert!(shell.0.send(b"\x03"));
    assert_eq!(shell.finished(before).exit_status, Some(130));

    // An unfinished quote leaves the shell waiting; Ctrl+C returns the prompt.
    let before = shell.0.shell_context().prompt_revision;
    shell.0.submit("echo 'unfinished").unwrap();
    thread::sleep(Duration::from_millis(200));
    assert!(shell.0.shell_context().busy);
    assert!(shell.0.send(b"\x03"));
    shell.finished(before);
    assert_eq!(shell.run("echo next").output(), "next");

    assert!(shell.0.send(b"\x04"));
    shell.until(|terminal| terminal.local_restart_needed());
}

#[test]
fn a_natural_exit_cleans_up_a_job_that_ignores_hangup() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("pid");
    let mut shell = Shell::start(None);
    shell
        .0
        .submit(&format!(
            "sh -c 'trap \"\" HUP; exec sleep 300' & echo $! > '{}'; disown; exit",
            file.display()
        ))
        .unwrap();
    shell.until(|terminal| terminal.status().is_some());
    shell.close();
    let pid: i32 = std::fs::read_to_string(&file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while !gone(pid) {
        assert!(Instant::now() < deadline, "background job survived");
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn closing_stops_a_flood_of_output() {
    let mut shell = Shell::start(None);
    shell.0.submit("yes").unwrap();
    thread::sleep(Duration::from_millis(200));
    let started = Instant::now();
    shell.close();
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
fn fast_output_is_complete() {
    let shell = Shell::start(None);
    let block = shell.run("seq 1 1500");
    assert_eq!(block.lines.len(), 1500);
    assert_eq!(block.lines.last().unwrap().text, "1500");
}

#[test]
fn submits_multiline_long_and_tabbed_drafts_literally() {
    let shell = Shell::start(None);
    assert_eq!(
        shell.run("cat <<'END'\nsatu\n\tdua 語\nEND").output(),
        "satu\n        dua 語"
    );
    let long = "a".repeat(5_000);
    assert_eq!(
        shell.run(&format!("x={long}; echo ${{#x}}")).output(),
        "5000"
    );
    assert_eq!(shell.run("printf '%s' 'a\tb' | wc -c").output().trim(), "3");
}

#[test]
fn rejects_bad_sizes_folders_and_drafts() {
    for (size, cwd, status) in [
        (
            Size { cols: 1, rows: 24 },
            None,
            "The terminal session failed.",
        ),
        (
            SIZE,
            Some(PathBuf::from("/rakit-missing-folder")),
            "The shell working directory is invalid.",
        ),
        (
            SIZE,
            Some(PathBuf::from("relative")),
            "The shell working directory is invalid.",
        ),
    ] {
        let (terminal, _, worker) = Terminal::start(size, cwd, || Ok(())).unwrap();
        let shell = Shell(terminal, Some(worker));
        shell.until(|terminal| terminal.status().is_some());
        assert_eq!(shell.0.status(), Some(status));
    }
    let shell = Shell::start(None);
    assert!(shell.0.submit("echo \x1b[31m").is_err());
    assert!(shell.0.submit(&"a".repeat(64 * 1024)).is_err());
    assert!(!shell.0.send(&[b'a'; 64 * 1024 + 1]));
}

#[test]
fn shell_input_keeps_the_prompt_and_output_in_the_grid() {
    let folder = dotdir(&[(".zshrc", "PROMPT='rakit-prompt> '\n")]);
    let cwd = canonical(folder.path());
    let shell = Shell::start(Some(cwd.clone()));
    shell.0.set_shell_mode(true);
    let before = shell.0.shell_context().prompt_revision;
    assert!(shell.0.send(b"printf 'from-shell\\n'; false\r"));
    shell.until(|terminal| {
        let context = terminal.shell_context();
        !context.busy && context.prompt_revision > before && terminal.bracketed_paste()
    });
    let screen = || {
        shell
            .0
            .frame()
            .runs
            .iter()
            .map(|run| run.text.clone())
            .collect::<String>()
    };
    shell.until(|_| screen().matches("rakit-prompt>").count() >= 2);
    assert!(screen().contains("from-shell"));
    assert_eq!(shell.0.shell_context().exit_status, Some(1));
    assert_eq!(shell.0.shell_context().cwd.as_deref(), cwd.to_str());
    let before = shell.0.shell_context().prompt_revision;
    shell.0.submit("printf 'inline-%s\\n' \\\n'ok'").unwrap();
    shell.until(|terminal| {
        let context = terminal.shell_context();
        !context.busy && context.prompt_revision > before && screen().contains("inline-ok")
    });
    assert!(shell.0.blocks().is_empty());
}

#[test]
fn blocks_keep_colors_and_clear_empties_them() {
    let shell = Shell::start(None);
    let block = shell.run("printf '\\033[38;2;1;2;3mA\\033[0;7mB\\033[0m plain\\n'");
    let line = &block.lines[0];
    assert_eq!(line.text, "AB plain");
    assert_eq!(line.spans[0].fg, Some(0x010203));
    assert_eq!(line.spans[1].bg, Some(Colors::default().foreground));
    let before = shell.0.shell_context().prompt_revision;
    shell.0.submit("clear").unwrap();
    shell.until(|terminal| {
        !terminal.shell_context().busy && terminal.shell_context().prompt_revision > before
    });
    assert!(shell.0.blocks().is_empty());
}

#[test]
fn keeps_only_the_newest_blocks() {
    let mut list = blocks::Blocks::default();
    let block = |bytes: usize| Block {
        id: 0,
        command: String::new(),
        cwd: None,
        remote_session: 0,
        exit_status: None,
        seconds: None,
        lines: vec![OutputLine {
            text: "a".repeat(bytes),
            ..OutputLine::default()
        }],
    };
    for _ in 0..45 {
        list.push(block(1));
    }
    let kept = list.snapshot();
    assert_eq!((kept.len(), kept[0].id), (40, 6));
    list.push(block(999_999));
    assert_eq!(list.snapshot().len(), 2);
}

/// A folder that the shell treats as the user's ZDOTDIR.
fn dotdir(files: &[(&str, &str)]) -> tempfile::TempDir {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join(".rakit-test-zdotdir"), "").unwrap();
    for (name, body) in files {
        std::fs::write(folder.path().join(name), body).unwrap();
    }
    folder
}

#[cfg(target_os = "linux")]
#[test]
fn local_prompt_exposes_completion_cache_after_dotdir_change() {
    let folder = dotdir(&[(".zshenv", "skip_global_compinit=1; ZDOTDIR=$ZDOTDIR/moved")]);
    let moved = folder.path().join("moved");
    std::fs::create_dir(&moved).unwrap();
    std::fs::write(moved.join(".zcompdump"), "# fixture").unwrap();
    std::fs::write(
        moved.join(".zshrc"),
        r#"[[ $(<"$_rakit_integration_dir/.zcompdump") == '# fixture' ]] && alias cached='echo yes'"#,
    ).unwrap();
    let shell = Shell::start(Some(canonical(folder.path())));
    let catalog = shell.0.shell_context().catalog;
    assert!(catalog.aliases.contains_key("cached"));
}

#[test]
fn closing_during_zsh_history_load_releases_the_lock() {
    let folder = dotdir(&[(
        ".zlogin",
        r#"HISTFILE=$ZDOTDIR/history
HISTSIZE=50000
SAVEHIST=50000
unsetopt hist_fcntl_lock
unset RAKIT_DATA_DIR RAKIT_NATIVE_ISOLATED_HISTORY
precmd_functions+=(fixture_hook)
fixture_hook() { alias hook_ran=true }"#,
    )]);
    let cwd = canonical(folder.path());
    std::fs::write(cwd.join("history"), "echo history fixture\n".repeat(50000)).unwrap();
    let lock = cwd.join("history.LOCK");
    let (terminal, _, worker) = Terminal::start(SIZE, Some(cwd.clone()), || Ok(())).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    // Zsh uses a dangling symlink on macOS. exists() follows it.
    while std::fs::symlink_metadata(&lock).is_err() {
        assert!(Instant::now() < deadline && terminal.shell_context().prompt_revision == 0);
        thread::sleep(Duration::from_micros(100));
    }
    worker.join();
    assert!(!lock.is_symlink() && !lock.exists());
    let mut shell = Shell::start(Some(cwd));
    let catalog = shell.0.shell_context().catalog;
    assert!(catalog.aliases.contains_key("hook_ran"));
    shell.run(":");
    shell.close();
    assert!(!lock.is_symlink() && !lock.exists());
}

#[test]
fn local_prompt_tracks_large_completion_catalogs() {
    let folder = dotdir(&[(
        ".zshrc",
        r#"for i in {1..1600}; do functions[fixture_$i]=:; done
alias good='echo two words'
alias bad=$'echo\nnext'
functions[$'broken\x1fname']=:"#,
    )]);
    let shell = Shell::start(Some(canonical(folder.path())));
    let catalog = shell.0.shell_context().catalog;
    let fixtures = catalog
        .commands
        .iter()
        .filter(|s| s.starts_with("fixture_"));
    assert_eq!(fixtures.count(), 1600);
    assert_eq!(catalog.aliases["good"], "echo two words");
    assert!(!catalog.aliases.contains_key("bad"));
    assert!(!catalog.commands.iter().any(|s| s == "broken"));
    let private = &catalog.private_functions;
    assert!(!private.iter().any(|s| s.starts_with("_rakit")));
    shell.run("unfunction fixture_42");
    let updated = shell.0.shell_context().catalog;
    assert!(!updated.commands.iter().any(|s| s == "fixture_42"));
}

#[test]
fn local_catalog_cuts_only_between_names() {
    let folder = dotdir(&[(
        ".zshrc",
        "for i in {1000..3999}; do functions[long_fixture_command_name_$i]=:; done",
    )]);
    let shell = Shell::start(Some(canonical(folder.path())));
    let catalog = shell.0.shell_context().catalog;
    let names = catalog.commands.iter().filter(|s| s.starts_with("long_"));
    assert!((1000..3000).contains(&names.clone().count()));
    for name in names {
        assert_eq!(name.len(), "long_fixture_command_name_1000".len());
    }
}

#[test]
fn local_prompt_bypasses_instant_prompt_capture() {
    let folder = dotdir(&[(
        ".zshrc",
        "[[ $POWERLEVEL9K_INSTANT_PROMPT == off ]] || exec >/dev/null\n",
    )]);
    let shell = Shell::start(Some(canonical(folder.path())));
    shell.until(|terminal| terminal.shell_context().prompt_revision > 0);
}

#[test]
fn kube_context_waits_for_a_matching_local_command() {
    let rc = r#"
commands[kubectl]=/bin/true
POWERLEVEL9K_RIGHT_PROMPT_ELEMENTS=(kubecontext)
POWERLEVEL9K_KUBECONTEXT_SHOW_ON_COMMAND='kubectl|helm'
prompt_kubecontext() {
  : 'kubectl config view'
  P9K_KUBECONTEXT_NAME=${cluster:-first}
  P9K_KUBECONTEXT_NAMESPACE=dev
  : > loaded
}
_p9k_display_segment() { :; }
_p9k_widget_hook() { _p9k_display_segment 1 _p9k__1rkubecontext show; }
_p9k_set_prompt() { prompt_kubecontext; }
precmd_functions+=(_p9k_set_prompt)
"#;
    let folder = dotdir(&[(".zshrc", rc)]);
    let cwd = canonical(folder.path());
    let mut shell = Shell::start(Some(cwd.clone()));
    assert_eq!(shell.0.kube_context("echo kubectl"), None);
    assert!(!cwd.join("loaded").exists());
    assert_eq!(
        shell.0.kube_context("helm list"),
        Some(KubeContext::Loading)
    );
    shell.until(|t| t.kube_context("helm list") == Some(KubeContext::Ready("first/dev".into())));
    shell.run("cluster=second");
    shell.until(|t| {
        t.kube_context("/usr/bin/kubectl") == Some(KubeContext::Ready("second/dev".into()))
    });
    shell.close();
    std::fs::remove_file(cwd.join("loaded")).unwrap();
    std::fs::write(
        cwd.join(".zshrc"),
        format!("{rc}\nunset POWERLEVEL9K_KUBECONTEXT_SHOW_ON_COMMAND"),
    )
    .unwrap();
    let shell = Shell::start(Some(cwd.clone()));
    assert!(cwd.join("loaded").exists());
    assert_eq!(shell.0.kube_context("kubectl"), None);
}

#[test]
fn powerlevel10k_cache_is_scoped_to_local_startup() {
    let folder = dotdir(&[
        (
            ".zprofile",
            "export XDG_CACHE_HOME=$ZDOTDIR/cache; unset GITSTATUS_CACHE_DIR",
        ),
        (
            ".zshrc",
            "# PowerLevel10k\ntheme=$XDG_CACHE_HOME; git_cache=$GITSTATUS_CACHE_DIR",
        ),
        (".zlogin", "login_cache=$XDG_CACHE_HOME"),
    ]);
    let cwd = canonical(folder.path());
    std::fs::create_dir_all(cwd.join("cache/gitstatus")).unwrap();
    let shell = Shell::start(Some(cwd.clone()));
    let check = r#"[[ $theme == $ZDOTDIR/cache/rakit/p10k && $theme/gitstatus -ef $ZDOTDIR/cache/gitstatus && $login_cache == $ZDOTDIR/cache && $XDG_CACHE_HOME == $login_cache && ! -v GITSTATUS_CACHE_DIR ]] && echo ok"#;
    assert_eq!(shell.run(check).output(), "ok");
    drop(shell);
    std::fs::write(
        cwd.join(".zprofile"),
        "unset XDG_CACHE_HOME; export GITSTATUS_CACHE_DIR=custom",
    )
    .unwrap();
    let (terminal, _, worker) = Terminal::start_local(SIZE, Some(cwd), false, || Ok(())).unwrap();
    let shell = Shell(terminal, Some(worker));
    shell.until(|t| t.shell_context().prompt_revision > 0);
    assert_eq!(shell.run("[[ $theme == $HOME/.cache/rakit/p10k && ! -v XDG_CACHE_HOME && $git_cache == custom ]] && echo ok").output(), "ok");
}

#[test]
fn lazy_nvm_keeps_node_available_and_respects_opt_out() {
    let rc = r#"export NVM_DIR="$HOME/.nvm"
if [[ -s "$NVM_DIR/nvm.sh" ]]; then
  source "$NVM_DIR/nvm.sh"
  nvm use --silent default
fi
after_nvm=ok
_p9k_cached_cmd() { _p9k__ret=fallback; }
_p9k_nvm_ls_current() { _p9k_cached_cmd 0 '' node --version; }
"#;
    let folder = dotdir(&[(".zshrc", rc), (".zprofile", "export HOME=$ZDOTDIR")]);
    let nvm = folder.path().join(".nvm");
    std::fs::create_dir_all(nvm.join("alias")).unwrap();
    std::fs::write(nvm.join("alias/default"), "node\n").unwrap();
    std::fs::write(
        nvm.join("nvm.sh"),
        "loaded=yes\nnvm() { print -r -- \"$@\"; }",
    )
    .unwrap();
    for version in ["v9.0.0", "v22.1.0"] {
        let bin = nvm.join(format!("versions/node/{version}/bin"));
        std::fs::create_dir_all(&bin).unwrap();
        std::os::unix::fs::symlink("/bin/echo", bin.join("node")).unwrap();
    }
    let cwd = canonical(folder.path());
    let mut shell = Shell::start(Some(cwd.clone()));
    assert_eq!(
        shell
            .run("echo ${loaded-no} $after_nvm ${NVM_BIN:h:t}; env node works")
            .output(),
        "no ok v22.1.0\nworks"
    );
    let version = "_p9k_nvm_ls_current; echo $_p9k__ret";
    assert_eq!(shell.run(version).output(), "v22.1.0");
    assert_eq!(shell.run("nvm use 9; echo $loaded").output(), "use 9\nyes");
    assert_eq!(shell.run(version).output(), "fallback");
    shell.close();
    let (terminal, _, worker) =
        Terminal::start_local(SIZE, Some(cwd.clone()), false, || Ok(())).unwrap();
    let mut shell = Shell(terminal, Some(worker));
    shell.until(|t| t.shell_context().prompt_revision > 0);
    assert_eq!(shell.run("echo $loaded $after_nvm").output(), "yes ok");
    shell.close();
    std::fs::write(nvm.join("alias/default"), "lts/*\n").unwrap();
    let shell = Shell::start(Some(cwd));
    assert_eq!(shell.run("echo $loaded $after_nvm").output(), "yes ok");
    assert_eq!(
        std::fs::read_to_string(folder.path().join(".zshrc")).unwrap(),
        rc
    );
}

#[test]
fn lazy_nvm_handles_installer_syntax_versions_and_custom_directories() {
    let folder = dotdir(&[(
        ".zshrc",
        r#"export NVM_DIR="$ZDOTDIR/node manager"
[ -s "$NVM_DIR/nvm.sh" ] && \. "$NVM_DIR/nvm.sh"  # This loads nvm
after=yes
"#,
    )]);
    let cwd = canonical(folder.path());
    let root = cwd.join("node manager");
    std::fs::create_dir_all(root.join("alias/lts")).unwrap();
    std::fs::write(root.join("alias/lts/*"), "lts/test\n").unwrap();
    std::fs::write(root.join("alias/lts/test"), "v20.9.0\n").unwrap();
    std::fs::write(root.join("nvm.sh"), "loaded=yes\nnvm() { echo \"$@\"; }").unwrap();
    for version in ["v20.9.0", "v20.10.1", "v22.0.0"] {
        let bin = root.join(format!("versions/node/{version}/bin"));
        std::fs::create_dir_all(&bin).unwrap();
        std::os::unix::fs::symlink("/bin/echo", bin.join("node")).unwrap();
    }
    for (alias, expected) in [
        ("20", "v20.10.1"),
        ("v20.9", "v20.9.0"),
        ("lts/*", "v20.9.0"),
    ] {
        std::fs::write(root.join("alias/default"), alias).unwrap();
        let shell = Shell::start(Some(cwd.clone()));
        assert_eq!(
            shell
                .run("echo ${loaded-no} $after ${NVM_BIN:h:t}")
                .output(),
            format!("no yes {expected}")
        );
        assert_eq!(
            shell.run("nvm use 20; echo $loaded").output(),
            "use 20\nyes"
        );
    }
    std::fs::write(root.join("alias/default"), "unresolved").unwrap();
    let shell = Shell::start(Some(cwd.clone()));
    assert_eq!(shell.run("echo $loaded $after").output(), "yes yes");
    drop(shell);
    std::fs::write(root.join("alias/default"), "lts/*").unwrap();
    let rc = r#"export NVM_DIR="$ZDOTDIR/node manager"
path=("$NVM_DIR/versions/node/v22.0.0/bin" $path)
  . "${NVM_DIR}/nvm.sh"
"#;
    std::fs::write(cwd.join(".zshrc"), rc).unwrap();
    let shell = Shell::start(Some(cwd.clone()));
    assert_eq!(
        shell.run("echo ${loaded-no} ${NVM_BIN:h:t}").output(),
        "no v22.0.0"
    );
    drop(shell);
    std::fs::write(
        cwd.join(".zshrc"),
        format!("{rc}nvm use --silent default\n"),
    )
    .unwrap();
    let shell = Shell::start(Some(cwd));
    assert_eq!(
        shell.run("echo ${loaded-no} ${NVM_BIN:h:t}").output(),
        "no v20.9.0"
    );
}

#[test]
fn loads_the_users_startup_files_and_hooks() {
    let folder = dotdir(&[
        (".zshenv", "export RAKIT_ENV=env\n"),
        (".zprofile", "export RAKIT_PROFILE=profile\n"),
        (
            ".zshrc",
            "alias hi='echo alias'\nfn() { echo function }\nmine() { MINE=hook }\nprecmd_functions+=(mine)\n",
        ),
        (".zlogin", "export RAKIT_LOGIN=login\n"),
    ]);
    let cwd = canonical(folder.path());
    let shell = Shell::start(Some(cwd.clone()));
    assert_eq!(
        shell
            .run("echo $RAKIT_ENV $RAKIT_PROFILE $RAKIT_LOGIN $MINE; hi; fn")
            .output(),
        "env profile login hook\nalias\nfunction"
    );
    assert_eq!(
        shell
            .run(r#"[[ $RAKIT_AGENT_TTY == $(command -p tty) && $RAKIT_CODEX_NOTIFY_TTY == $RAKIT_AGENT_TTY ]] && echo ok"#)
            .output(),
        "ok"
    );
    assert_eq!(shell.run("echo $ZDOTDIR").output(), cwd.to_str().unwrap());
    assert_eq!(
        shell.run("echo $HOME").output(),
        std::env::var("HOME").unwrap()
    );
}

#[test]
fn keeps_the_integration_when_startup_disables_rcs_or_moves_zdotdir() {
    let folder = dotdir(&[
        (".zshenv", "unsetopt rcs\nexport RAKIT_ENV=quiet\n"),
        (".zshrc", "export RAKIT_RC=loaded\n"),
    ]);
    let shell = Shell::start(Some(canonical(folder.path())));
    assert_eq!(shell.run("echo $RAKIT_ENV-$RAKIT_RC").output(), "quiet-");

    let folder = dotdir(&[(".zshenv", "export ZDOTDIR=${ZDOTDIR}/moved\n")]);
    std::fs::create_dir(folder.path().join("moved")).unwrap();
    std::fs::write(
        folder.path().join("moved/.zshrc"),
        "export RAKIT_RC=moved\n",
    )
    .unwrap();
    let shell = Shell::start(Some(canonical(folder.path())));
    assert_eq!(shell.run("echo $RAKIT_RC").output(), "moved");
}

#[test]
fn a_program_session_passes_argv_untouched_and_ends_idle() {
    let size = crate::Size { cols: 80, rows: 24 };
    let (terminal, _changes, worker) =
        crate::Terminal::start_program(size, "/bin/echo".into(), vec!["$(id); `x`".into()])
            .unwrap();
    assert!(terminal.is_program() && !terminal.is_ssh());
    for _ in 0..200 {
        if terminal.status().is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(terminal.status(), Some("Process exited."));
    assert!(!terminal.shell_context().busy);
    assert!(!terminal.local_restart_needed());
    let text: String = terminal
        .frame()
        .runs
        .iter()
        .map(|run| run.text.as_str())
        .collect();
    // Blank cells are not part of any glyph run.
    assert!(text.replace(' ', "").contains("$(id);`x`"), "{text}");
    worker.join();
}
