//! The first step of a takeover on a made mark: two simulated rigs over one medium, with the former's store copied between
//! two state directories while the former serves.
//!
//! The simulated device belongs to one thread, so the second host's whole tenure runs inside one turn of the former's
//! owner. The former serves up to that turn, stands still with its four writes out through the fence, and goes on behind
//! it. The device answers a medium command in every reservation state, so the refusal of the former's writes behind the
//! preempt is a scripted status.

use std::cell::RefCell;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::time::{Duration, Instant as Reading, SystemTime};

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::super::super::cell::boundary::{Excluded, INSTANCE, Record};
use super::super::super::cell::channel::{Call, Replied};
use super::super::super::cell::commands::{self, Seen, own_euid};
use super::super::super::cell::exercise::{Exercise, caused_end_record, opening};
use super::super::super::cell::ledger::Book;
use super::super::super::cell::measure::{Stopped, clock_us};
use super::super::super::cell::ops::{Op, Request};
use super::super::super::cell::owner::Opened;
use super::super::super::cell::rules::Event;
use super::super::super::cell::state;
use super::super::super::cell::tools::sha256_of;

use super::super::boundary::{Listening, marking, probing};
use super::super::commands::ended_clean;
use super::super::commands_tests::{SPAN, remote};
use super::super::crash::{checking, filled};
use super::super::crash_tests::{Cycle, Device, Hosting, fill, tagged, tenure_as, untouched};
use super::super::instants::{Given, WATCH, Watch, line};
use super::super::owner::{SERVICING, Tenured};
use super::super::owner_tests::{Doubled, shape};
use super::super::successor::{self, digests};
use super::super::successor_tests::{
    copied, laid, outcomes, played, successor_record, taking, words,
};
use super::commands::{late, overwrite, pending, readback, successor as shown};
use super::desk::{Shared, TURNS};
use super::disk_tests::{CONFLICT, OWN, own, roomy, unit};
use super::fence::{Fence, Kind};
use super::fence_tests::{Run, ran, standing, unequal, without};
use super::form::{EXTENTS, Form};
use super::records::Pending;
use super::store::{Closed, unchanged};
use super::verdict::Taking;
use crate::failover::fresh::tests::own as issued;
use crate::storage::device::sim::{Fault, SimControl};
use crate::storage::owner_fixture::TestPlatform;

/// Where the former publishes its store once more behind the line of `pending`, or that its device takes the commands of
/// the late record as it takes any other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Plant {
    Nothing,
    AheadOfTheCopy,
    BehindTheCopy,
    TheLateOnesLand,
}

/// The former's part of the step, in its order: it serves, its device keeps the disk's writes from landing, four of them
/// are out, the second host's tenure is over, and its device has refused the four.
const SERVES: u8 = 0;
const HOLDS: u8 = 1;
const OUT: u8 = 2;
const FENCED: u8 = 3;
const REFUSED: u8 = 4;

/// What the step left. `lines` are what `pending` printed on the former's host and `successor`, `overwrite` and
/// `readback` on the second, and `tried` is what `late` printed on the former's behind its tenure.
struct Step {
    hosts: [Cycle; 2],
    tenures: [Tenured; 2],
    lines: [Run; 4],
    tried: Run,
    named: [Vec<u8>; EXTENTS],
}

thread_local! {
    /// What [`running`] runs ahead of each reading, on the former's thread.
    static BACK: RefCell<Option<Box<dyn FnMut()>>> = const { RefCell::new(None) };
}

/// The clock of the former's disk. Nothing services the simulated device behind the driver's hand-back, so there each
/// reading of the clock runs it.
fn running() -> Option<u64> {
    if let Some(mut run) = BACK.take() {
        run();
        BACK.set(Some(run));
    }
    clock_us()
}

fn waits(until: impl Fn() -> bool) -> bool {
    let begun = Reading::now();
    while !until() && begun.elapsed() < SPAN {
        std::thread::sleep(Duration::from_millis(1));
    }
    until()
}

/// Waits until the store of `dir` reads alike over a tenth of a second: the captures that a fill left are then
/// published.
fn settled(dir: &Path) {
    let quiet = || {
        let before = digests(dir);
        std::thread::sleep(Duration::from_millis(100));
        before.is_ok() && before == digests(dir)
    };
    assert!(waits(quiet), "the former's store comes to rest");
}

/// The former acknowledges one more fill, whose capture its time ceiling turns into a write of the store, and the store
/// comes to rest again.
fn publishes(exercise: &Exercise) {
    let dir = exercise.base.state.as_path();
    let before = digests(dir).unwrap();
    let book = Book::open(dir, &exercise.header())
        .unwrap()
        .expect("the ledger");
    let (key, version) = filled(&book.0)[0];
    let class = exercise.loaded().unwrap().0.class(key);
    let request = Request {
        op: Op::Fill,
        key,
        version: version + 1,
        class,
    };
    let replied = remote(dir).unwrap().call(request).unwrap().replied;
    assert!(matches!(replied, Replied::Acked), "{replied:?}");
    let lands = || digests(dir).is_ok_and(|files| files != before);
    assert!(waits(lands), "the act's capture writes the store");
    settled(dir);
}

/// The former's hooks on this thread, which stand aside while the second host's tenure runs on it. Its drop puts them
/// back and lets the former go on, also behind an unwind: without its desk the former's worker would never end.
struct Aside<'a> {
    servicing: Option<Box<dyn FnMut()>>,
    watch: Option<Watch>,
    desk: Option<Shared>,
    at: &'a AtomicU8,
}

