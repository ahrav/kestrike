//! Run-loop tests: signal delivery under a full queue, the end of the
//! thread that delivers a signal, batch bounds, the frame schedule for
//! input against snapshots, what a key copies beside a snapshot that no frame
//! has shown, paste sanitizing, and the ends of the threads that free replaced
//! snapshots.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread::ThreadId;

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use serde_json::json;

use super::*;
use crate::state::tests::{Monitor, parsed};

/// With the queue full, the listener returns at once so it can act on
/// a repeat signal, and the first signal still reaches the loop once
/// space frees up, so the session restores the terminal.
#[test]
fn a_signal_with_a_full_queue_returns_at_once_and_is_delivered_later() {
    let (tx, rx) = mpsc::sync_channel(1);
    tx.try_send(Msg::Terminate(0)).unwrap();
    let (done_tx, done_rx) = mpsc::channel();
    thread::spawn(move || {
        let mut signal = FirstSignal::default();
        let first = signal.on_signal(&tx, 15);
        let second = signal.on_signal(&tx, 15);
        done_tx.send((first, second)).unwrap();
        signal.join();
    });
    let (first, second) = done_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("on_signal returned within 2 s with the queue full");
    assert_eq!(first, None, "the first signal is queued, not an exit");
    assert_eq!(second, Some(128 + 15));
    assert!(matches!(rx.recv(), Ok(Msg::Terminate(0))));
    assert!(
        matches!(
            rx.recv_timeout(Duration::from_secs(2)),
            Ok(Msg::Terminate(15))
        ),
        "the first signal is delivered once the queue has space"
    );
}

/// The thread that delivers a first signal stays in its send while the
/// queue is full. The listener's end, when its signals close, returns
/// once that thread has ended, so it does not return while the queue is
/// still full: the thread's handle would otherwise drop unjoined, and
/// detach a thread that may be exiting.
#[test]
fn the_listener_s_end_returns_once_the_thread_that_delivers_its_first_signal_has_ended() {
    let (tx, rx) = mpsc::sync_channel(1);
    tx.try_send(Msg::Terminate(0)).unwrap();
    let (signal, signals) = mpsc::channel();
    let (done, listened) = mpsc::channel();
    thread::spawn(move || {
        let _ = done.send(FirstSignal::default().listen(signals, &tx));
    });
    signal.send(15).unwrap();
    drop(signal);
    let early = listened.recv_timeout(Duration::from_millis(300));
    let queued = rx.recv();
    let delivered = rx.recv_timeout(Duration::from_secs(2));
    let ended = early.or_else(|_| listened.recv_timeout(Duration::from_secs(5)));
    assert!(
        matches!(queued, Ok(Msg::Terminate(0))) && matches!(delivered, Ok(Msg::Terminate(15))),
        "premise: a thread delivers the first signal once the full queue has space"
    );
    assert_eq!(
        ended,
        Ok(None),
        "premise: the listener ends when its signals close"
    );
    assert!(
        early.is_err(),
        "the listener ended before the thread that delivers its first signal had ended"
    );
}

/// A second signal exits at once, since the loop that would free the
/// queue may never run again: the listener returns the exit's code while
/// the thread that delivers the first signal is still in its send.
#[test]
fn a_second_signal_ends_the_listener_while_the_first_still_waits_for_the_queue() {
    let (tx, rx) = mpsc::sync_channel(1);
    tx.try_send(Msg::Terminate(0)).unwrap();
    let (done, listened) = mpsc::channel();
    thread::spawn(move || {
        let mut first = FirstSignal::default();
        let _ = done.send(first.listen([15, 2], &tx));
        first.join();
    });
    let early = listened.recv_timeout(Duration::from_secs(2));
    let queued = rx.recv();
    let delivered = rx.recv_timeout(Duration::from_secs(2));
    let code = early.or_else(|_| listened.recv_timeout(Duration::from_secs(5)));
    assert!(
        matches!(queued, Ok(Msg::Terminate(0))) && matches!(delivered, Ok(Msg::Terminate(15))),
        "premise: a thread delivers the first signal once the full queue has space"
    );
    assert_eq!(
        code,
        Ok(Some(128 + 2)),
        "premise: the second signal ends the listener with its exit code"
    );
    assert!(
        early.is_ok(),
        "the listener waited for the delivery thread before a second signal's exit"
    );
}

