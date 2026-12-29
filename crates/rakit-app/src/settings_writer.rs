//! One thread writes the settings files, in the order the changes were made.

use std::{
    collections::VecDeque,
    sync::{Condvar, LazyLock, Mutex},
};

/// Changes waiting behind the one being written.
const CAPACITY: usize = 64;

type Job = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct Queue {
    jobs: Mutex<VecDeque<(Option<&'static str>, Job)>>,
    wake: Condvar,
}

impl Queue {
    /// A keyed job replaces the queued one with the same key, so only the latest
    /// value of a preference is written. `limit` false always queues.
    fn push(&self, key: Option<&'static str>, limit: bool, job: Job) -> bool {
        let mut jobs = self.jobs.lock().unwrap();
        if key.is_some() {
            jobs.retain(|(queued, _)| *queued != key);
        }
        if limit && jobs.len() >= CAPACITY {
            return false;
        }
        jobs.push_back((key, job));
        drop(jobs);
        self.wake.notify_one();
        true
    }

    fn pop(&self) -> Job {
        let mut jobs = self.jobs.lock().unwrap();
        loop {
            if let Some((_, job)) = jobs.pop_front() {
                return job;
            }
            jobs = self.wake.wait(jobs).unwrap();
        }
    }
}

static QUEUE: LazyLock<Option<&'static Queue>> = LazyLock::new(|| {
    let queue: &'static Queue = Box::leak(Box::default());
    std::thread::Builder::new()
        .name("rakit-settings".into())
        .spawn(move || {
            loop {
                queue.pop()();
            }
        })
        .ok()
        .map(|_| queue)
});

fn queue<T: Send + 'static>(
    key: Option<&'static str>,
    limit: bool,
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<async_channel::Receiver<T>> {
    let (done, result) = async_channel::bounded(1);
    let job = Box::new(move || {
        let _ = done.try_send(work());
    });
    QUEUE.as_ref()?.push(key, limit, job).then_some(result)
}

/// Wait until the writes queued so far are done.
#[cfg(test)]
pub fn flush_blocking() {
    if let Some(done) = queue(None, false, || ()) {
        let _ = done.recv_blocking();
    }
}

/// Queue a write. The receiver gets its result, or closes if a newer write with
/// the same key replaced it. `None` when too many writes are waiting.
pub fn submit<T: Send + 'static>(
    key: Option<&'static str>,
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<async_channel::Receiver<T>> {
    queue(key, true, work)
}

/// Resolves once every write queued before this call is on disk. Quit awaits it.
pub fn flush() -> impl Future<Output = ()> + Send + 'static {
    let barrier = queue(None, false, || ());
    async move {
        if let Some(barrier) = barrier {
            let _ = barrier.recv().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, mpsc};

    #[test]
    fn queue_keeps_order_replaces_by_key_and_is_bounded() {
        let queue = Queue::default();
        let written = Arc::new(Mutex::new(Vec::new()));
        let push = |key, value: usize| {
            let written = written.clone();
            queue.push(
                key,
                true,
                Box::new(move || written.lock().unwrap().push(value)),
            )
        };
        assert!(push(Some("size"), 1));
        assert!(push(None, 2));
        assert!(push(Some("size"), 3));
        for value in 4..CAPACITY + 2 {
            assert!(push(None, value));
        }
        assert!(!push(None, 999));
        for _ in 0..CAPACITY {
            queue.pop()();
        }
        let expected: Vec<_> = (2..CAPACITY + 2).collect();
        assert_eq!(*written.lock().unwrap(), expected);
    }

    #[test]
    fn flush_waits_for_earlier_writes() {
        let (release, held) = mpsc::channel();
        let order = Arc::new(Mutex::new(Vec::new()));
        let first = order.clone();
        let _write = submit(None, move || {
            held.recv().unwrap();
            first.lock().unwrap().push("write");
        });
        let flushed = flush();
        release.send(()).unwrap();
        gpui::block_on(flushed);
        assert_eq!(*order.lock().unwrap(), ["write"]);
    }
}
