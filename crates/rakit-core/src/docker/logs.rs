//! Follows logs into a bounded buffer. Nothing is written to disk.

use super::{Docker, Error, Group, Result, spawn, valid_id};
use crate::process_wait::nonblocking;
use std::{
    collections::VecDeque,
    io::{self, Read},
    process::Child,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

pub const LINE_LIMIT: usize = 5000;
pub const BYTE_LIMIT: usize = 4 * 1024 * 1024;
const LINE_BYTES: usize = 8 * 1024;
/// Containers followed at once, such as the replicas of a service.
pub const SOURCE_LIMIT: usize = 8;
const IDLE: Duration = Duration::from_millis(30);
const BUSY: Duration = Duration::from_millis(5);

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// Increases by one per line, so a selection survives trimming.
    pub number: u64,
    pub source: usize,
    pub stderr: bool,
    pub time: String,
    pub text: String,
}

#[derive(Default)]
pub struct Buffer {
    pub lines: VecDeque<Arc<Line>>,
    bytes: usize,
    next: u64,
    pub dropped: u64,
    pub error: Option<Error>,
    pub ended: bool,
}

impl Buffer {
    pub fn push(&mut self, source: usize, stderr: bool, raw: &str) {
        let (time, text) = match raw.split_once(' ') {
            Some((time, text)) if super::parse::timestamp(time).is_some() => (time, text),
            _ => ("", raw),
        };
        let line = Line {
            number: self.next,
            source,
            stderr,
            time: time.into(),
            text: plain(text),
        };
        self.next += 1;
        self.bytes += line.time.len() + line.text.len();
        self.lines.push_back(Arc::new(line));
        while self.lines.len() > LINE_LIMIT || self.bytes > BYTE_LIMIT {
            let Some(old) = self.lines.pop_front() else {
                break;
            };
            self.bytes -= old.time.len() + old.text.len();
            self.dropped += 1;
        }
    }

    /// Changes with every new line and every clear.
    pub fn revision(&self) -> (u64, usize) {
        (self.next, self.lines.len())
    }