/// A frame handles at most `CHANNEL_CAPACITY` messages; the rest stay
/// queued, so a producer that refills the channel while the loop drains
/// it cannot postpone the draw.
#[test]
fn a_batch_is_bounded_by_the_channel_capacity() {
    let (tx, rx) = mpsc::sync_channel(CHANNEL_CAPACITY);
    for _ in 0..CHANNEL_CAPACITY {
        tx.try_send(Msg::Terminate(0)).unwrap();
    }
    assert_eq!(batch(Msg::Terminate(0), &rx).count(), CHANNEL_CAPACITY);
    assert!(
        matches!(rx.try_recv(), Ok(Msg::Terminate(0))),
        "one message waits for the next frame"
    );
}

/// Input draws at once; a snapshot within `MIN_FRAME` of the last
/// frame waits for it; a quiet batch draws only when the age tick or a
/// deferred frame is due; nothing scheduled means no draw.
#[test]
fn input_draws_at_once_and_snapshots_wait_for_the_frame_budget() {
    let now = Instant::now();
    let last = now - Duration::from_millis(5);
    assert_eq!(schedule(true, true, None, last, now), Frame::Now);
    assert_eq!(
        schedule(true, false, None, last, now),
        Frame::At(last + MIN_FRAME)
    );
    let old = now - MIN_FRAME;
    assert_eq!(schedule(true, false, None, old, now), Frame::Now);
    let passed = Some(now - Duration::from_millis(1));
    assert_eq!(schedule(false, false, passed, last, now), Frame::Now);
    let later = now + Duration::from_secs(1);
    assert_eq!(
        schedule(false, false, Some(later), last, now),
        Frame::At(later)
    );
    assert_eq!(schedule(false, false, None, last, now), Frame::Idle);
}

/// A screen in memory. Each frame notes the job that the Jobs pane shows and
/// whether it names a pending refresh, and queues the next messages of `script`
/// for the loop, a fetch among them as one that returns then, for which the
/// poller first takes the request that waits for it; the frame behind the last of
/// them drops the sender, which ends the loop.
struct Scripted {
    terminal: Terminal<TestBackend>,
    script: VecDeque<Vec<Msg>>,
    tx: Option<SyncSender<Msg>>,
    requested: Receiver<Instant>,
    /// For each fetch, whether a request waited for it.
    taken: Vec<bool>,
    shown: String,
    pending: Vec<bool>,
    /// Each copied text behind the job that the last frame ahead of it showed.
    copied: Vec<(String, String)>,
}

/// Runs the loop over `app` and `script` until the script ends.
fn play(app: &mut App, script: Vec<Vec<Msg>>) -> Scripted {
    let (tx, rx) = mpsc::sync_channel(2 * CHANNEL_CAPACITY);
    let (refresh, requested) = mpsc::sync_channel(1);
    let mut screen = Scripted {
        terminal: Terminal::new(TestBackend::new(120, 40)).unwrap(),
        script: script.into(),
        tx: Some(tx),
        requested,
        taken: Vec::new(),
        shown: String::new(),
        pending: Vec::new(),
        copied: Vec::new(),
    };
    let ui = Ui {
        theme: Theme::resolve(ColorDepth::None, Glyphs::Unicode),
        keymap: Keymap::default_map(),
        panic_probe: false,
    };
    let ended = event_loop(&mut screen, app, &ui, &rx, &refresh);
    assert!(matches!(ended, Ok(None)), "the script ends the loop");
    screen
}