impl<'a> Aside<'a> {
    fn of(at: &'a AtomicU8) -> Self {
        Self {
            servicing: SERVICING.take(),
            watch: WATCH.take(),
            desk: TURNS.take(),
            at,
        }
    }
}

impl Drop for Aside<'_> {
    fn drop(&mut self) {
        SERVICING.set(self.servicing.take());
        WATCH.set(self.watch.take());
        TURNS.set(self.desk.take());
        self.at.store(FENCED, Ordering::Release);
    }
}

/// What a case asks of the second host's tenure behind its three commands, on the thread of those commands.
type Beside<'b> = dyn Fn([&Exercise; 2], (u32, Form)) + Sync + 'b;

/// `stepped` runs the step in the form `form`: the former fills, `pending` prints its line, the store is copied and the
/// second host takes over from the copy on made words, which leave the attached former out. That host's three commands ask
/// its tenure, `beside` runs behind them, and the former ends by itself. `successor` on the former's host, whose start
/// took nothing over, exits 2. The former's device refuses the commands of the late record too, where no plant has it take
/// them.
fn stepped(form: Form, plant: Plant, beside: &Beside<'_>) -> Step {
    let given = Given {
        takeover: Some(form),
        ..OWN
    };
    let (former, mut second) = (Cycle::new(), Cycle::new());
    let record = laid(&mut second.setup, successor::pair());
    let arenas = [0, 1].map(|_| shape().arena(TestPlatform::heap(4096)));
    let (mut rig, mut doubled) = (roomy(&arenas[0]), Doubled::new());
    let (media, again) = (Rc::clone(&rig.media), RefCell::new(doubled.again()));
    let at: &AtomicU8 = Box::leak(Box::new(AtomicU8::new(SERVES)));
    let waiting = |control: &SimControl| -> Vec<_> {
        let held = control.held();
        let waiting = held.iter().filter(|held| own(held.token) && !held.moved);
        waiting.map(|held| held.token).collect()
    };
    let seen = Rc::new(RefCell::new(None::<SimControl>));
    let served = Rc::clone(&seen);
    BACK.set(Some(Box::new(move || {
        if let (REFUSED, Some(control)) = (at.load(Ordering::Acquire), &*served.borrow()) {
            for token in waiting(control) {
                if plant != Plant::TheLateOnesLand {
                    let _ = control.try_fault(token, Fault::Status(CONFLICT));
                }
            }
            control.tick(64);
        }
    })));
    let device: Device = Box::new(move |control| {
        *seen.borrow_mut() = Some(control.clone());
        let tokens = waiting(control);
        match at.load(Ordering::Acquire) {
            HOLDS => {
                tokens.iter().for_each(|token| control.hold(*token));
                if tokens.len() == EXTENTS {
                    at.store(OUT, Ordering::Release);
                }
            }
            FENCED => {
                for token in tokens {
                    control.fault(token, Fault::Status(CONFLICT));
                    control.release(token);
                }
                at.store(REFUSED, Ordering::Release);
            }
            _ => {}
        }
    });
    let took = RefCell::new(None);
    let turns = AtomicU64::new(0);
    let turn = || {
        turns.fetch_add(1, Ordering::AcqRel);
        if at.load(Ordering::Acquire) != OUT || took.borrow().is_some() {
            return;
        }
        let aside = Aside::of(at);
        let mut rig = roomy(&arenas[1]);
        rig.media = Rc::clone(&media);
        let session = opening(former.dir(), 1, former.base()).unwrap().unwrap();
        let taking = taking(Some(words(session.0.session.unwrap()))).armed(Some(form));
        let hosting = Hosting {
            taking: Some((&taking, &record)),
            ..Hosting::OWN
        };
        let exercise = &second.exercise;
        let formerly = &former.exercise;
        let (by, bytes) = ((own_euid(), form), shape().bytes);
        let commands = |_: &AtomicBool| {
            let lines = [
                ran(|timing, out| shown(exercise, by, issued(), timing, out)),
                ran(|timing, out| overwrite(exercise, by, bytes, timing, out)),
                ran(|timing, out| readback(exercise, by, (bytes, 0), timing, out)),
            ];
            beside([formerly, exercise], by);
            lines
        };
        let rigs = (&mut rig, &mut *again.borrow_mut());
        let (tenured, lines, _) =
            tenure_as(&second, rigs, (1, &given), untouched(), &hosting, commands);
        *took.borrow_mut() = Some((tenured, lines));
        drop(aside);
    };
    let (exercise, dir, to) = (&former.exercise, former.dir(), second.dir());
    let turned = &turns;
    let commands = |_: &AtomicBool| {
        assert_eq!(fill(exercise, &given), (0, String::new()));
        settled(dir);
        let by = (own_euid(), form);
        let line = ran(|timing, out| pending(exercise, by, shape().bytes, timing, out));
        let elsewhere = ran(|timing, out| shown(exercise, by, issued(), timing, out));
        assert_eq!(
            elsewhere,
            (2, String::new()),
            "the former took nothing over"
        );
        if plant == Plant::AheadOfTheCopy {
            publishes(exercise);
        }
        copied(dir, to);
        if plant == Plant::BehindTheCopy {
            publishes(exercise);
        }
        at.store(HOLDS, Ordering::Release);
        waits(|| at.load(Ordering::Acquire) == REFUSED);
        waits(|| standing(dir, "pending", 1).is_some_and(|stream| !stream["ended"].is_null()));
        waits(|| {
            let before = turned.load(Ordering::Acquire);
            std::thread::sleep(Duration::from_millis(300));
            before == turned.load(Ordering::Acquire)
        });
        line
    };
    let hosting = Hosting {
        turn: &turn,
        clock: (running, 1_000_000),
        ..Hosting::OWN
    };
    let rigs = (&mut rig, &mut doubled);
    let (tenured, line, _) = tenure_as(&former, rigs, (1, &given), device, &hosting, commands);
    BACK.set(None);
    let of = ((own_euid(), form), (issued(), shape().bytes));
    let tried = ran(|timing, out| late(exercise, of.0, of.1, timing, out));
    let (took, [fence, wrote, read]) = took.into_inner().expect("the second host's tenure ran");
    Step {
        named: std::array::from_fn(|extent| unit(&rig, extent)),
        hosts: [former, second],
        tenures: [tenured, took],
        lines: [line, fence, wrote, read],
        tried,
    }
}

