//! What the model kernel compiles the list and the worker sets against in
//! place of the standard library: Loom's lock and atomics, and three
//! stand-ins of this module for what Loom 0.7.2 lacks.
//!
//! - [`thread::JoinHandle`] answers `is_finished` from a flag its thread
//!   sets once the thread's closure has returned, where the standard
//!   library reads the same moment from the thread's result. A join then
//!   waits for the thread's end, as the standard library's does.
//! - A handle that drops unjoined is counted in
//!   [`thread::dropped_unjoined`], where the standard library would detach
//!   the thread. The model reads the count; a drop is no error to Loom.
//! - [`mpsc`] is a queue under one lock with one condition: a receiver
//!   that waits wakes when its sender drops and then reads the channel
//!   closed. Loom's own channel leaves such a receiver blocked.
//!
//! The stand-ins keep the standard library's names and signatures for the
//! calls the crate makes, so the code under the model is the code that
//! ships, compiled with other imports.

pub(crate) use loom::sync::{Mutex, MutexGuard};

pub(crate) mod atomic {
    pub(crate) use loom::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
}

pub(crate) mod thread {
    use std::fmt;
    use std::io;
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize as Count;

    use loom::sync::atomic::{AtomicBool, Ordering};

    loom::lazy_static! {
        /// The handles dropped unjoined in the execution that runs. The
        /// count is no state of the code under the model, so it is a plain
        /// atomic and adds no step to an execution.
        static ref DROPPED: Count = Count::new(0);
    }

    /// The number of handles dropped unjoined so far in this execution.
    pub(crate) fn dropped_unjoined() -> usize {
        DROPPED.load(Ordering::SeqCst)
    }

    /// The handle of a thread that a [`Builder`] started. It is `pub` as
    /// the standard library's is, since the list's public methods name it.
    pub struct JoinHandle<T> {
        thread: Option<loom::thread::JoinHandle<T>>,
        /// Set by the thread once its closure has returned.
        finished: Arc<AtomicBool>,
    }

    impl<T> JoinHandle<T> {
        pub fn is_finished(&self) -> bool {
            self.finished.load(Ordering::Acquire)
        }

        pub fn join(mut self) -> std::thread::Result<T> {
            let thread = self.thread.take().expect("a handle is joined once");
            thread.join()
        }
    }

    impl<T> Drop for JoinHandle<T> {
        fn drop(&mut self) {
            if self.thread.is_some() {
                DROPPED.fetch_add(1, Ordering::SeqCst);
            }
        }
    }

    impl<T> fmt::Debug for JoinHandle<T> {
        fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.debug_struct("JoinHandle").finish_non_exhaustive()
        }
    }

    /// Starts threads as `std::thread::Builder` does. Loom names no
    /// thread, so the name is dropped.
    pub(crate) struct Builder;

    impl Builder {
        pub(crate) fn new() -> Self {
            Self
        }

        pub(crate) fn name(self, _name: String) -> Self {
            self
        }

        pub(crate) fn spawn<F, T>(self, run: F) -> io::Result<JoinHandle<T>>
        where
            F: FnOnce() -> T + Send + 'static,
            T: Send + 'static,
        {
            let finished = Arc::new(AtomicBool::new(false));
            let ends = Arc::clone(&finished);
            let thread = loom::thread::Builder::new().spawn(move || {
                let returned = run();
                ends.store(true, Ordering::Release);
                returned
            })?;
            Ok(JoinHandle {
                thread: Some(thread),
                finished,
            })
        }
    }
}

pub(crate) mod mpsc {
    use std::collections::VecDeque;
    use std::fmt;
    use std::sync::Arc;
    use std::sync::PoisonError;
    use std::sync::mpsc::{RecvError, SendError};

    use loom::sync::{Condvar, Mutex};

    struct Queue<T> {
        /// The values sent and not yet received, and whether the sender
        /// has dropped.
        state: Mutex<(VecDeque<T>, bool)>,
        changed: Condvar,
    }

    /// The sending half. The crate's code never clones one.
    pub(crate) struct Sender<T>(Arc<Queue<T>>);

    pub(crate) struct Receiver<T>(Arc<Queue<T>>);

    pub(crate) fn channel<T>() -> (Sender<T>, Receiver<T>) {
        let queue = Arc::new(Queue {
            state: Mutex::new((VecDeque::new(), false)),
            changed: Condvar::new(),
        });
        (Sender(Arc::clone(&queue)), Receiver(queue))
    }

    impl<T> Sender<T> {
        /// Queues `value`. The receiver of the crate's one channel lives
        /// as long as its worker's thread, so a send finds it.
        pub(crate) fn send(&self, value: T) -> Result<(), SendError<T>> {
            let mut state = self.0.state.lock().unwrap_or_else(PoisonError::into_inner);
            state.0.push_back(value);
            self.0.changed.notify_one();
            Ok(())
        }
    }

    impl<T> Drop for Sender<T> {
        fn drop(&mut self) {
            let mut state = self.0.state.lock().unwrap_or_else(PoisonError::into_inner);
            state.1 = true;
            self.0.changed.notify_one();
        }
    }

    impl<T> fmt::Debug for Sender<T> {
        fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.debug_struct("Sender").finish_non_exhaustive()
        }
    }

    impl<T> Receiver<T> {
        /// The next value, or an error once the sender has dropped and
        /// the queue is empty.
        pub(crate) fn recv(&self) -> Result<T, RecvError> {
            let mut state = self.0.state.lock().unwrap_or_else(PoisonError::into_inner);
            loop {
                if let Some(value) = state.0.pop_front() {
                    return Ok(value);
                }
                if state.1 {
                    return Err(RecvError);
                }
                state = self
                    .0
                    .changed
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
            }
        }
    }
}