impl Screen for Scripted {
    fn draw(&mut self, render: impl FnOnce(&mut ratatui::Frame)) -> io::Result<()> {
        self.terminal.draw(render).unwrap();
        let cells = self.terminal.backend().buffer().content();
        let text: String = cells.iter().map(|cell| cell.symbol()).collect();
        let (_, job) = text.split_once("│job ").expect("the pane names its job");
        self.shown = job.split(' ').next().unwrap().to_owned();
        self.pending.push(text.contains("refresh pending"));
        match (self.script.pop_front(), &self.tx) {
            (Some(messages), Some(tx)) => {
                for mut message in messages {
                    if let Msg::Fetched(fetch) = &mut message {
                        self.taken.push(self.requested.try_recv().is_ok());
                        fetch.completed = Instant::now();
                    }
                    tx.try_send(message).expect("the queue has room");
                }
            }
            _ => self.tx = None,
        }
        Ok(())
    }

    fn copy(&mut self, text: &str) -> io::Result<()> {
        self.copied.push((self.shown.clone(), text.to_owned()));
        Ok(())
    }
}

/// `r` asks for a refresh, its fetch returns, and a second `r` stands behind it
/// in the same batch: that one is still owed a fetch, and the next one that
/// returns answers it. So it is where the second `r` comes while the returned
/// fetch is not yet handed over, since its snapshot is still derived. Rejects a
/// frame that takes the end of the fetch behind the second `r`, whose answer it
/// then is, a request that no fetch ends, a second request that stays on screen
/// and never reaches the poller, and a mark that counts from the first of the
/// two, which goes out while the second is owed.
#[test]
fn a_refresh_asked_behind_a_returned_fetch_waits_for_the_next_one() {
    for handed_over in [true, false] {
        let press = |c: char| Msg::Input(Event::Key(KeyEvent::from(KeyCode::Char(c))));
        let mut app = Monitor::new();
        let row = json!({"id": "q", "profile": "get", "campaign": "c", "run": 0, "variant": "v",
                         "state": "queued", "attempts_allowed": 1});
        let jobs = |observed_ms: u64| parsed(json!({"observed_ms": observed_ms, "jobs": [row]}));
        app.feed(jobs(10_000_000), Duration::ZERO);
        for c in ['4', 'f', 'f'] {
            let key = KeyEvent::from(KeyCode::Char(c));
            super::press(&mut app, &Keymap::default_map(), key);
        }
        let mut fetched = |observed_ms| {
            Msg::Fetched(Fetch::now(
                Ok(app.derive(jobs(observed_ms))),
                Duration::ZERO,
            ))
        };
        let mut between = vec![fetched(10_015_000), press('r')];
        if !handed_over {
            between.reverse();
        }
        let script = vec![vec![press('r')], between, vec![fetched(10_030_000)]];
        let played = play(&mut app, script);
        assert_eq!(played.pending, [false, true, true, false], "{handed_over}");
        assert_eq!(played.taken, [true, true], "{handed_over}");
    }
}

