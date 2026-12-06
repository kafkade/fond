//! Ownership, threading, cancellation, and panic safety for one database
//! handle (N-08).
//!
//! - **One owner thread.** Each handle spawns a `fond-db` thread that opens the
//!   database, runs every operation, and closes it. Callers on any thread submit
//!   jobs and wait for the result, so SQLite is only ever touched by its owner.
//! - **Explicit close.** [`DbHandle::close`] cancels in-flight and queued work,
//!   interrupts a running statement, waits for the owner thread to finish, and
//!   drops the connection on that thread. Key material lives only inside
//!   SQLCipher's codec context, which SQLCipher wipes when the connection closes;
//!   fond never keeps the key after the open.
//! - **Cancellation.** Jobs see the handle's cancel flag through [`Ctx`]; long
//!   operations check it between steps, and SQLite's interrupt aborts the
//!   statement in progress. A cancelled job returns [`FondError::Cancelled`]
//!   and commits nothing.
//! - **No panics cross the FFI.** Each job runs under `catch_unwind`. A panic
//!   returns [`FondError::Internal`] and poisons the handle: later calls return
//!   [`FondError::Poisoned`] until the caller closes it and opens a new one.
//! - **No network on the owner thread.** Jobs touch only the database and the
//!   local data directory. Network work (URL import, sync) must finish before
//!   submitting a job, so a slow network never holds the handle.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use fond_store::{FondDb, StoreError, Vault};
use rusqlite::InterruptHandle;

use crate::error::FondError;

/// A database a handle can own: the legacy index or the vault.
pub(crate) trait HandleDb: 'static {
    /// Interrupts the statement running on this database from another thread.
    fn interrupt_handle(&self) -> InterruptHandle;
}

impl HandleDb for FondDb {
    fn interrupt_handle(&self) -> InterruptHandle {
        self.conn().get_interrupt_handle()
    }
}

impl HandleDb for Vault {
    fn interrupt_handle(&self) -> InterruptHandle {
        Vault::interrupt_handle(self)
    }
}

type Job<T> = Box<dyn FnOnce(&T) + Send>;

const JOB_QUEUED: u8 = 0;
const JOB_STARTED: u8 = 1;
const JOB_ABANDONED: u8 = 2;
/// How often a waiting caller checks whether the handle was invalidated.
const ABANDON_POLL: Duration = Duration::from_millis(20);

/// What a job sees: the database and the handle's cancel flag.
pub(crate) struct Ctx<'a, T> {
    pub db: &'a T,
    cancel: &'a AtomicBool,
}

impl<T> Ctx<'_, T> {
    /// Whether the handle is closing; long operations stop and return
    /// [`FondError::Cancelled`].
    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }
}

struct Worker<T> {
    jobs: mpsc::Sender<Job<T>>,
    thread: JoinHandle<()>,
    interrupt: InterruptHandle,
}

/// A database owned by a dedicated thread.
pub(crate) struct DbHandle<T: HandleDb> {
    worker: Mutex<Option<Worker<T>>>,
    cancel: Arc<AtomicBool>,
    poisoned: Arc<AtomicBool>,
}

impl<T: HandleDb> DbHandle<T> {
    /// Spawn the owner thread and open the database on it with `open`.
    pub fn open<F>(open: F) -> Result<Self, FondError>
    where
        F: FnOnce() -> Result<T, StoreError> + Send + 'static,
    {
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<InterruptHandle, FondError>>(1);
        let (jobs_tx, jobs_rx) = mpsc::channel::<Job<T>>();

        let thread = thread::Builder::new()
            .name("fond-db".into())
            .spawn(move || {
                let db = match catch_unwind(AssertUnwindSafe(open)) {
                    Ok(Ok(db)) => db,
                    Ok(Err(e)) => {
                        let _ = ready_tx.send(Err(e.into()));
                        return;
                    }
                    Err(_) => {
                        let _ = ready_tx.send(Err(FondError::Internal {
                            message: "opening the database panicked".into(),
                        }));
                        return;
                    }
                };
                if ready_tx.send(Ok(db.interrupt_handle())).is_err() {
                    return;
                }
                // Runs until every sender is gone (close or drop); the
                // connection is dropped here, on its owner thread.
                for job in jobs_rx {
                    job(&db);
                }
            })
            .map_err(|e| FondError::Internal {
                message: format!("failed to start the database thread: {e}"),
            })?;

        let interrupt = match ready_rx.recv() {
            Ok(Ok(interrupt)) => interrupt,
            Ok(Err(e)) => {
                let _ = thread.join();
                return Err(e);
            }
            Err(_) => {
                let _ = thread.join();
                return Err(FondError::Internal {
                    message: "the database thread exited during open".into(),
                });
            }
        };

        Ok(Self {
            worker: Mutex::new(Some(Worker {
                jobs: jobs_tx,
                thread,
                interrupt,
            })),
            cancel: Arc::new(AtomicBool::new(false)),
            poisoned: Arc::new(AtomicBool::new(false)),
        })
    }