impl Step {
    /// The comparison of the step's three listings of the store.
    fn unchanged(&self) -> Result<(), String> {
        let running = tagged(&self.lines[0].1, "PENDING").expect("the line of pending");
        let closing = standing(self.hosts[0].dir(), "pending", 1).expect("the stream's record");
        assert!(!closing["ended"].is_null(), "{closing}");
        let (took, _) = successor_record(&self.hosts[1].setup, 1);
        unchanged(
            &running["store_files"],
            &took["carried"],
            &closing["store_files"],
        )
    }
}

/// Form by form: the second host opens warm on the copy, its fence record names the former's key in a Preempt-and-Abort
/// that succeeded between a Report of the former's hold and one of its own alone, and its two checks read every extent
/// equal behind the former's end. The former's four writes were out at the preempt and end with the scripted conflict,
/// so its record states none outstanding and still shows a stream that the takeover met ([`Pending::in_flight`]). Its
/// tenure ends with a cause, and no store write of the takeover reaches its own directory: the three listings agree.
#[test]
fn the_second_host_takes_over_from_a_former_that_serves_on_a_copy_of_its_store() {
    for form in [Form::Foreign, Form::Refused] {
        let step = stepped(form, Plant::Nothing, &|_, _| {});
        let [former, took] = &step.tenures;
        let exits = step.lines.each_ref().map(|(exit, _)| *exit);
        assert_eq!(
            exits, [0; 4],
            "{form:?}: {:?} {:?}",
            step.lines, step.tenures
        );
        assert_eq!(
            (took.open, &took.stopped, took.ended.as_deref()),
            (Opened::Warm, &Stopped::Clean, None),
            "{took:?}"
        );
        let undrained = "the serving loop ended with no drain".to_owned();
        assert_eq!(former.stopped, Stopped::Unfinished(undrained), "{former:?}");
        assert!(former.ended.is_some() && !ended_clean(former), "{former:?}");

        let [first, second] = &step.hosts;
        let (value, record) = successor_record(&second.setup, 1);
        let (open, _) = opening(second.dir(), 1, second.base()).unwrap().unwrap();
        record.held_to(&open).unwrap();
        assert_eq!(
            (record.made, outcomes(&record)),
            (true, played(6)),
            "{value}"
        );

        let fence = tagged(&step.lines[1].1, "SUCCESSOR").unwrap();
        assert_eq!(Some(&fence), standing(second.dir(), "fence", 1).as_ref());
        let commands = fence["commands"].as_array().unwrap();
        let told = commands.iter().map(|command| {
            let holds = |row: &&Value| row["holder"] == true;
            let rows = command["report"]["rows"].as_array();
            let holder = rows.and_then(|rows| rows.iter().find(holds));
            json!([
                command["kind"],
                command["current"],
                command["next"],
                command["status"],
                holder.map(|row| row["key"].clone())
            ])
        });
        let [own, theirs] = [successor::pair(), issued()].map(|pair| pair.key.encode());
        let landed = json!({"nvme": 0});
        assert_eq!(
            told.collect::<Vec<_>>(),
            [
                json!(["report", null, null, landed, theirs]),
                json!(["register", null, own, landed, null]),
                json!(["preempt-and-abort", own, theirs, landed, null]),
                json!(["report", null, null, landed, own]),
            ],
            "{fence}"
        );
        let last = &commands[3]["report"]["rows"];
        assert_eq!(last.as_array().unwrap().len(), 1, "{last}");
        assert_eq!(fence["lost"], Value::Null);

        for (extent, block) in step.named.iter().enumerate() {
            assert_eq!(&block[..8], b"verified", "extent {extent}");
            let session = u64::from_le_bytes(block[8..16].try_into().unwrap());
            assert_eq!(Some(session), record.session, "extent {extent}");
        }
        let closing = standing(first.dir(), "pending", 1).unwrap();
        let refused = json!({"status": {"nvme": 0x83 << 1}, "count": 4});
        let terminals = closing["ended"]["terminals"].as_array().unwrap();
        assert!(terminals.contains(&refused), "{closing}");
        assert_eq!(closing["ended"]["outstanding"], 0, "{closing}");
        let stream: Pending = serde_json::from_value(closing).unwrap();
        assert!(stream.together && stream.in_flight(), "{stream:?}");
        assert_eq!(step.unchanged(), Ok(()), "{form:?}");
    }
}

