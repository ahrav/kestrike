//! The owner's control steps over a port whose egress count another thread reads, on the composed endpoint of `composed_tests`.
//!
//! The scripted read waits inside itself, as a read of a device does, until the case lets it end some turns later, so each case counts what the owner did meanwhile. Turns are 100 µs apart.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{JoinHandle, ThreadId};

use crate::native::EgressReader;
use crate::storage::Storage;
use crate::storage::owner_fixture::storage;
use crate::storage::test_platform::TestPlatform;

use super::composed_tests::{Composed, composed};
use super::fetch::Outcome;
use super::owner_tests::{collect, key, payload};
use super::pace::Shaper;

const TURN_US: u64 = 100;
/// Turns from one control step of a shaped owner to the next, beside the turns its answer takes.
const STEP: u64 = Shaper::CONTROL_US / TURN_US;
/// Turns a read holds its thread in these cases: 300 µs.
const READ: u64 = 3;

/// Which thread runs the reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reads {
    Apart,
    /// The planted defect: the owner's thread makes the read inside its ask.
    OnTheOwnersThread,
}

/// The composed endpoint with its port's reads on a thread that a case holds inside each of them.
struct Held<'s> {
    c: Composed<'s>,
    /// The count the device reports.
    count: Arc<AtomicU64>,
    /// Reads made on the owner's thread.
    here: Arc<AtomicU64>,
    /// Whether the owner left a mark for the reader that no read answered yet.
    marked: Rc<Cell<bool>>,
    marks: Option<mpsc::Sender<()>>,
    began: mpsc::Receiver<()>,
    end: mpsc::Sender<()>,
    ended: mpsc::Receiver<()>,
    thread: Option<JoinHandle<()>>,
    /// Turns left to the read under way.
    left: Option<u64>,
    /// Reads that ended.
    reads: u64,
}