    /// Run `f` on the owner thread and wait for its result.
    pub fn run<R, F>(&self, f: F) -> Result<R, FondError>
    where
        R: Send + 'static,
        F: FnOnce(&Ctx<'_, T>) -> Result<R, FondError> + Send + 'static,
    {
        if self.poisoned.load(Ordering::SeqCst) {
            return Err(FondError::Poisoned);
        }
        let (result_tx, result_rx) = mpsc::sync_channel::<Result<R, FondError>>(1);
        let cancel = Arc::clone(&self.cancel);
        let poisoned = Arc::clone(&self.poisoned);
        // Queued → started by the owner thread, or queued → abandoned by a
        // caller that stopped waiting after `invalidate`; never both.
        let state = Arc::new(AtomicU8::new(JOB_QUEUED));
        let job_state = Arc::clone(&state);
        let job: Job<T> = Box::new(move |db| {
            if job_state
                .compare_exchange(JOB_QUEUED, JOB_STARTED, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
            {
                return;
            }
            let result = if cancel.load(Ordering::SeqCst) {
                Err(FondError::Cancelled)
            } else if poisoned.load(Ordering::SeqCst) {
                // An earlier job panicked after this one was queued.
                Err(FondError::Poisoned)
            } else {
                let ctx = Ctx {
                    db,
                    cancel: &cancel,
                };
                match catch_unwind(AssertUnwindSafe(|| f(&ctx))) {
                    Ok(result) => result,
                    Err(_) => {
                        poisoned.store(true, Ordering::SeqCst);
                        // The panic payload is not returned: it could carry
                        // recipe content.
                        Err(FondError::Internal {
                            message: "an operation panicked; close and reopen the library".into(),
                        })
                    }
                }
            };
            // An error raised while closing (interrupted statement, cancelled
            // loop) is reported as a cancellation.
            let result = match result {
                Err(e)
                    if cancel.load(Ordering::SeqCst)
                        && !matches!(e, FondError::Internal { .. }) =>
                {
                    Err(FondError::Cancelled)
                }
                other => other,
            };
            let _ = result_tx.send(result);
        });

        {
            let worker = self.worker.lock().map_err(|_| FondError::Poisoned)?;
            let Some(worker) = worker.as_ref() else {
                return Err(FondError::Closed);
            };
            worker.jobs.send(job).map_err(|_| FondError::Closed)?;
        }
        loop {
            match result_rx.recv_timeout(ABANDON_POLL) {
                Ok(result) => return result,
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(FondError::Closed),
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    // After `invalidate`, a job still waiting behind a stalled
                    // one is given up at once (it will never run), so its
                    // caller, and any lock it holds, are released.
                    if self.cancel.load(Ordering::SeqCst)
                        && state
                            .compare_exchange(
                                JOB_QUEUED,
                                JOB_ABANDONED,
                                Ordering::SeqCst,
                                Ordering::SeqCst,
                            )
                            .is_ok()
                    {
                        return Err(FondError::Cancelled);
                    }
                }
            }
        }
    }

    /// Close the handle: cancel in-flight and queued work, wait for the owner
    /// thread to finish, and drop the connection. Idempotent.
    pub fn close(&self) {
        let worker = match self.worker.lock() {
            Ok(mut guard) => guard.take(),
            // Closing must still work if another thread panicked while holding
            // the lock.
            Err(poisoned) => poisoned.into_inner().take(),
        };
        let Some(Worker {
            jobs,
            thread,
            interrupt,
        }) = worker
        else {
            return;
        };

        self.cancel.store(true, Ordering::SeqCst);
        drop(jobs);
        // An interrupt is a no-op while no statement runs, so keep issuing it
        // until the owner thread has drained its queue and exited.
        while !thread.is_finished() {
            interrupt.interrupt();
            thread::sleep(Duration::from_millis(2));
        }
        let _ = thread.join();
    }

    /// Stop accepting work without waiting for the owner thread: queued and
    /// later jobs fail with `Cancelled`, and a running statement is
    /// interrupted. `close` then joins the thread.
    pub fn invalidate(&self) {
        self.cancel.store(true, Ordering::SeqCst);
        let worker = match self.worker.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        if let Some(w) = worker.as_ref() {
            w.interrupt.interrupt();
        }
    }

    /// Whether the handle is open (not yet closed).
    pub fn is_open(&self) -> bool {
        self.worker.lock().map(|w| w.is_some()).unwrap_or(false)
    }
}

impl<T: HandleDb> Drop for DbHandle<T> {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Barrier;
    use std::time::Instant;