    pub fn clear(&mut self) {
        self.lines.clear();
        self.bytes = 0;
        self.dropped = 0;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Plain,
    Warning,
    Error,
}

/// How serious a line says it is, from a JSON or `level=` field or a capital
/// word near its start. Guessing more than that marks ordinary sentences.
pub fn level(text: &str) -> Level {
    let mut end = text.len().min(200);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let head = &text[..end];
    let field = ["\"level\":\"", "\"severity\":\"", "level="]
        .iter()
        .find_map(|key| head.split_once(key).map(|(_, rest)| rest));
    let named = |word: &str| match word.to_ascii_uppercase().as_str() {
        "ERROR" | "ERR" | "FATAL" | "PANIC" | "CRITICAL" => Some(Level::Error),
        "WARN" | "WARNING" => Some(Level::Warning),
        _ => None,
    };
    let word = |c: char| !c.is_ascii_alphabetic();
    match field {
        Some(value) => value.split(word).next().and_then(named),
        None => head
            .split(word)
            .filter(|w| !w.is_empty() && w.bytes().all(|b| b.is_ascii_uppercase()))
            .find_map(named),
    }
    .unwrap_or(Level::Plain)
}

/// Seconds since the epoch for a line's own timestamp.
pub fn seconds(time: &str) -> Option<i64> {
    super::parse::timestamp(time)
}

/// Drops escape sequences and control characters; tabs become spaces.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => match chars.next() {
                // CSI ends at a letter; OSC at BEL or ST.
                Some('[') => {
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    while let Some(c) = chars.next() {
                        if c == '\x07' || c == '\x1b' && chars.next_if_eq(&'\\').is_some() {
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\t' => out.push_str("    "),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// Splits a stream into lines, cutting one that grows too long.
#[derive(Default)]
struct Splitter {
    pending: Vec<u8>,
    skipping: bool,
}

impl Splitter {
    fn feed(&mut self, bytes: &[u8], line: &mut impl FnMut(&str)) {
        for &byte in bytes {
            if byte == b'\n' {
                if !std::mem::take(&mut self.skipping) {
                    self.flush(line);
                }
            } else if !self.skipping {
                self.pending.push(byte);
                if self.pending.len() >= LINE_BYTES {
                    self.flush(line);
                    self.skipping = true;
                }
            }
        }
    }

    fn flush(&mut self, line: &mut impl FnMut(&str)) {
        let text = String::from_utf8_lossy(&self.pending);
        line(text.trim_end_matches('\r'));
        self.pending.clear();
    }

    fn finish(&mut self, line: &mut impl FnMut(&str)) {
        if !self.pending.is_empty() && !self.skipping {
            self.flush(line);
        }
    }
}

struct Pipe {
    reader: Box<dyn Read>,
    splitter: Splitter,
    stderr: bool,
    open: bool,
}

impl Pipe {
    fn pair(child: &mut Child) -> Result<[Self; 2]> {
        let failed = || Error::Failed("Unable to read command output.".into());
        let out = child.stdout.take().ok_or_else(failed)?;
        let err = child.stderr.take().ok_or_else(failed)?;
        nonblocking(&out).map_err(|_| failed())?;
        nonblocking(&err).map_err(|_| failed())?;
        Ok([
            Self::new(Box::new(out), false),
            Self::new(Box::new(err), true),
        ])
    }

    fn new(reader: Box<dyn Read>, stderr: bool) -> Self {
        Self {
            reader,
            splitter: Splitter::default(),
            stderr,
            open: true,
        }
    }

    /// Reads at most a few chunks, so one noisy source cannot starve the rest.
    fn drain(&mut self, line: &mut impl FnMut(bool, &str)) -> bool {
        let mut buffer = [0; 8192];
        let mut read = false;
        let stderr = self.stderr;
        for _ in 0..16 {
            if !self.open {
                break;
            }
            match self.reader.read(&mut buffer) {
                Ok(0) => {
                    self.splitter.finish(&mut |text| line(stderr, text));
                    self.open = false;
                }
                Ok(count) => {
                    read = true;
                    self.splitter
                        .feed(&buffer[..count], &mut |text| line(stderr, text));
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(_) => self.open = false,
            }
        }
        read
    }
}

/// Reads a child to its end, returning its success and last error line.
pub(super) fn follow_child(
    child: &mut Child,
    cancelled: &AtomicBool,
    timeout: Duration,
    mut progress: impl FnMut(bool, &str),
) -> Result<(bool, String)> {
    let result = (|| {
        let mut pipes = Pipe::pair(child)?;
        let deadline = Instant::now() + timeout;
        let mut last_error = String::new();
        let mut exited = None;
        loop {
            if cancelled.load(Ordering::Acquire) {
                return Err(Error::Cancelled);
            }
            if Instant::now() >= deadline {
                return Err(Error::Timeout);
            }
            let mut read = false;
            for pipe in &mut pipes {
                read |= pipe.drain(&mut |stderr, text| {
                    let text = plain(text);
                    if stderr {
                        last_error.clone_from(&text);
                    }
                    progress(stderr, &text);
                });
            }
            if !read {
                // One more pass after the exit collects what it wrote last.
                if let Some(success) = exited {
                    return Ok((success, last_error));
                }
                exited = child
                    .try_wait()
                    .map_err(|_| Error::Failed("Command process failed.".into()))?
                    .map(|status| status.success());
                if exited.is_none() {
                    thread::sleep(IDLE);
                }
            }
        }
    })();
    let _ = child.kill();
    let _ = child.wait();
    result
}

/// The running `docker logs --follow` processes of one view. Dropping it stops them.
pub struct Stream {
    pub buffer: Arc<Mutex<Buffer>>,
    stop: Arc<AtomicBool>,
    /// One pending notification; many lines share it.
    pub changed: async_channel::Receiver<()>,
    /// Closes when the thread has reaped every child.
    pub finished: async_channel::Receiver<()>,
}

impl Stream {
    /// Follows the last `tail` lines of each container.
    pub fn start(docker: &Docker, ids: &[String], tail: usize) -> Result<Self> {
        if ids.is_empty() || ids.len() > SOURCE_LIMIT || !ids.iter().all(|id| valid_id(id)) {
            return Err(Error::Failed("Invalid log sources.".into()));
        }
        let tail = tail.min(LINE_LIMIT).to_string();
        let mut commands: Vec<_> = ids
            .iter()
            .map(|id| docker.command(&["logs", "--follow", "--timestamps", "--tail", &tail, id]))
            .collect();
        let buffer = Arc::new(Mutex::new(Buffer::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let (notify, changed) = async_channel::bounded(1);
        let (done, finished) = async_channel::bounded::<()>(1);
        let (shared, stopped) = (buffer.clone(), stop.clone());
        thread::Builder::new()
            .name("rakit-docker-logs".into())
            .spawn(move || {
                let _done = done;
                let result = follow(&mut commands, &shared, &stopped, &notify);
                let mut buffer = shared.lock().unwrap();
                buffer.ended = true;
                if let Err(error) = result {
                    buffer.error = Some(error);
                }
                drop(buffer);
                let _ = notify.try_send(());
            })
            .map_err(|_| Error::Failed("Unable to start the log reader.".into()))?;
        Ok(Self {
            buffer,
            stop,
            changed,
            finished,
        })
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Release);
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.stop();
    }
}

fn follow(
    commands: &mut [std::process::Command],
    buffer: &Mutex<Buffer>,
    stop: &AtomicBool,
    notify: &async_channel::Sender<()>,
) -> Result<()> {
    struct Source {
        child: Child,
        _group: Group,
        pipes: [Pipe; 2],
        last_error: String,
        exited: Option<bool>,
    }
    impl Drop for Source {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
    let mut sources = Vec::with_capacity(commands.len());
    for command in commands {
        let mut child = spawn(command)?;
        let group = Group(child.id() as i32);
        let pipes = Pipe::pair(&mut child)?;
        sources.push(Source {
            child,
            _group: group,
            pipes,
            last_error: String::new(),
            exited: None,
        });
    }
    while !stop.load(Ordering::Acquire) {
        let mut read = false;
        for (index, source) in sources.iter_mut().enumerate() {
            for pipe in &mut source.pipes {
                let mut lines = Vec::new();
                read |= pipe.drain(&mut |stderr, text| lines.push((stderr, text.to_owned())));
                if lines.is_empty() {
                    continue;
                }
                let mut buffer = buffer.lock().unwrap();
                for (stderr, text) in lines {
                    if stderr {
                        source.last_error.clone_from(&text);
                    }
                    buffer.push(index, stderr, &text);
                }
                drop(buffer);
                let _ = notify.try_send(());
            }
            if source.exited.is_none()
                && let Ok(Some(status)) = source.child.try_wait()
            {
                source.exited = Some(status.success());
            }
        }
        if !read {
            // A stopped container ends its stream; wait for the pipes to empty.
            if sources
                .iter()
                .all(|source| source.exited.is_some() && source.pipes.iter().all(|pipe| !pipe.open))
            {
                break;
            }
            thread::sleep(IDLE);
        } else {
            // A flood waits in its pipe instead of holding a whole core.
            thread::sleep(BUSY);
        }
    }
    if stop.load(Ordering::Acquire) {
        return Ok(());
    }
    match sources.iter().find(|source| source.exited == Some(false)) {
        Some(source) => Err(super::classify(source.last_error.as_bytes())),
        None => Ok(()),
    }
}
