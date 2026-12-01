//! One long job on its own thread: progress, cancel, and a result the interface picks up.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

struct Shared<T> {
    progress: Mutex<(String, f32)>,
    result: Mutex<Option<Result<Arc<T>, String>>>,
    cancel: AtomicBool,
}

pub struct Task<T> {
    shared: Arc<Shared<T>>,
    reported: bool,
}

/// What a job sees.
pub struct Ctl<'a> {
    pub cancel: &'a AtomicBool,
    pub progress: &'a (dyn Fn(&str, f32) + Sync),
}

impl<T: Send + Sync + 'static> Task<T> {
    pub fn spawn(
        wake: impl Fn() + Send + Sync + 'static,
        work: impl FnOnce(&Ctl) -> Result<T, String> + Send + 'static,
    ) -> Self {
        let shared = Arc::new(Shared {
            progress: Mutex::new(("Starting".into(), 0.0)),
            result: Mutex::new(None),
            cancel: AtomicBool::new(false),
        });
        let s = shared.clone();
        std::thread::spawn(move || {
            topo_solver::optimize::lower_priority();
            let progress = |t: &str, f: f32| *s.progress.lock().unwrap() = (t.to_owned(), f);
            let end = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                work(&Ctl {
                    cancel: &s.cancel,
                    progress: &progress,
                })
            }))
            .unwrap_or_else(|_| Err("It stopped unexpectedly.".into()));
            *s.result.lock().unwrap() = Some(end.map(Arc::new));
            wake();
        });
        Self {
            shared,
            reported: false,
        }
    }

    pub fn running(&self) -> bool {
        self.shared.result.lock().unwrap().is_none()
    }
    pub fn progress(&self) -> (String, f32) {
        self.shared.progress.lock().unwrap().clone()
    }
    pub fn cancel(&self) {
        self.shared.cancel.store(true, Ordering::Relaxed);
    }
    pub fn result(&self) -> Option<Arc<T>> {
        self.shared
            .result
            .lock()
            .unwrap()
            .as_ref()?
            .as_ref()
            .ok()
            .cloned()
    }
    /// The end of the job, the first time it is asked for.
    pub fn news(&mut self) -> Option<Result<Arc<T>, String>> {
        if self.reported {
            return None;
        }
        let r = self.shared.result.lock().unwrap().clone();
        self.reported = r.is_some();
        r
    }
}

impl<T> Drop for Task<T> {
    fn drop(&mut self) {
        self.shared.cancel.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_once_and_survives_a_panic() {
        let mut t = Task::spawn(
            || {},
            |c| {
                (c.progress)("half", 0.5);
                Ok(7)
            },
        );
        while t.running() {
            std::thread::yield_now();
        }
        assert_eq!(*t.news().unwrap().unwrap(), 7);
        assert!(t.news().is_none() && *t.result().unwrap() == 7);
        let mut bad: Task<i32> = Task::spawn(|| {}, |_| panic!("on purpose"));
        while bad.running() {
            std::thread::yield_now();
        }
        assert!(bad.news().unwrap().is_err());
    }

    #[test]
    fn cancel_is_seen_by_the_job() {
        let t: Task<()> = Task::spawn(
            || {},
            |c| {
                while !c.cancel.load(Ordering::Relaxed) {
                    std::thread::yield_now();
                }
                Err("Cancelled.".into())
            },
        );
        t.cancel();
        while t.running() {
            std::thread::yield_now();
        }
        assert!(t.result().is_none());
    }
}
