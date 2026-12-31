//! The first step of a takeover on a made mark: two simulated rigs over one medium, with the former's store copied between
//! two state directories while the former serves.
//!
//! The simulated device belongs to one thread, so the second host's whole tenure runs inside one turn of the former's
//! owner. The former serves up to that turn, stands still with its four writes out through the fence, and goes on behind
//! it. The device answers a medium command in every reservation state, so the refusal of the former's writes behind the
//! preempt is a scripted status.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::Duration;

use serde_json::{Value, json};

use super::super::super::cell::channel::{Call, Replied};
use super::super::super::cell::commands::own_euid;
use super::super::super::cell::exercise::{Exercise, opening};
use super::super::super::cell::ledger::Book;
use super::super::super::cell::measure::{Stopped, clock_us};
use super::super::super::cell::ops::{Op, Request};
use super::super::super::cell::owner::Opened;
use super::super::super::cell::tools::{hex, sha256_of};

use super::super::commands_tests::remote;
use super::super::crash::filled;
use super::super::crash_tests::{Cycle, Device, Hosting, fill, tagged, tenure_as, untouched};
use super::super::instants::{Given, WATCH, Watch};
use super::super::owner::{SERVICING, Tenured};
use super::super::owner_tests::{Doubled, shape};
use super::super::successor::{self, digests};
use super::super::successor_tests::{
    copied, laid, outcomes, played, successor_record, taking, words,
};
use super::commands::{issuing, late, overwrite, pending, readback, successor as shown};
use super::desk::{Shared, TURNS};
use super::desk_tests::waits;
use super::disk_tests::{CONFLICT, OWN, own, roomy, unit};
use super::fence_tests::{Run, ran, standing, without};
use super::form::{EXTENTS, Form};
use super::records::Pending;
use super::store::unchanged;
use crate::failover::evidence::{Pair, Registrant};
use crate::failover::fresh::tests::own as issued;
use crate::failover::identity::Exhid;
use crate::storage::DeviceStatus;
use crate::storage::device::sim::{Fault, HeldCommand, SimControl};
use crate::storage::device::table::Operation;
use crate::storage::gate_fixture::{encode_report, foreign};
use crate::storage::owner_fixture::TestPlatform;

/// Where the former publishes its store once more behind the line of `pending`, that one write of its stream lands
/// between the second host's `overwrite` and `readback`, that its device takes the commands of the late record as it
/// takes any other, or that the device ends its four waiting writes as a Preempt-and-Abort ends one. In the last a write
/// of the former's cache is out beside the four at the preempt, the device refuses it with them, and no Report of the
/// ends behind the preempt, so none can overtake that refusal. Or the second host's `successor` first asks beside records
/// of a cold open ([`opened_cold`]), and the two commands behind it beside the records as they stood.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Plant {
    Nothing,
    AheadOfTheCopy,
    BehindTheCopy,
    APendingOneLands,
    TheLateOnesLand,
    Aborts,
    ACacheWriteIsOut,
    OpensCold,
}

/// The former's part of the step, in its order: it serves, its device keeps the disk's writes from landing, four of them
/// are out, the second host's tenure is over, and its device has refused those still out. `LANDS` has it land one of the
/// four meanwhile.
const SERVES: u8 = 0;
const HOLDS: u8 = 1;
const OUT: u8 = 2;
const FENCED: u8 = 3;
const REFUSED: u8 = 4;
const LANDS: u8 = 5;

/// What the step left. `lines` are what `pending` printed on the former's host and `successor`, `overwrite` and
/// `readback` on the second, and `tried` is what `late` printed on the former's behind its tenure.
pub(super) struct Step {
    pub(super) hosts: [Cycle; 2],
    pub(super) tenures: [Tenured; 2],
    pub(super) lines: [Run; 4],
    tried: Run,
    named: [Vec<u8>; EXTENTS],
}

/// The raw status with which a Preempt-and-Abort ends a command of the registration that it names.
const ABORTED: DeviceStatus = DeviceStatus::Nvme(0x1b << 1);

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

/// The reply of the owner of `exercise` to one more fill of its first filled key, at the version above that key's last.
fn refilled(exercise: &Exercise) -> Result<Replied, String> {
    let dir = exercise.base.state.as_path();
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
    let reply = remote(dir).unwrap().call(request)?;
    Ok(reply.replied)
}