    use super::*;

    fn open_memory() -> DbHandle<FondDb> {
        DbHandle::open(FondDb::open_memory).unwrap()
    }

    #[test]
    fn runs_jobs_on_one_owner_thread() {
        let handle = open_memory();
        let names: Vec<String> = (0..3)
            .map(|_| {
                handle
                    .run(|_| Ok(thread::current().name().unwrap_or_default().to_string()))
                    .unwrap()
            })
            .collect();
        assert_eq!(names, vec!["fond-db"; 3]);
    }

    #[test]
    fn close_interrupts_a_long_statement_and_later_calls_fail() {
        let handle = Arc::new(open_memory());
        let started = Arc::new(Barrier::new(2));

        let runner = {
            let handle = Arc::clone(&handle);
            let started = Arc::clone(&started);
            thread::spawn(move || {
                handle.run(move |ctx| {
                    started.wait();
                    // Never finishes on its own.
                    ctx.db
                        .conn()
                        .query_row(
                            "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c) \
                             SELECT count(*) FROM c",
                            [],
                            |r| r.get::<_, i64>(0),
                        )
                        .map_err(|e| FondError::Database {
                            message: e.to_string(),
                        })
                })
            })
        };

        started.wait();
        let t = Instant::now();
        handle.close();
        assert!(
            t.elapsed() < Duration::from_secs(5),
            "close must not wait for the query"
        );
        assert!(matches!(runner.join().unwrap(), Err(FondError::Cancelled)));
        assert!(!handle.is_open());
        assert!(matches!(handle.run(|_| Ok(())), Err(FondError::Closed)));
        handle.close();
    }

    #[test]
    fn close_cancels_a_loop_between_steps() {
        let handle = Arc::new(open_memory());
        let started = Arc::new(Barrier::new(2));
        let runner = {
            let handle = Arc::clone(&handle);
            let started = Arc::clone(&started);
            thread::spawn(move || {
                handle.run(move |ctx| {
                    started.wait();
                    while !ctx.is_cancelled() {
                        thread::sleep(Duration::from_millis(1));
                    }
                    Err::<(), _>(FondError::Cancelled)
                })
            })
        };
        started.wait();
        handle.close();
        assert!(matches!(runner.join().unwrap(), Err(FondError::Cancelled)));
    }

    #[test]
    fn queued_jobs_are_cancelled_not_run() {
        let handle = Arc::new(open_memory());
        let started = Arc::new(Barrier::new(2));
        let ran = Arc::new(AtomicBool::new(false));

        let blocker = {
            let handle = Arc::clone(&handle);
            let started = Arc::clone(&started);
            thread::spawn(move || {
                handle.run(move |ctx| {
                    started.wait();
                    while !ctx.is_cancelled() {
                        thread::sleep(Duration::from_millis(1));
                    }
                    Ok(())
                })
            })
        };
        started.wait();
        let queued = {
            let handle = Arc::clone(&handle);
            let ran = Arc::clone(&ran);
            thread::spawn(move || {
                handle.run(move |_| {
                    ran.store(true, Ordering::SeqCst);
                    Ok(())
                })
            })
        };
        thread::sleep(Duration::from_millis(20));
        handle.close();

        // The blocker finished successfully before seeing the flag is fine;
        // the queued job must not run.
        let _ = blocker.join().unwrap();
        let queued = queued.join().unwrap();
        assert!(matches!(
            queued,
            Err(FondError::Cancelled | FondError::Closed)
        ));
        assert!(!ran.load(Ordering::SeqCst));
    }