/// `settling` is the one job that is not settled, so Jobs lists it alone under
/// that filter. The next snapshot settles it and queues `queued`, and a `y` is
/// pressed while the frame still shows the former: in the batch that brings the
/// snapshot, in the one behind it, whose frame waits for its time, and behind
/// the `p` that ends a pause. Rejects a `y` that copies the job that took its
/// place and that no frame has shown, and one that stays with the old job once
/// a frame shows the new one.
#[test]
fn y_copies_the_job_that_the_last_frame_showed() {
    let press = |c: char| Msg::Input(Event::Key(KeyEvent::from(KeyCode::Char(c))));
    let row = |id: &str, state: &str| {
        json!({"id": id, "profile": "get", "campaign": "c", "run": 0, "variant": "v",
               "state": state, "attempts_allowed": 1})
    };
    let mut settled = row("settling", "settled");
    settled["result"] = json!({"attempt": 1, "class": "pass"});
    settled["attempts"] = json!([{"number": 1, "attempt": "settling-0001", "intent_ms": 1,
                                  "finished_ms": 2, "finished": {"class": "pass"}}]);
    let later = json!({"observed_ms": 10_015_000, "jobs": [settled, row("queued", "queued")]});
    let quiet = || (1..CHANNEL_CAPACITY).map(|_| Msg::Input(Event::FocusGained));
    for route in ["batch", "frame", "resume"] {
        let mut app = Monitor::new();
        app.feed(
            parsed(json!({"jobs": [row("settling", "queued")]})),
            Duration::ZERO,
        );
        let keymap = Keymap::default_map();
        for c in ['4', 'f', 'f'] {
            super::press(&mut app, &keymap, KeyEvent::from(KeyCode::Char(c)));
        }
        let fetched = Msg::Fetched(Fetch::now(
            Ok(app.derive(parsed(later.clone()))),
            Duration::ZERO,
        ));
        let script = match route {
            "batch" => vec![vec![fetched, press('y')], vec![press('y')]],
            "frame" => vec![
                std::iter::once(fetched)
                    .chain(quiet())
                    .chain([press('y')])
                    .collect(),
                vec![press('y')],
            ],
            _ => vec![
                vec![press('p')],
                vec![fetched],
                vec![press('y')],
                vec![press('p'), press('y')],
            ],
        };
        let screen = play(&mut app, script);
        assert_eq!(screen.copied.len(), 2, "{route}");
        for (shown, copied) in &screen.copied {
            assert_eq!(copied, shown, "{route}: {:?}", screen.copied);
        }
        assert_eq!(screen.copied[1].1, "queued", "{route}");
        assert!(
            route == "frame" || screen.copied[0].1 == "settling",
            "{route}"
        );
    }
}

#[test]
fn the_first_signal_is_queued_and_a_second_exits() {
    let (tx, rx) = mpsc::sync_channel(CHANNEL_CAPACITY);
    let mut first = FirstSignal::default();
    assert_eq!(first.on_signal(&tx, 15), None);
    assert!(matches!(rx.try_recv(), Ok(Msg::Terminate(15))));
    assert_eq!(first.on_signal(&tx, 2), Some(130));
}

#[test]
fn a_paste_drops_whole_escape_sequences_and_joins_lines() {
    assert_eq!(sanitize_paste("\x1b[31mfoo\x1b[0m bar"), "foo bar");
    assert_eq!(sanitize_paste("a\x1b]0;title\x07b"), "ab");
    assert_eq!(sanitize_paste("a\x1b]0;title\x1b\\b"), "ab");
    assert_eq!(sanitize_paste("x\x1b(By"), "xy");
    assert_eq!(sanitize_paste("x\x1b$(Cy"), "xy");
    assert_eq!(sanitize_paste("a\x1bPq#0;2;0;0;0~-\x1b\\b"), "ab");
    assert_eq!(sanitize_paste("a\x1b_Ga=T,f=100;AAAA\x1b\\b"), "ab");
    assert_eq!(sanitize_paste("a\x1bXsos\x1b\\b\x1b^pm\x1b\\c"), "abc");
    assert_eq!(sanitize_paste("one\ttwo\nthree\x07"), "one two three");
}

/// How long a freeing thread's thread-local destructor holds the thread
/// past its closure. A loop that did not wait for the thread's end reads
/// the count of ends well inside this span.
const HELD: Duration = Duration::from_millis(100);

/// How long a case waits for a value to drop on a freeing thread.
const DROPS: Duration = Duration::from_secs(5);

/// Counts its thread's end into a case's count, [`HELD`] after the
/// thread's closure returned.
struct Ending(Arc<AtomicUsize>);