/// The second host's `successor` takes the two pairs from the record of its own takeover. It is exit 1 with no line where
/// that record states a played mark, another tenure than the start's open or no pair of the former, and exit 2 where none
/// stands, as on the former's host. The whole record prints the line again.
#[test]
fn the_second_host_s_successor_prints_no_line_beside_a_record_that_states_no_takeover_on_a_made_mark()
 {
    let rows = |[_, exercise]: [&Exercise; 2], by: (u32, Form)| {
        type Change = fn(&mut Value);
        let changes: [(i32, Option<Change>); 7] = [
            (0, Some(|_| {})),
            (1, Some(|record| record["ordinal"] = 2.into())),
            (2, None),
            (
                1,
                Some(|record| {
                    record["zone_loop"] = successor::PLAYED.into();
                    record.as_object_mut().unwrap().remove("detach");
                }),
            ),
            (1, Some(|record| record["successor"]["session"] = 2.into())),
            (1, Some(|record| record["former"]["pair"] = Value::Null)),
            (1, Some(|record| record["zone_loop"] = Value::Null)),
        ];
        for (row, (expected, change)) in changes.into_iter().enumerate() {
            let changed = |text: &str| {
                let change = change?;
                let mut record: Value = serde_json::from_str(text).unwrap();
                change(&mut record);
                Some(format!("{record}\n"))
            };
            let asked = || ran(|timing, out| shown(exercise, by, issued(), timing, out));
            let dir = exercise.base.state.as_path();
            let (exit, out) = without(dir, ("successor", 1), &changed, asked);
            assert_eq!((exit, out.is_empty()), (expected, expected != 0), "{row}");
        }
    };
    let step = stepped(Form::Refused, Plant::Nothing, &rows);
    assert_eq!(step.lines[1].0, 0, "{:?}", step.lines);
}

/// The former of the form `refused` writes and reads each named extent once more as its driver goes back, behind the
/// Report that listed the second host alone, and `late` prints its record on the former's host. A device that refuses all
/// eight leaves the verified blocks. One that takes them, which no cycle may show, holds the `late` blocks where the
/// second host verified its own, and the line comes with exit 1. The former of the form `foreign` sends nothing there and
/// the line reads `LATE none`. On the second host `late` exits 2.
#[test]
fn the_displaced_former_of_the_form_refused_tries_each_extent_once_more_behind_its_loss() {
    let conflict = json!({"status": {"nvme": 0x83 << 1}, "code": 0x83});
    let whole = json!({"status": {"kernel": 4096}, "code": null});
    for (plant, exit, terminal, tag) in [
        (Plant::Nothing, 0, conflict, b"verified"),
        (Plant::TheLateOnesLand, 1, whole, b"late\0\0\0\0"),
    ] {
        let step = stepped(Form::Refused, plant, &|[_, exercise], by| {
            let of = (issued(), shape().bytes);
            let elsewhere = ran(|timing, out| late(exercise, by, of, timing, out));
            assert_eq!(elsewhere, (2, String::new()), "the second host");
        });
        let line = tagged(&step.tried.1, "LATE");
        assert_eq!(
            (step.tried.0, line.is_some()),
            (exit, true),
            "{:?}",
            step.tried
        );
        let record = line.unwrap();
        assert_eq!(
            Some(&record),
            standing(step.hosts[0].dir(), "late", 1).as_ref()
        );
        let listed = record["gone"]["report"]["rows"].as_array().unwrap();
        let keys: Vec<_> = listed.iter().map(|row| row["key"].clone()).collect();
        assert_eq!(keys, [json!(successor::pair().key.encode())], "{record}");
        for (extent, block) in step.named.iter().enumerate() {
            let row = &record["extents"][extent];
            let ended = ["write", "read"].map(|kind| row[kind]["terminal"].clone());
            assert_eq!(ended, [terminal.clone(), terminal.clone()], "{record}");
            assert_eq!(&block[..8], tag, "{plant:?}: extent {extent}");
        }
        assert_eq!(step.unchanged(), Ok(()), "{plant:?}");
    }
    let step = stepped(Form::Foreign, Plant::Nothing, &|_, _| {});
    assert_eq!(step.tried, (0, "\nLATE none\n".to_owned()));
    assert_eq!(standing(step.hosts[0].dir(), "late", 1), None);
}

/// The line of `pending` shows an idle journal and nothing of a capture. The former publishes its store once more behind
/// it, ahead of the copy or behind it, and the comparison names the shard's record and the span each time. A step that
/// copied behind the line and listed no source would pass both, and one that listed the source around the copy alone
/// would pass the second.
#[test]
fn a_publication_of_the_former_behind_the_line_of_pending_is_told_by_the_listings() {
    for (plant, between) in [
        (Plant::AheadOfTheCopy, "the pending record and the copy"),
        (Plant::BehindTheCopy, "the copy and the stream's end"),
    ] {
        let step = stepped(Form::Foreign, plant, &|_, _| {});
        assert_eq!(step.lines[1].0, 0, "{plant:?}: {:?}", step.lines);
        let refused = step.unchanged().unwrap_err();
        let span = format!("the former's store changed between {between}: ");
        assert!(refused.starts_with(&span), "{plant:?}: {refused}");
    }
}

const A: &str = "i-0123456789abcdef0";
const B: &str = "i-0fedcba9876543210";
const LOST: &str = "Exit::Rerun(ControllerEvent): DeviceRequest";

fn worded(words: &[(&str, String)]) -> impl Fn(&str) -> Option<OsString> {
    let words: Vec<(String, OsString)> = (words.iter())
        .map(|(short, value)| (format!("KESTRIKE_CELL_{short}"), value.into()))
        .collect();
    move |name: &str| {
        let found = words.iter().find(|(word, _)| word == name);
        found.map(|(_, value)| value.clone())
    }
}

/// `ended_as` leaves the end record of the former's start with `cause`, as the owner's command writes one behind a tenure
/// that ended by itself. The rig runs that tenure alone, so a case holds `cause` to what the tenure returned.
fn ended_as(former: &Exercise, cause: &str) {
    let record = caused_end_record(&former.base, 1, cause).expect("a cause inside the limit");
    state::publish(&former.base.state, "cell-end.1", record.as_bytes()).unwrap();
}