    #[test]
    fn invalidate_stops_work_without_waiting_and_close_still_joins() {
        let handle = Arc::new(open_memory());
        let started = Arc::new(Barrier::new(2));
        let runner = {
            let handle = Arc::clone(&handle);
            let started = Arc::clone(&started);
            thread::spawn(move || {
                handle.run(move |ctx| {
                    started.wait();
                    while !ctx.is_cancelled() {
                        thread::sleep(Duration::from_millis(1));
                    }
                    Err::<(), _>(FondError::Cancelled)
                })
            })
        };
        started.wait();
        handle.invalidate();
        assert!(matches!(runner.join().unwrap(), Err(FondError::Cancelled)));
        let ran = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&ran);
        assert!(matches!(
            handle.run(move |_| {
                flag.store(true, Ordering::SeqCst);
                Ok(())
            }),
            Err(FondError::Cancelled)
        ));
        assert!(!ran.load(Ordering::SeqCst));
        handle.close();
        assert!(!handle.is_open());
    }

    #[test]
    fn invalidate_releases_a_caller_queued_behind_a_stalled_job() {
        let handle = Arc::new(open_memory());
        let started = Arc::new(Barrier::new(2));
        let release = Arc::new(AtomicBool::new(false));
        let stalled = {
            let (handle, started, release) = (
                Arc::clone(&handle),
                Arc::clone(&started),
                Arc::clone(&release),
            );
            // Ignores cancellation, like a write stuck in a file provider.
            thread::spawn(move || {
                handle.run(move |_| {
                    started.wait();
                    while !release.load(Ordering::SeqCst) {
                        thread::sleep(Duration::from_millis(1));
                    }
                    Ok(())
                })
            })
        };
        started.wait();
        let ran = Arc::new(AtomicBool::new(false));
        let queued = {
            let (handle, ran) = (Arc::clone(&handle), Arc::clone(&ran));
            thread::spawn(move || {
                handle.run(move |_| {
                    ran.store(true, Ordering::SeqCst);
                    Ok(())
                })
            })
        };
        thread::sleep(Duration::from_millis(30));
        let at = Instant::now();
        handle.invalidate();
        assert!(matches!(queued.join().unwrap(), Err(FondError::Cancelled)));
        assert!(
            at.elapsed() < Duration::from_secs(1),
            "released without waiting"
        );
        release.store(true, Ordering::SeqCst);
        let _ = stalled.join().unwrap();
        handle.close();
        assert!(!ran.load(Ordering::SeqCst), "an abandoned job never runs");
    }

    #[test]
    fn a_panicking_job_returns_an_error_and_poisons_the_handle() {
        let handle = open_memory();
        let result: Result<(), _> = handle.run(|_| panic!("boom"));
        assert!(matches!(result, Err(FondError::Internal { .. })));
        assert!(matches!(handle.run(|_| Ok(())), Err(FondError::Poisoned)));
        handle.close();
        assert!(!handle.is_open());
    }

    #[test]
    fn jobs_queued_before_a_panic_do_not_run() {
        let handle = Arc::new(open_memory());
        let started = Arc::new(Barrier::new(2));
        let ran = Arc::new(AtomicBool::new(false));
        let panicker = {
            let handle = Arc::clone(&handle);
            let started = Arc::clone(&started);
            thread::spawn(move || {
                handle.run(move |_| -> Result<(), FondError> {
                    started.wait();
                    thread::sleep(Duration::from_millis(50));
                    panic!("boom")
                })
            })
        };
        started.wait();
        let queued = {
            let handle = Arc::clone(&handle);
            let ran = Arc::clone(&ran);
            thread::spawn(move || {
                handle.run(move |_| {
                    ran.store(true, Ordering::SeqCst);
                    Ok(())
                })
            })
        };
        assert!(matches!(
            panicker.join().unwrap(),
            Err(FondError::Internal { .. })
        ));
        assert!(matches!(queued.join().unwrap(), Err(FondError::Poisoned)));
        assert!(!ran.load(Ordering::SeqCst));
    }

    #[test]
    fn a_poisoned_lock_maps_to_an_error_and_close_still_works() {
        let handle = Arc::new(open_memory());
        let h = Arc::clone(&handle);
        let _ = thread::spawn(move || {
            let _guard = h.worker.lock().unwrap();
            panic!("poison the lock");
        })
        .join();
        assert!(matches!(handle.run(|_| Ok(())), Err(FondError::Poisoned)));
        handle.close();
        assert!(!handle.is_open());
    }

    #[test]
    fn open_errors_and_panics_are_returned() {
        let err = DbHandle::<FondDb>::open(|| Err(StoreError::WrongKey))
            .err()
            .unwrap();
        assert!(matches!(err, FondError::WrongKey));
        let err = DbHandle::<FondDb>::open(|| panic!("boom")).err().unwrap();
        assert!(matches!(err, FondError::Internal { .. }));
    }
}