/// The former acknowledges one more fill, whose capture its time ceiling turns into a write of the store, and the store
/// comes to rest again.
fn publishes(exercise: &Exercise) {
    let dir = exercise.base.state.as_path();
    let before = digests(dir).unwrap();
    let replied = refilled(exercise).unwrap();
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

/// `opened_cold` runs `act` while the open record and the takeover's record of the second host in `dir` say that its start
/// `ordinal` opened cold.
pub(super) fn opened_cold<T>((dir, ordinal): (&Path, u64), act: impl FnOnce() -> T) -> T {
    let cold = |text: &str| {
        let mut record: Value = serde_json::from_str(text).unwrap();
        (record["open"], record["reason_code"]) = ("cold".into(), "opened cold".into());
        for member in ["load", "warm_reads_peak"] {
            if let Some(of_a_warm_one) = record.get_mut(member) {
                *of_a_warm_one = Value::Null;
            }
        }
        Some(format!("{record}\n"))
    };
    without(dir, ("open", ordinal), &cold, || {
        without(dir, ("successor", ordinal), &cold, act)
    })
}

/// What a case asks of the second host's tenure behind its three commands, on the thread of those commands.
pub(super) type Beside<'b> = dyn Fn(&Exercise, (u32, Form)) + Sync + 'b;

/// `stepped` runs the step in the form `form`: the former fills, `pending` prints its line, the store is copied and the
/// second host takes over from the copy on made words, which leave the attached former out. That host's three commands ask
/// its tenure, `beside` runs behind them, and the former ends by itself. `successor` on the former's host, whose start
/// took nothing over, exits 2. The former's device refuses the commands of the late record too, where no plant has it take
/// them.
pub(super) fn stepped(form: Form, plant: Plant, beside: &Beside<'_>) -> Step {
    let given = Given {
        takeover: Some(form),
        ..OWN
    };
    let (former, mut second) = (Cycle::new(), Cycle::new());
    let record = laid(&mut second.setup, successor::pair());
    let arenas = [0, 1].map(|_| shape().arena(TestPlatform::heap(4096)));
    let (mut rig, mut doubled) = (roomy(&arenas[0]), Doubled::new());
    let (media, again) = (Rc::clone(&rig.media), RefCell::new(doubled.again()));
    let registry = Rc::clone(doubled.registry());
    let at: &AtomicU8 = Box::leak(Box::new(AtomicU8::new(SERVES)));
    let waiting = |control: &SimControl| -> Vec<_> {
        let held = control.held();
        let waiting = held.iter().filter(|held| own(held.token) && !held.moved);
        waiting.map(|held| held.token).collect()
    };
    let seen = Rc::new(RefCell::new(None::<SimControl>));
    let (served, first) = (Rc::clone(&seen), Rc::clone(&seen));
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
        let writes = |held: &HeldCommand| {
            let cached = !own(held.token) && held.operation == Operation::Write && !held.moved;
            plant == Plant::ACacheWriteIsOut && cached
        };
        let cached = control.held().into_iter().filter(writes);
        let cached: Vec<_> = cached.map(|held| held.token).collect();
        match at.load(Ordering::Acquire) {
            HOLDS => {
                let all = tokens.iter().chain(&cached);
                all.for_each(|token| control.hold(*token));
                let met = plant != Plant::ACacheWriteIsOut || !cached.is_empty();
                if tokens.len() == EXTENTS && met {
                    at.store(OUT, Ordering::Release);
                }
            }
            FENCED => {
                let status = if plant == Plant::Aborts {
                    ABORTED
                } else {
                    CONFLICT
                };
                for token in tokens.into_iter().chain(cached) {
                    control.fault(token, Fault::Status(status));
                    control.release(token);
                }
                at.store(REFUSED, Ordering::Release);
            }
            _ => {}
        }
    });
    let took = RefCell::new(None);
    let turn = || {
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
        let (by, bytes) = ((own_euid(), form), shape().bytes);
        let commands = |_: &AtomicBool| {
            let asks = || ran(|timing, out| shown(exercise, by, issuing(form), timing, out));
            let fence = if plant == Plant::OpensCold {
                let dir = exercise.base.state.as_path();
                assert_eq!(standing(dir, "fence", 1), None, "no fence ahead of the ask");
                opened_cold((dir, 1), asks)
            } else {
                asks()
            };
            let wrote = ran(|timing, out| overwrite(exercise, by, bytes, timing, out));
            if plant == Plant::APendingOneLands {
                at.store(LANDS, Ordering::Release);
                let landed = waits(|| at.load(Ordering::Acquire) == OUT);
                assert!(landed, "one write of the former lands");
            }
            let read = ran(|timing, out| readback(exercise, by, (bytes, 0), timing, out));
            beside(exercise, by);
            [fence, wrote, read]
        };
        let held = Rc::clone(&first);
        let lands: Device = Box::new(move |_| {
            if let (LANDS, Some(control)) = (at.load(Ordering::Acquire), &*held.borrow()) {
                control.release(waiting(control)[0]);
                control.tick(64);
                at.store(OUT, Ordering::Release);
            }
        });
        let rigs = (&mut rig, &mut *again.borrow_mut());
        let (tenured, lines, _) = tenure_as(&second, rigs, (1, &given), lands, &hosting, commands);
        *took.borrow_mut() = Some((tenured, lines));
        if plant == Plant::ACacheWriteIsOut {
            registry.borrow_mut().budget = Some(0);
        }
        drop(aside);
    };
    let (exercise, dir, to) = (&former.exercise, former.dir(), second.dir());
    let ended = AtomicBool::new(false);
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
        if plant == Plant::ACacheWriteIsOut {
            let replied = refilled(exercise);
            assert_ne!(replied.ok(), Some(Replied::Acked), "the device refused it");
        }
        let refused = waits(|| at.load(Ordering::Acquire) == REFUSED);
        assert!(refused, "the device refuses the former's writes");
        let over = waits(|| ended.load(Ordering::Acquire));
        assert!(over, "the former's tenure ends by itself");
        line
    };
    let hosting = Hosting {
        turn: &turn,
        clock: (running, 1_000_000),
        ended: Some(&ended),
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
    /// The former ended by itself, with a cause and with no drain, as one that a preempt deposed does.
    fn displaced(&self) {
        let former = &self.tenures[0];
        let undrained = "the serving loop ended with no drain".to_owned();
        assert_eq!(former.stopped, Stopped::Unfinished(undrained), "{former:?}");
        assert!(former.ended.is_some(), "{former:?}");
    }

    /// The comparison of the step's three listings of the store.
    pub(super) fn unchanged(&self) -> Result<(), String> {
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
/// equal while the former stands still. The former's four writes were out at the preempt, which the case's own hold
/// shows, and end with the scripted conflict behind those checks. So its record states none outstanding, and by itself
/// that would leave open whether they were out there. Its tenure ends with a cause, each extent still holds the whole
/// verified block behind it, and no store write of the takeover reaches its own directory: the three listings agree.
#[test]
fn the_second_host_takes_over_from_a_former_that_serves_on_a_copy_of_its_store() {
    for form in [Form::Foreign, Form::Refused] {
        let step = stepped(form, Plant::Nothing, &|_, _| {});
        let took = &step.tenures[1];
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
        step.displaced();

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

        let wrote = tagged(&step.lines[2].1, "OVERWRITE").unwrap();
        for (extent, block) in step.named.iter().enumerate() {
            assert_eq!(&block[..8], b"verified", "extent {extent}");
            let session = u64::from_le_bytes(block[8..16].try_into().unwrap());
            assert_eq!(Some(session), record.session, "extent {extent}");
            let digest = &wrote["extents"][extent]["sha256"];
            assert_eq!(*digest, sha256_of(block), "extent {extent}");
        }
        let closing = standing(first.dir(), "pending", 1).unwrap();
        let refused = json!({"status": {"nvme": 0x83 << 1}, "count": 4});
        let terminals = closing["ended"]["terminals"].as_array().unwrap();
        assert!(terminals.contains(&refused), "{closing}");
        assert_eq!(closing["ended"]["outstanding"], 0, "{closing}");
        let stream: Pending = serde_json::from_value(closing).unwrap();
        assert!(stream.together, "{stream:?}");
        assert_eq!(step.unchanged(), Ok(()), "{form:?}");
    }
}

/// The second host's `successor` takes the two pairs from the record of its own takeover. It is exit 1 with no line where
/// that record states a played mark, another tenure than the start's open, no pair of the former, no pair of the
/// successor or another host's, and exit 2 where none stands, as on the former's host. A missing pair is not equal to a
/// Report that shows no holder. Beside a record that names another former than the fence's preempt did, the fence is no
/// takeover: exit 1 too. The whole record prints the line again.
#[test]
fn the_second_host_s_successor_prints_no_line_beside_a_record_that_states_no_takeover_on_a_made_mark()
 {
    /// Has the Report `at` of `record` list `pairs`, the first of them holding.
    fn lists(record: &mut Value, at: usize, pairs: &[Pair]) {
        let row = |(cntlid, pair): (u16, &Pair)| Registrant {
            cntlid,
            holder: cntlid == 0,
            pair: *pair,
        };
        let bytes = encode_report(2, &(0..).zip(pairs).map(row).collect::<Vec<_>>());
        let rows = (0..).zip(pairs).map(|(cntlid, pair)| {
            let host = hex(&pair.exhid.bytes());
            json!({"cntlid": cntlid, "holder": cntlid == 0, "key": pair.key.encode(), "host_id": host})
        });
        record["reports"][at]["rows"] = rows.collect();
        record["reports"][at]["bytes"] = hex(&bytes).into();
    }
    fn names(record: &mut Value, role: &str, pair: Pair) {
        let host = hex(&pair.exhid.bytes());
        record[role]["pair"] = json!({"host_id": host, "key": pair.key.encode()});
    }
    fn third() -> Pair {
        Pair {
            exhid: Exhid::new([7; 16]).unwrap(),
            ..foreign()
        }
    }
    let rows = |exercise: &Exercise, by: (u32, Form)| {
        type Change = fn(&mut Value);
        let changes: [(i32, Option<Change>); 11] = [
            (0, Some(|_| {})),
            (
                1,
                Some(|record| {
                    record["successor"]["pair"] = Value::Null;
                    lists(record, 1, &[]);
                }),
            ),
            (
                1,
                Some(|record| {
                    record["successor"]["pair"] = Value::Null;
                    lists(record, 1, &[successor::pair(), issued()]);
                }),
            ),
            (
                1,
                Some(|record| {
                    names(record, "successor", third());
                    lists(record, 1, &[third()]);
                }),
            ),
            (
                1,
                Some(|record| {
                    names(record, "former", third());
                    lists(record, 0, &[third()]);
                }),
            ),
            (1, Some(|record| record["ordinal"] = 2.into())),
            (2, None),
            (
                1,
                Some(|record| {
                    record["zone_loop"] = successor::PLAYED.into();
                    record["writers"] = successor::WRITERS.into();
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
            let asked = || ran(|timing, out| shown(exercise, by, issuing(by.1), timing, out));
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
        let step = stepped(Form::Refused, plant, &|exercise, by| {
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
            assert_eq!(*block, block[..64].repeat(64), "{plant:?}: {extent}");
        }
        assert_eq!(step.unchanged(), Ok(()), "{plant:?}");
    }
    let step = stepped(Form::Foreign, Plant::Nothing, &|_, _| {});
    step.displaced();
    assert_eq!(step.tried, (0, "\nLATE none\n".to_owned()));
    assert_eq!(standing(step.hosts[0].dir(), "late", 1), None);
}

/// What the exercise is for: one write that the former submitted ahead of the fence lands behind the second host's
/// verified block. Its `readback` finds that block, prints its line with exit 1 and names the write by its tag, by the
/// former's session and by its number.
#[test]
fn a_write_of_the_former_that_lands_behind_the_verified_block_is_named_by_the_readback() {
    let step = stepped(Form::Foreign, Plant::APendingOneLands, &|_, _| {});
    let exits = step.lines.each_ref().map(|(exit, _)| *exit);
    assert_eq!(exits, [0, 0, 0, 1], "{:?}", step.lines);
    let line = tagged(&step.lines[3].1, "READBACK").unwrap();
    let former = opening(step.hosts[0].dir(), 1, step.hosts[0].base());
    let session = former.unwrap().unwrap().0.session;
    let unequal = line["extents"].as_array().unwrap().iter();
    let unequal: Vec<_> = unequal.filter(|row| row["equal"] == false).collect();
    assert_eq!(unequal.len(), 1, "{line}");
    let differs = &unequal[0]["differs"];
    assert_eq!(
        (&differs["offset"], &differs["tag"], &differs["session"]),
        (&json!(0), &json!("pending"), &json!(session)),
        "{line}"
    );
    assert!(differs["sequence"].as_u64() > Some(0), "{line}");
    step.displaced();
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
        let shard = crate::soak::store::shard_record();
        let told = format!("the former's store changed between {between}: {shard}");
        assert_eq!(refused, told, "{plant:?}");
    }
}