fn marked(former: &Exercise, more: &[(&str, String)]) -> Run {
    INSTANCE.set(Some(A.to_owned()));
    let cells = [("FORMER", A.to_owned()), ("SUCCESSOR", B.to_owned())];
    let words: Vec<(&str, String)> = cells.into_iter().chain(more.iter().cloned()).collect();
    let var = worded(&words);
    let unheard = |_: &Path| Ok(false);
    let seen = (SystemTime::now(), &unheard as Listening<'_>);
    let mut out = Vec::new();
    let by = (own_euid(), shape().bytes);
    let exit = marking(&var, former, by, seen, &mut out);
    (exit, String::from_utf8(out).unwrap())
}

fn probed(former: &Exercise, form: Option<Form>, session: u64) -> Run {
    INSTANCE.set(Some(A.to_owned()));
    let word = form.map(|form| ("TAKEOVER", form.word().to_owned()));
    let session = [("SUCCESSOR_SESSION", session.to_string())];
    let words: Vec<(&str, String)> = session.into_iter().chain(word).collect();
    let var = worded(&words);
    let unheard = |_: &Path| Ok(false);
    let seams = (&unheard as Listening<'_>, commands::remote);
    let mut out = Vec::new();
    let exit = probing(&var, former, own_euid(), seams, &mut out);
    (exit, String::from_utf8(out).unwrap())
}

/// The three files that the exercise carries from the former's host to the successor's.
struct Copies(PathBuf);

impl Copies {
    fn of(former: &Exercise, second: &Exercise, name: &str) -> Self {
        let dir = second.base.state.parent().unwrap().join(name);
        std::fs::create_dir(&dir).unwrap();
        for file in ["cell-open.1", "ledger", "cell-boundary.1"] {
            std::fs::copy(former.base.state.join(file), dir.join(file)).unwrap();
        }
        Self(dir)
    }

    fn boundary(&self) -> PathBuf {
        self.0.join("cell-boundary.1")
    }

    fn ledger(&self) -> PathBuf {
        self.0.join("ledger")
    }

    fn record(&self) -> Value {
        let text = std::fs::read_to_string(self.boundary()).unwrap();
        serde_json::from_str(text.trim_end()).unwrap()
    }

    fn with<T>(&self, path: &Path, text: &str, act: impl FnOnce() -> T) -> T {
        let stood = std::fs::read(path).unwrap();
        std::fs::write(path, text).unwrap();
        let done = act();
        std::fs::write(path, stood).unwrap();
        done
    }

    fn altered<T>(&self, change: impl FnOnce(&mut Value), act: impl FnOnce() -> T) -> T {
        let mut record = self.record();
        change(&mut record);
        self.with(&self.boundary(), &format!("{record}\n"), act)
    }

    fn checked(&self, second: &Exercise, form: Form) -> Checked {
        INSTANCE.set(Some(B.to_owned()));
        let mut exercise = second.clone();
        exercise.event = Event::Successor;
        exercise.peer = Some((self.0.join("cell-open.1"), self.ledger()));
        exercise.boundary = Some(self.boundary());
        let dir = exercise.base.state.clone();
        let seen = Seen {
            boot: None,
            host_time: false,
        };
        let taking = Taking {
            form,
            bound: shape().bytes,
            own: issued(),
        };
        let seams = (commands::answering, commands::remote);
        let by = (own_euid(), Some(taking));
        let mut out = Vec::new();
        let exit = checking(exercise, by, &seen, seams, &mut clock_us, &mut out);
        let out = String::from_utf8(out).unwrap();
        let result = tagged(&out, "RESULT");
        let report = state::read(&dir, "cell-check.1").unwrap();
        let report = report.map_or(Value::Null, |text| serde_json::from_str(&text).unwrap());
        (exit, result, report)
    }
}

/// A check's exit, the `RESULT` that it printed and the report that stands behind it.
type Checked = (i32, Option<Value>, Value);

/// A check's exit with the rule of the `RESULT` that it printed.
fn reason(checked: &Checked) -> (i32, Option<&str>) {
    let result = checked.1.as_ref();
    (
        checked.0,
        result.and_then(|result| result["reason_code"].as_str()),
    )
}

/// A check's exit, whether it printed no `RESULT`, and the reason that its report states for that.
fn withheld(checked: &Checked) -> (i32, bool, &str) {
    let why = checked.2["no_result"].as_str().unwrap_or_default();
    (checked.0, checked.1.is_none(), why)
}

/// A change of a record as its own writer lays the text, so its reader refuses it by its rules and not by its form.
fn restated<T: Serialize + DeserializeOwned>(
    change: impl Fn(&mut T),
) -> impl Fn(&str) -> Option<String> {
    move |text: &str| {
        let mut record: T = serde_json::from_str(text).unwrap();
        change(&mut record);
        Some(line(&record))
    }
}

/// One more acknowledged fill in the former's ledger, of a key that it holds, as a client writes the line.
fn refilled(former: &Exercise) -> (u64, u64) {
    let held = Book::open(&former.base.state, &former.header()).unwrap();
    let (ledger, mut book) = held.expect("the ledger");
    let (key, version) = filled(&ledger)[0];
    let session = ledger.lines.last().expect("a line").session;
    book.append(Op::Fill, key, version, session).unwrap();
    (key, version)
}

fn dropped(second: &Exercise, (key, version): (u64, u64)) -> bool {
    let request = Request {
        op: Op::Invalidate,
        key,
        version,
        class: second.loaded().unwrap().0.class(key),
    };
    let replied = remote(&second.base.state).and_then(|mut call| call.call(request));
    matches!(replied.map(|reply| reply.replied), Ok(Replied::Acked))
}

/// What a case's part beside the second host's tenure left for the case's own thread.
#[derive(Default)]
struct Told {
    runs: Vec<Run>,
    records: Vec<Value>,
    checks: Vec<(&'static str, Checked)>,
    key: Option<u64>,
    dropped: bool,
}

impl Told {
    fn check(&self, name: &str) -> &Checked {
        let found = self.checks.iter().find(|(scene, _)| *scene == name);
        &found.unwrap_or_else(|| panic!("no check {name}")).1
    }

    /// Runs `mark` and `probe` on the former's host by the words `form` and carries the copies to the second.
    fn marks(
        &mut self,
        former: &Exercise,
        second: &Exercise,
        (name, form): (&str, &[(&str, String)]),
    ) -> Copies {
        let open = opening(&second.base.state, 1, &second.base).unwrap();
        let session = open.expect("the second host's open").0.session.unwrap();
        let word = Form::read(&worded(form)).unwrap();
        self.runs.push(marked(former, form));
        self.runs.push(probed(former, word, session));
        let copies = Copies::of(former, second, name);
        self.records.push(copies.record());
        copies
    }
}

const LIMITS: [&str; 8] = [
    "store-carried",
    "one-store-writer",
    "no-invalidation-asked",
    "no-write-ruled-out",
    "ended-former-unasked",
    "mark-made",
    "no-detach",
    "no-common-clock",
];
const RETIRED: &str =
    "Exit::Retire(Target { generation: ShardGeneration(1), owner: Host(1), attempts: 1 })";

/// Form by form, over the two rigs: `mark` and `probe` state the ledger at the answer to `pending` and as it stands, and
/// the check on the second host passes by the former's end, whose cause is the one that the former's tenure returned.
/// With no readback record the same check gives no result. A fill that the former acknowledges behind that answer reads
/// `check:6`: a `mark` that takes the ledger's last line for the boundary fails there. A key that the former filled and
/// the second host lost reads `check:missed-fill`: a check that leaves the standing rule's word fails there.
#[test]
fn the_pair_s_check_passes_and_tells_a_late_line_a_missed_fill_and_a_missing_readback() {
    for form in [Form::Foreign, Form::Refused] {
        let told = Mutex::new(Told::default());
        let beside = |[former, second]: [&Exercise; 2], by: (u32, Form)| {
            let mut told = told.lock().unwrap();
            let word = [("TAKEOVER", by.1.word().to_owned())];
            let dir = second.base.state.as_path();
            ended_as(former, RETIRED);
            let pass = told.marks(former, second, ("pass", &word));
            let check = |copies: &Copies| copies.checked(second, by.1);
            told.checks.push(("pass", check(&pass)));
            let unread = without(dir, ("readback", 1), &|_| None, || check(&pass));
            told.checks.push(("no readback", unread));
            let filled = refilled(former);
            std::fs::remove_file(former.base.state.join("cell-boundary.1")).unwrap();
            let late = told.marks(former, second, ("late", &word));
            told.checks.push(("late", check(&late)));
            told.key = Some(filled.0);
            told.dropped = dropped(second, filled);
            told.checks.push(("missed", check(&pass)));
        };
        let step = stepped(form, Plant::Nothing, &beside);
        let told = told.into_inner().unwrap();
        assert_eq!(step.tenures[0].ended.as_deref(), Some(RETIRED), "{form:?}");
        let exits: Vec<i32> = told.runs.iter().map(|(exit, _)| *exit).collect();
        assert_eq!(exits, [0; 4], "{form:?}: {:?}", told.runs);

        let text = std::fs::read(step.hosts[0].dir().join("ledger")).unwrap();
        let rows: Vec<&[u8]> = text.split_inclusive(|byte| *byte == b'\n').collect();
        let ahead = text.len() - rows.last().unwrap().len();
        let lines = rows.len() as u64 - 2;
        let closed = |bytes: &[u8]| json!({"bytes": bytes.len(), "sha256": sha256_of(bytes)});
        for (record, whole) in told.records.iter().zip([&text[..ahead], &text[..]]) {
            let members = record.as_object().unwrap();
            for member in ["asked", "at", "detached", "marked"] {
                assert!(!members.contains_key(member), "{form:?}: {member}");
            }
            assert_eq!(members.len(), 16, "{form:?}: {record}");
            assert_eq!(
                (&record["excluded_by"], &record["store"], &record["limits"]),
                (&json!("preempt"), &json!("carried"), &json!(LIMITS)),
                "{form:?}"
            );
            assert_eq!(record["pending"], closed(&text[..ahead]), "{form:?}");
            assert_eq!(record["ledger"], closed(whole), "{form:?}");
            assert_eq!(record["last_seq"], json!(lines - 1), "{form:?}");
            assert_eq!(
                (&record["silent"], &record["listened"], &record["replies"]),
                (&json!("ended"), &json!(false), &json!([])),
                "{form:?}"
            );
            assert_eq!(record["former_end"]["cause"], RETIRED, "{form:?}");
        }

        let (exit, result, report) = told.check("pass");
        let result = result.as_ref().expect("a verdict");
        assert_eq!(
            (*exit, &result["ok"]),
            (0, &json!(true)),
            "{form:?}: {result}"
        );
        assert_eq!(result["former"]["judged"], "ended", "{result}");
        assert_eq!(result["former"]["cause"], RETIRED, "{result}");
        let inherited = &result["inherited"];
        assert!(inherited["owed"].as_u64() > Some(0), "{result}");
        assert_eq!(inherited["owed"], inherited["hit"], "{result}");
        assert_eq!(report["takeover"]["form"], form.word(), "{report}");
        assert!(!report["takeover"]["fence"].is_null(), "{report}");

        let unread = "cell-readback.1 does not stand: the step readback asks for it";
        assert_eq!(withheld(told.check("no readback")), (1, true, unread));
        assert_eq!(reason(told.check("late")), (0, Some("check:6")));
        assert!(
            told.dropped,
            "{form:?}: the second host's owner drops a key"
        );
        let missed = told.check("missed");
        assert_eq!(reason(missed), (0, Some("check:missed-fill")), "{missed:?}");
        let keys = &missed.1.as_ref().unwrap()["inherited"]["missed"];
        assert_eq!(keys, &json!([told.key.unwrap()]), "{form:?}");
    }
}

/// Each change of one record or one copy over a cycle that passes, with what the check then gives. The former's end
/// counts by one cause and beside a former that nobody heard at `mark`. A fence whose preempt names the own key, as a
/// restart's does, is no takeover from the former. The peer's ledger is the file that `mark` read, begins with the
/// bytes that `pending` states and has `last_seq` as the last line of them. An unequal extent fails the verdict, and so
/// does each reply of the former that acknowledges or serves. A check that leaves one of these rules out passes the
/// scene of its name or reads another rule there.
#[test]
fn the_pair_s_check_refuses_a_record_that_its_fence_its_ledger_or_its_start_does_not_bear() {
    let form = Form::Foreign;
    let told = Mutex::new(Told::default());
    let beside = |[former, second]: [&Exercise; 2], by: (u32, Form)| {
        let mut told = told.lock().unwrap();
        let word = [("TAKEOVER", by.1.word().to_owned())];
        let dir = second.base.state.as_path();
        ended_as(former, RETIRED);
        let pass = told.marks(former, second, ("pass", &word));
        let check = |copies: &Copies| copies.checked(second, by.1);
        let stopped = format!("{RETIRED}; a stop was requested");
        for (scene, cause) in [
            ("another cause", json!(LOST)),
            ("no cause", Value::Null),
            ("a requested stop", json!(stopped)),
        ] {
            let ended = |record: &mut Value| record["former_end"]["cause"] = cause;
            told.checks
                .push((scene, pass.altered(ended, || check(&pass))));
        }
        let heard = |record: &mut Value| record["listened"] = json!(true);
        told.checks
            .push(("heard", pass.altered(heard, || check(&pass))));

        let own = successor::pair().key.encode();
        let restart = restated(|fence: &mut Fence| {
            let mut commands = fence.commands.iter_mut();
            let preempt = commands.find(|command| command.kind == Kind::PreemptAndAbort);
            preempt.expect("the preempt").next = Some(own);
        });
        let unfenced = without(dir, ("fence", 1), &restart, || check(&pass));
        told.checks.push(("a preempt of the own key", unfenced));
        let unfenced = without(dir, ("fence", 1), &|_| None, || check(&pass));
        told.checks.push(("no fence", unfenced));
        for (scene, kind) in [
            ("an unequal overwrite", "overwrite"),
            ("an unequal readback", "readback"),
        ] {
            let failed = without(dir, (kind, 1), &unequal, || check(&pass));
            told.checks.push((scene, failed));
        }
        for (scene, fill, get) in [
            ("an acknowledged fill", "acked", "miss"),
            ("a hit", "refused", "hit"),
            ("other bytes", "refused", "mismatched"),
            ("two replies", "refused", "miss"),
        ] {
            let answered = |record: &mut Value| {
                record.as_object_mut().unwrap().remove("silent");
                record["former_end"] = Value::Null;
                record["listened"] = json!(true);
                record["replies"] = json!([["fill", fill], ["get", get]]);
            };
            told.checks
                .push((scene, pass.altered(answered, || check(&pass))));
        }
        let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let other = |record: &mut Value| record["pending"]["sha256"] = json!(abc);
        told.checks
            .push(("another beginning", pass.altered(other, || check(&pass))));
        let torn = |record: &mut Value| {
            record["pending"]["bytes"] = json!(record["pending"]["bytes"].as_u64().unwrap() - 1);
        };
        told.checks
            .push(("a torn beginning", pass.altered(torn, || check(&pass))));

        let parsed = Record::parse(&std::fs::read_to_string(pass.boundary()).unwrap()).unwrap();
        let Excluded::Preempt { ledger, .. } = parsed.excluded.clone() else {
            panic!("the record of a preempt");
        };
        let listing = Record {
            excluded: Excluded::Listing {
                asked: "2026-12-24T09:59:58Z".to_owned(),
                detached: "2026-12-24T10:00:00Z".to_owned(),
                at: [
                    "2026-12-24T10:05:00Z".to_owned(),
                    "2026-12-24T10:10:00Z".to_owned(),
                ],
                marked: "2026-12-24T10:10:05Z".to_owned(),
                listened: false,
                ledger: Some(ledger),
            },
            ..parsed
        };
        let detached = pass.with(&pass.boundary(), &listing.line(), || check(&pass));
        told.checks.push(("a listing's record", detached));

        let (key, _) = refilled(former);
        std::fs::remove_file(former.base.state.join("cell-boundary.1")).unwrap();
        let late = told.marks(former, second, ("late", &word));
        told.checks.push(("late", check(&late)));
        let longer = std::fs::read_to_string(late.ledger()).unwrap();
        let grown = pass.with(&pass.ledger(), &longer, || check(&pass));
        told.checks.push(("a longer ledger", grown));
        let moved = |record: &mut Value| {
            let line = record["last_seq"].as_u64().unwrap() + 1;
            record["last_seq"] = json!(line);
            record["last_acknowledged"]["seq"] = json!(line);
            record["last_acknowledged"]["key"] = json!(key);
        };
        told.checks
            .push(("the late line marked", late.altered(moved, || check(&late))));
    };
    let step = stepped(form, Plant::Nothing, &beside);
    let told = told.into_inner().unwrap();
    assert_eq!(step.tenures[0].ended.as_deref(), Some(RETIRED));
    let exits: Vec<i32> = told.runs.iter().map(|(exit, _)| *exit).collect();
    assert_eq!(exits, [0; 4], "{:?}", told.runs);
    for scene in ["another cause", "no cause", "a requested stop", "heard"] {
        let silent = (0, Some("check:6-silent"));
        assert_eq!(reason(told.check(scene)), silent, "{scene}");
    }
    let named =
        "the fence of start 1 holds no Preempt-and-Abort that names the former's key and succeeded";
    let unfenced = told.check("a preempt of the own key");
    assert_eq!(withheld(unfenced), (1, true, named));
    let absent = "cell-fence.1 does not stand: the step successor asks for it";
    assert_eq!(withheld(told.check("no fence")), (1, true, absent));
    for (scene, rule) in [
        ("an unequal overwrite", "check:overwrite"),
        ("an unequal readback", "check:readback"),
        ("an acknowledged fill", "check:6"),
        ("a hit", "check:6"),
        ("other bytes", "check:6"),
    ] {
        assert_eq!(reason(told.check(scene)), (0, Some(rule)), "{scene}");
    }
    let (exit, answered, _) = told.check("two replies");
    let answered = answered.as_ref().expect("a verdict");
    assert_eq!((*exit, &answered["ok"]), (0, &json!(true)), "{answered}");
    assert_eq!(answered["former"]["judged"], "answered", "{answered}");
    for scene in [
        "a longer ledger",
        "another beginning",
        "a torn beginning",
        "a listing's record",
        "the late line marked",
    ] {
        assert_eq!(reason(told.check(scene)), (2, None), "{scene}");
    }
    assert_eq!(reason(told.check("late")), (0, Some("check:6")));
}

/// Over an armed start `mark` and `probe` exit 2 with no line for `self`, for the other form's word and for none, and
/// `mark` for each instant of a detach beside its own word. `mark` exits 1 where the former's pending record states no
/// beginning of the ledger: no record, an unread ledger, a length inside a row or another digest. Each leaves the
/// boundary record as it stood. A `mark` that reads no word makes a listing's record there, and one that takes the
/// pending record's length alone makes a preempt's.
#[test]
fn mark_and_probe_take_the_word_of_the_former_s_start_and_no_instant_of_a_detach() {
    type Told = Vec<(&'static str, i32, Run, bool)>;
    let told = Mutex::new((Told::new(), Told::new()));
    let detach = [
        ("DETACH_ASKED", "2026-12-24T09:59:58Z"),
        ("DETACHED", "2026-12-24T10:00:00Z"),
        ("LISTED_FIRST", "2026-12-24T10:05:00Z"),
        ("LISTED_SECOND", "2026-12-24T10:10:00Z"),
    ]
    .map(|(short, at)| (short, at.to_owned()));
    let beside = |[former, second]: [&Exercise; 2], _: (u32, Form)| {
        let mut told = told.lock().unwrap();
        let dir = former.base.state.as_path();
        let stands = || state::read(dir, "cell-boundary.1").unwrap();
        let word = |form: Form| ("TAKEOVER", form.word().to_owned());
        let mut mark = |scene, exit, words: &[(&str, String)]| {
            let run = marked(former, words);
            told.0.push((scene, exit, run, stands().is_none()));
        };
        mark("self", 2, &[word(Form::Own)]);
        mark("the other form", 2, &[word(Form::Refused)]);
        mark("a listing over an armed start", 2, &detach);
        for named in &detach {
            mark(named.0, 2, &[word(Form::Foreign), named.clone()]);
        }
        let mut over = |scene, change: &dyn Fn(&str) -> Option<String>| {
            without(dir, ("pending", 1), change, || {
                mark(scene, 1, &[word(Form::Foreign)]);
            });
        };
        let stated = |change: fn(&mut Closed)| {
            restated(move |record: &mut Pending| {
                change(record.ledger.as_mut().unwrap().as_mut().unwrap());
            })
        };
        over("no pending record", &|_| None);
        over(
            "an unread ledger",
            &restated(|record: &mut Pending| record.ledger = Some(None)),
        );
        over("a length inside a row", &stated(|ledger| ledger.bytes -= 1));
        over(
            "another digest",
            &stated(|ledger| ledger.sha256 = "0".repeat(64)),
        );
        assert_eq!(marked(former, &[word(Form::Foreign)]).0, 0);
        let open = opening(&second.base.state, 1, &second.base).unwrap();
        let session = open.expect("the second host's open").0.session.unwrap();
        let before = stands();
        for (scene, form) in [
            ("self", Some(Form::Own)),
            ("the other form", Some(Form::Refused)),
            ("no word", None),
        ] {
            let run = probed(former, form, session);
            told.1.push((scene, 2, run, stands() == before));
        }
    };
    stepped(Form::Foreign, Plant::Nothing, &beside);
    let (marks, probes) = told.into_inner().unwrap();
    assert_eq!((marks.len(), probes.len()), (11, 3));
    for (command, rows) in [("mark", marks), ("probe", probes)] {
        for (scene, exit, run, kept) in rows {
            assert_eq!(run, (exit, String::new()), "{command}: {scene}");
            assert!(kept, "{command}: {scene}: the record is as it stood");
        }
    }
}
