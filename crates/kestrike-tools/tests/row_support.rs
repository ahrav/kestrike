//! Run independent test rows concurrently and return their results in input order.

#![cfg(target_os = "linux")]

use std::panic::resume_unwind;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

/// Bound concurrent child processes per table on wide hosts.
const WORKERS: usize = 8;

/// Judge each row once, using at most one worker per available processor and at most
/// [`WORKERS`] per table. Each row must own its scratch files and set its environment
/// and working directory on its children alone.
///
/// # Panics
///
/// Propagates worker creation failures and panics from `judge`.
pub(crate) fn each_row<T: Sync, A: Send>(rows: &[T], judge: impl Fn(&T) -> A + Sync) -> Vec<A> {
    let processors = thread::available_parallelism().map_or(1, usize::from);
    on_threads(processors.min(WORKERS), rows, judge)
}

/// Run independent rows with the caller's worker limit. A single row or a limit below
/// two runs on the calling thread. The row isolation rules of [`each_row`] apply.
///
/// # Panics
///
/// Propagates worker creation failures and panics from `judge`.
pub(crate) fn on_threads<T: Sync, A: Send>(
    limit: usize,
    rows: &[T],
    judge: impl Fn(&T) -> A + Sync,
) -> Vec<A> {
    let workers = limit.min(rows.len());
    if workers < 2 {
        return rows.iter().map(judge).collect();
    }
    let next = AtomicUsize::new(0);
    let work = || {
        let mut done = Vec::new();
        loop {
            // The counter assigns distinct indices. Joining publishes the results.
            let at = next.fetch_add(1, Ordering::Relaxed);
            let Some(row) = rows.get(at) else { return done };
            done.push((at, judge(row)));
        }
    };
    let mut slots: Vec<_> = rows.iter().map(|_| None).collect();
    thread::scope(|scope| {
        let handles: Vec<_> = (0..workers).map(|_| scope.spawn(work)).collect();
        for handle in handles {
            for (at, answer) in handle.join().unwrap_or_else(|panic| resume_unwind(panic)) {
                slots[at] = Some(answer);
            }
        }
    });
    slots
        .into_iter()
        .map(|slot| slot.expect("each row produced an answer"))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread;
    use std::time::{Duration, Instant};

    use super::{each_row, on_threads};

    #[test]
    fn each_row_is_judged_once_and_answers_in_the_table_s_order() {
        let rows: Vec<usize> = (0..100).collect();
        let tripled: Vec<usize> = rows.iter().map(|row| row * 3).collect();
        for threads in [0, 1, 3, 8] {
            let asked: Vec<AtomicUsize> = rows.iter().map(|_| AtomicUsize::new(0)).collect();
            let answers = on_threads(threads, &rows, |&row| {
                asked[row].fetch_add(1, Ordering::Relaxed);
                thread::yield_now();
                row * 3
            });
            assert_eq!(answers, tripled, "{threads} threads");
            let once = asked.iter().all(|asked| asked.load(Ordering::Relaxed) == 1);
            assert!(once, "{threads} threads: {asked:?}");
        }
        assert_eq!(on_threads(8, &[1, 2], |n| n * 3), [3, 6]);
        assert_eq!(each_row(&rows, |row| row * 3), tripled);
        assert!(each_row(&[], |row: &usize| *row).is_empty());
    }

    #[test]
    fn two_threads_run_two_rows_side_by_side() {
        let inside = AtomicUsize::new(0);
        let start = Instant::now();
        let met = on_threads(2, &[(), ()], |()| {
            inside.fetch_add(1, Ordering::SeqCst);
            while inside.load(Ordering::SeqCst) < 2 && start.elapsed() < Duration::from_secs(10) {
                thread::sleep(Duration::from_millis(1));
            }
            inside.load(Ordering::SeqCst)
        });
        assert_eq!(met, [2, 2]);
    }

    #[test]
    fn a_worker_panic_reaches_the_caller_and_the_other_worker_finishes() {
        let rows: Vec<usize> = (0..100).collect();
        let asked = AtomicUsize::new(0);
        let judged = catch_unwind(AssertUnwindSafe(|| {
            on_threads(2, &rows, |&row| {
                asked.fetch_add(1, Ordering::Relaxed);
                assert_ne!(row, 0, "the first row departs");
            })
        }));
        let panic = judged.expect_err("the row's panic reaches the caller");
        let message = panic.downcast_ref::<String>().expect("a message");
        assert!(message.contains("the first row departs"), "{message}");
        assert_eq!(asked.load(Ordering::Relaxed), rows.len());
    }
}