impl Drop for Ending {
    fn drop(&mut self) {
        thread::sleep(HELD);
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

thread_local! {
    /// The destructor of a thread-local runs between a thread's closure
    /// and its end, where a join returns.
    static ENDING: RefCell<Option<Ending>> = const { RefCell::new(None) };
}

/// A value a case frees. Its drop puts an [`Ending`] on the thread that
/// drops it and reports that thread with the ends counted so far.
struct Replaced {
    ended: Arc<AtomicUsize>,
    dropped: mpsc::Sender<(ThreadId, usize)>,
}

impl Drop for Replaced {
    fn drop(&mut self) {
        ENDING.with(|ending| *ending.borrow_mut() = Some(Ending(Arc::clone(&self.ended))));
        let report = (thread::current().id(), self.ended.load(Ordering::SeqCst));
        let _ = self.dropped.send(report);
    }
}

/// The second of two frees starts its thread once the first free's
/// thread has ended, so the second value drops with one end counted. The
/// first thread's handle would otherwise drop unjoined, and detach a
/// thread that may be exiting.
#[test]
fn a_free_starts_its_thread_once_the_thread_of_the_free_before_it_has_ended() {
    let ended = Arc::new(AtomicUsize::new(0));
    let (dropped, drops) = mpsc::channel();
    let replaced = || Replaced {
        ended: Arc::clone(&ended),
        dropped: dropped.clone(),
    };
    let mut freeing = Freeing::default();
    freeing.free(replaced());
    freeing.free(replaced());
    let first = drops.recv_timeout(DROPS).expect("the first value drops");
    let second = drops.recv_timeout(DROPS).expect("the second value drops");
    let here = thread::current().id();
    assert!(
        first.0 != here && second.0 != here && first.0 != second.0,
        "premise: each free drops its value on a thread of its own"
    );
    assert_eq!(
        (first.1, second.1),
        (0, 1),
        "the second free started its thread before the first free's thread had ended"
    );
}

/// The loop's [`Freeing`] goes out of scope when the loop ends, and that
/// end returns once the thread of the last free has ended: the thread's
/// handle would otherwise drop unjoined there, and detach a thread that
/// may be exiting.
#[test]
fn the_loop_s_end_returns_once_the_thread_of_its_last_free_has_ended() {
    let ended = Arc::new(AtomicUsize::new(0));
    let (dropped, drops) = mpsc::channel();
    {
        let mut freeing = Freeing::default();
        freeing.free(Replaced {
            ended: Arc::clone(&ended),
            dropped,
        });
    }
    let ended = ended.load(Ordering::SeqCst);
    let (thread, _) = drops.recv_timeout(DROPS).expect("the value drops");
    assert!(
        thread != thread::current().id(),
        "premise: the free drops its value on a thread of its own"
    );
    assert_eq!(
        ended, 1,
        "the loop's end returned before the thread of its last free had ended"
    );
}

/// A snapshot's drop can take tens of milliseconds, which input does not
/// wait for: a free returns while the thread it started still drops the
/// value. The value here drops only when the test lets it, or ten seconds
/// on.
#[test]
fn a_free_returns_while_its_thread_still_drops_the_value() {
    struct Slow {
        release: Receiver<()>,
        dropped: mpsc::Sender<()>,
    }
    impl Drop for Slow {
        fn drop(&mut self) {
            let _ = self.release.recv_timeout(Duration::from_secs(10));
            let _ = self.dropped.send(());
        }
    }
    let (release, held) = mpsc::channel();
    let (dropped, drops) = mpsc::channel();
    let mut freeing = Freeing::default();
    freeing.free(Slow {
        release: held,
        dropped,
    });
    let waited = drops.try_recv().is_ok();
    let _ = release.send(());
    let dropped = waited || drops.recv_timeout(DROPS).is_ok();
    assert!(
        dropped,
        "premise: the value drops on the free's thread once released"
    );
    assert!(!waited, "the free waited for the thread it started");
}

/// The input reader's handle is kept: the thread that starts the reader
/// detaches no thread. The reader ends at once when its read fails, as
/// with no terminal, so a handle dropped at its start would detach a
/// thread that may be exiting.
#[test]
fn the_start_of_the_input_reader_detaches_no_thread() {
    let (tx, _rx) = mpsc::sync_channel(1);
    let before = kept_threads::detaches::detaches();
    spawn_input_reader(tx).unwrap();
    assert_eq!(kept_threads::detaches::detaches() - before, 0);
}