impl<'s> Held<'s> {
    fn new(storage: &'s Storage<TestPlatform>, object: &[u8], reads: Reads) -> Self {
        let owners: ThreadId = std::thread::current().id();
        let (count, here) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)));
        let (begins, began) = mpsc::channel();
        let (end, ends) = mpsc::channel::<()>();
        let ends = Mutex::new((begins, ends));
        let (counted, blocked) = (Arc::clone(&count), Arc::clone(&here));
        let mut c = composed(storage, &[(key(1), 0, object)], |port| {
            port.egress = Some(Arc::new(move || {
                if std::thread::current().id() == owners {
                    // A wait here would hold the owner's turn for good, so the case counts the read and lets it pass.
                    blocked.fetch_add(1, Ordering::SeqCst);
                } else {
                    let (begins, ends) = &*ends.lock().unwrap();
                    begins.send(()).unwrap();
                    ends.recv().unwrap();
                }
                Some(counted.load(Ordering::SeqCst))
            }));
        });
        let marked = Rc::new(Cell::new(false));
        let inline = Rc::new(RefCell::new(None::<EgressReader>));
        let (mark, within) = (Rc::clone(&marked), Rc::clone(&inline));
        let reader = c.owner.transport_mut().read_apart(move || {
            match &*within.borrow() {
                Some(reader) => reader.answer(),
                None => mark.set(true),
            }
            true
        });
        let reader = reader.expect("the port reads a count");
        let (marks, taken) = mpsc::channel();
        let (answers, ended) = mpsc::channel();
        let thread = match reads {
            Reads::Apart => Some(std::thread::spawn(move || {
                while taken.recv().is_ok() {
                    reader.answer();
                    answers.send(()).unwrap();
                }
            })),
            Reads::OnTheOwnersThread => {
                *inline.borrow_mut() = Some(reader);
                None
            }
        };
        Self {
            c,
            count,
            here,
            marked,
            marks: Some(marks),
            began,
            end,
            ended,
            thread,
            left: None,
            reads: 0,
        }
    }

    /// One turn, with each read held for `held` turns behind the one that asked it, or with no ask answered where `held` is `None`.
    fn turn(&mut self, held: Option<u64>) {
        self.c.turn();
        if let Some(held) = held
            && self.marked.take()
        {
            self.marks.as_ref().unwrap().send(()).unwrap();
            self.began.recv().unwrap();
            self.left = Some(held);
        }
        match self.left {
            Some(0) => {
                self.end.send(()).unwrap();
                self.ended.recv().unwrap();
                (self.left, self.reads) = (None, self.reads + 1);
            }
            Some(turns) => self.left = Some(turns - 1),
            None => {}
        }
    }

    fn turns(&mut self, turns: u64, held: Option<u64>) {
        (0..turns).for_each(|_| self.turn(held));
    }

    fn rate(&self) -> u64 {
        self.c.owner.serve_report().shaped_bytes_per_s
    }

    /// Raises the device's count and runs turns until the owner's rate changes, at most two control steps.
    fn risen(&mut self) -> u64 {
        self.count.fetch_add(1, Ordering::SeqCst);
        let before = self.rate();
        for _ in 0..2 * STEP {
            self.turn(Some(READ));
            if self.rate() < before {
                break;
            }
        }
        self.rate()
    }

    /// Shapes the owner by one rise of the count inside its first second, and returns its rate: the floor, since these owners send little.
    fn shaped(&mut self) -> u64 {
        self.turns(2 * STEP, Some(READ));
        assert_eq!(
            self.rate(),
            Shaper::UNSHAPED,
            "premise: a held count shapes nothing"
        );
        let rate = self.risen();
        assert_eq!(rate, Shaper::FLOOR, "premise: the rise shapes the owner");
        rate
    }

    /// GETs the object whole through turns whose reads are held as `held` says.
    fn gets(&mut self, object: &[u8], held: Option<u64>) {
        let now_us = self.c.turn * TURN_US;
        let id = self.c.client.get(key(1), 0, 1 << 20, now_us, 400_000);
        let id = id.expect("the client's session admits the GET");
        let mut bytes = Vec::new();
        for _ in 0..4_000 {
            collect(&mut self.c.client, id, &mut bytes);
            if self.c.client.outcome(id).is_some() {
                break;
            }
            self.turn(held);
        }
        collect(&mut self.c.client, id, &mut bytes);
        assert_eq!(self.c.client.outcome(id), Some(Outcome::Complete));
        assert!(bytes == object, "the GET read back exact");
        assert!(self.c.client.retire(id), "a decided GET leaves its slot");
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        drop(self.marks.take());
        let _ = self.end.send(());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// What ten seconds of service showed.
#[derive(Debug)]
struct Service {
    /// Reads made on the owner's thread, and on the reader's.
    here: u64,
    apart: u64,
    rate: u64,
}

/// Ten seconds of service with a GET at each tenth of a second and a count that rises once in each.
fn ten_seconds(reads: Reads) -> Service {
    let storage = storage(8);
    let object = payload(40_000, 41);
    let mut held = Held::new(&storage, &object, reads);
    let begun = held.c.turn;
    while (held.c.turn - begun) * TURN_US < 10_000_000 {
        held.gets(&object, Some(READ));
        held.count.fetch_add(1, Ordering::SeqCst);
        while !(held.c.turn - begun).is_multiple_of(1_000) {
            held.turn(Some(READ));
        }
    }
    let seen = Service {
        here: held.here.load(Ordering::SeqCst),
        apart: held.reads,
        rate: held.rate(),
    };
    drop(held);
    seen
}

/// Over ten seconds of service with a rising count the owner's thread makes no read of the device's count, each of which holds the thread that makes it, while the owner is shaped and asks at each control step. Each read here outlasts three of the owner's turns, and every GET completes. The planted defect, a read inside the owner's ask, is counted at each step.
#[test]
fn an_owner_makes_no_read_of_the_device_s_count_on_its_own_thread() {
    let steps = 10_000_000 / Shaper::CONTROL_US;
    let seen = ten_seconds(Reads::Apart);
    assert_eq!(seen.here, 0, "{seen:?}");
    // A step comes READ turns and one behind its due time, 2 parts in 100 of its interval.
    assert!((steps * 95 / 100..=steps).contains(&seen.apart), "{seen:?}");
    assert!(
        seen.rate < Shaper::UNSHAPED,
        "premise: the owner is shaped: {seen:?}"
    );
    let planted = ten_seconds(Reads::OnTheOwnersThread);
    assert!(
        planted.here > steps * 95 / 100,
        "the planted read is seen: {planted:?}"
    );
}

/// An owner that served three seconds under a held count makes its first cut within two control steps, 40 ms, of the first rise. A shaper that spaced its steps further apart while the count holds would make it later, with the owner's datagrams queued or dropped meanwhile.
#[test]
fn the_first_cut_comes_within_two_steps_of_the_first_rise() {
    let storage = storage(8);
    let mut held = Held::new(&storage, &payload(4_096, 41), Reads::Apart);
    held.turns(3_000_000 / TURN_US, Some(READ));
    assert_eq!(held.rate(), Shaper::UNSHAPED);
    assert_eq!(held.risen(), Shaper::FLOOR);
}

/// One rise of the count cuts the rate once: the step of the rise acts on the count its own ask read, and the steps behind it find the count held. An owner whose step acted on the ask of the step before would leave the rise to a later step. The step behind the rise's raises the rate by a step of the line or more, since its interval is a control period or more, and to less than the rate the cut found, an eighth of that rate above the cut.
#[test]
fn a_step_acts_on_the_answer_of_its_own_ask() {
    let storage = storage(8);
    let mut held = Held::new(&storage, &payload(4_096, 41), Reads::Apart);
    held.shaped();
    // Two seconds of held counts raise the rate well above the floor, so an eighth shows whole.
    held.turns(100 * (STEP + READ + 1), Some(READ));
    let (raised, reads) = (held.rate(), held.reads);
    assert!(
        raised > Shaper::FLOOR + 90 * Shaper::STEP,
        "premise: {raised}"
    );
    // The count rises directly behind a step, so the next step's ask is the first to read it.
    while held.reads == reads {
        held.turn(Some(READ));
    }
    held.turn(Some(READ));
    let (before, reads) = (held.rate(), held.reads);
    held.count.fetch_add(1, Ordering::SeqCst);
    held.turns(STEP + READ + 1, Some(READ));
    let cut = before - before / 8;
    assert_eq!(
        (held.rate(), held.reads),
        (cut, reads + 1),
        "the rise's own step"
    );
    held.turns(STEP + READ + 1, Some(READ));
    assert!(
        (cut + Shaper::STEP..before).contains(&held.rate()),
        "the step behind it: {} above a cut to {cut} from {before}",
        held.rate()
    );
}

/// The reader's thread stands elsewhere, as inside a file system that hangs, and answers no ask. The owner serves on with its rate as it was. The answer that comes behind the stand is dropped, and the count of the next ask is compared with the one ahead of the stand only where less than a second lies between them: behind half a second its rise cuts the rate, and behind a second and a half it is a new baseline, from which the next rise cuts.
#[test]
fn a_count_that_a_standing_reader_holds_back_keeps_the_rate() {
    for (stand_us, cuts) in [(500_000, true), (1_500_000, false)] {
        let storage = storage(8);
        let object = payload(40_000, 41);
        let mut held = Held::new(&storage, &object, Reads::Apart);
        held.shaped();
        held.turns(20 * STEP, Some(READ));
        let rate = held.rate();
        assert!(rate > Shaper::FLOOR + 15 * Shaper::STEP, "premise: {rate}");
        held.gets(&object, None);
        let stood = held.c.turn;
        while (held.c.turn - stood) * TURN_US < stand_us {
            held.turn(None);
        }
        assert_eq!(
            held.rate(),
            rate,
            "{stand_us} us: the rate stands with no answer"
        );
        held.count.fetch_add(1, Ordering::SeqCst);
        let reads = held.reads;
        while held.reads < reads + 2 {
            held.turn(Some(READ));
            assert!(
                held.reads == reads + 2 || held.rate() == rate,
                "the late answer moves nothing"
            );
        }
        held.turn(Some(READ));
        let expected = if cuts { rate - rate / 8 } else { rate };
        assert_eq!(
            held.rate(),
            expected,
            "{stand_us} us: the first count behind the stand"
        );
        assert!(held.risen() < rate, "{stand_us} us: the next rise cuts");
    }
}

/// A recovery of the port stands between two counts: the count the restarted device reports is the first of its own, so a higher one cuts nothing and the next rise does.
#[test]
fn a_count_behind_a_recovery_is_compared_with_none_ahead_of_it() {
    let storage = storage(8);
    let mut held = Held::new(&storage, &payload(4_096, 41), Reads::Apart);
    held.shaped();
    held.turns(20 * STEP, Some(READ));
    // The recovery falls between two reads: a read under way would hold it until the case ended the read.
    while held.left.is_some() {
        held.turn(Some(READ));
    }
    let rate = held.rate();
    held.count.fetch_add(7, Ordering::SeqCst);
    held.c.port().reset = true;
    let (reads, resets) = (held.reads, held.c.owner.transport().report().recoveries);
    while held.reads == reads {
        held.turn(Some(READ));
    }
    held.turn(Some(READ));
    assert_eq!(held.c.owner.transport().report().recoveries, resets + 1);
    assert_eq!(held.rate(), rate, "the first count behind the recovery");
    assert!(
        held.risen() < rate,
        "a rise of the restarted device's own count"
    );
}
