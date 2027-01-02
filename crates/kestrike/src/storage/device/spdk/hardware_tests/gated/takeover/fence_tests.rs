//! Cases of the fence record, of the command `successor` and of the armed check.

use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Value, json};

use super::super::super::cell::commands::{self, Seen, own_euid};
use super::super::super::cell::exercise::{Ended, Exercise, end_record, record_name, start_record};
use super::super::super::cell::inputs::Base;
use super::super::super::cell::ledger::LEDGER;
use super::super::super::cell::measure::{Stopped, clock_us};
use super::super::super::cell::owner::{FORM, Opened};
use super::super::super::cell::pattern::Pattern;
use super::super::super::cell::rules::{Arm, Opening};
use super::super::super::cell::sim::{CYCLE, RUN};
use super::super::super::cell::state;
use super::super::super::cell::tools::hex;
use super::super::check::{Witness, check_by, check_command, checked_for, connected, listened};
use super::super::commands_tests::{FIRST_BOOT, rebooted};
use super::super::crash::{STOOD, Timing, checking};
use super::super::crash_tests::{Cycle, fill, tagged, tenure_over, untouched};
use super::super::instants::{Given, LISTED, line};
use super::super::owner_tests::{Doubled, shape};
use super::super::successor::{Report, Row};
use super::checks_tests::{OTHER, restated, untried};
use super::commands::{overwrite, pending, readback, succeeding, successor};
use super::desk::Armed;
use super::disk::{Kept, Recorder};
use super::disk_tests::{
    CONFLICT, FIRST, Handle, LANDED, OWN, SESSION, STEPPED_US, armed, asks, asks_as, digest,
    lacking, passed, picked, roomy, served, stepped, turn, turned,
};
use super::fence::{Command, Fence, Issuer, Kind};
use super::form::{Form, Taker, lodged};
use super::form_tests::{accepted, enters};
use super::records::{ASK, Act, Of, Overwrite, Pending, Raw, Readback, Reread};
use super::verdict::{Taken, Taking};
use crate::bind::authority_tests::{Setup, owner_setup};
use crate::failover::evidence::{Pair, Registrant};
use crate::failover::fresh::tests::own as issued;
use crate::storage::gate_fixture::{encode_report, foreign, limits, own};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{
    Buffer, BufferArena, CommandToken, DeviceStatus, Disk, DmaRange, Fenced, PoolKind, ReportError,
    ReservationCommand, SubmitRefusal,
};

fn row(pair: Pair, holder: bool) -> Row {
    let Issuer { host_id, key } = pair.into();
    Row {
        cntlid: 1,
        holder,
        host_id,
        key,
    }
}

fn command(kind: Kind, keys: (Option<Pair>, Option<Pair>), rows: Option<Vec<Row>>) -> Command {
    let key = |pair: Option<Pair>| pair.map(|pair| pair.key.encode());
    Command {
        kind,
        issuer: own().into(),
        current: key(keys.0),
        next: key(keys.1),
        status: Some(Raw::Nvme(0)),
        report: rows.map(|rows| Report {
            generation: 7,
            reservation: 2,
            rows,
        }),
    }
}

/// A restart's fence: a Report that shows the own pair holding, the Preempt-and-Abort that names the own key, and a
/// Report that shows the own pair alone holding.
fn restart() -> Vec<Command> {
    let report = || command(Kind::Report, (None, None), Some(vec![row(own(), true)]));
    let preempt = command(Kind::PreemptAndAbort, (Some(own()), Some(own())), None);
    vec![report(), preempt, report()]
}

fn fence(commands: Vec<Command>) -> Fence {
    Fence {
        of: Of {
            form: FORM,
            run: RUN.to_owned(),
            cycle: CYCLE,
            ordinal: 2,
            started: String::new(),
            session: SESSION,
            ask: 1,
        },
        commands,
        serving: 0,
        lost: None,
    }
}

/// Each row takes one thing from a restart's fence, and the refusal names what the fence then lacks, with the first
/// command that did not succeed. A rule that read the preempt's presence alone, any command with a listing, any Report
/// in the place of the nearest, any holder or the pair that the record itself names would pass one of them, and so would
/// one that read a registrant's key by another rule than the product's codec. A refused
/// command ahead of a whole sequence and a registrant that holds nothing are none of them. Of two own preempts that
/// succeeded the last one is judged: a rule that read the first would pass the second pair of rows the other way round.
#[test]
fn a_fence_is_a_result_only_with_an_own_preempt_that_succeeded_between_two_reports_of_the_own_hold()
{
    let judged = |change: &dyn Fn(&mut Vec<Command>)| {
        let mut commands = restart();
        change(&mut commands);
        fence(commands).preempted(own())
    };
    let refused = |what: &str| Err(format!("the fence of start 2 holds no {what}"));
    let acquire = |status: Raw| Command {
        status: Some(status),
        ..command(Kind::Acquire, (Some(own()), None), None)
    };
    let report = |rows: Vec<Row>| command(Kind::Report, (None, None), Some(rows));
    assert_eq!(judged(&|_| ()), Ok(()));
    // An NVMe word of success with its phase bit set is a success.
    assert_eq!(judged(&|all| all[1].status = Some(Raw::Nvme(1))), Ok(()));
    let ahead = |all: &mut Vec<Command>| all.insert(0, acquire(Raw::Nvme(0x83 << 1)));
    assert_eq!(
        judged(&ahead),
        Ok(()),
        "a refused command ahead of the sequence"
    );
    for at in [0, 2] {
        let with_another = |all: &mut Vec<Command>| {
            let registrant = row(foreign(), false);
            all[at].report.as_mut().unwrap().rows.push(registrant);
        };
        assert_eq!(
            judged(&with_another),
            Ok(()),
            "a registrant that holds nothing"
        );
    }
    let preempt = "Preempt-and-Abort that names the own key and succeeded";
    assert_eq!(judged(&|all| drop(all.remove(1))), refused(preempt));
    let ended = |what: &str, at: usize, kind: &str, how: &str| {
        refused(&format!(
            "{what}: its command {at}, {kind}, ended with {how}"
        ))
    };
    for (status, how) in [
        (Some(Raw::Nvme(262)), "Nvme(262)"),
        (Some(Raw::Kernel(0)), "Kernel(0)"),
        (Some(Raw::Kernel(16)), "Kernel(16)"),
        (Some(Raw::Unsent), "Unsent"),
        (None, "no terminal"),
    ] {
        let given = judged(&|all| all[1].status = status);
        assert_eq!(given, ended(preempt, 2, "PreemptAndAbort", how));
    }
    let another = |all: &mut Vec<Command>| all[1].next = Some(foreign().key.encode());
    assert_eq!(judged(&another), refused(preempt));
    let plain = |all: &mut Vec<Command>| all[1].kind = Kind::PreemptEnded;
    assert_eq!(judged(&plain), refused(preempt));
    let of_another = |all: &mut Vec<Command>| all[1].issuer = foreign().into();
    assert_eq!(judged(&of_another), refused(preempt));
    // The whole record of another pair agrees with itself and is no fence of this host's pair.
    let other = |all: &mut Vec<Command>| {
        for command in all {
            command.issuer = foreign().into();
            command.current = command.current.map(|_| foreign().key.encode());
            command.next = command.next.map(|_| foreign().key.encode());
            if let Some(report) = &mut command.report {
                report.rows = vec![row(foreign(), true)];
            }
        }
    };
    assert_eq!(judged(&other), refused(preempt));
    let ahead = "Report ahead of its Preempt-and-Abort that shows the own pair alone holding";
    let behind = "last Report that shows the own pair alone holding";
    assert_eq!(judged(&|all| drop(all.remove(0))), refused(ahead));
    assert_eq!(judged(&|all| drop(all.pop())), refused(behind));
    // The listing that the last Report brought does not serve from the preempt's own place.
    let moved = |all: &mut Vec<Command>| all[1].report = all.pop().unwrap().report;
    assert_eq!(judged(&moved), refused(behind));
    let keyed = |key: u64| Row {
        key,
        ..row(foreign(), false)
    };
    let changes: [&dyn Fn(&mut Report); 14] = [
        &|report| {
            let third = Row {
                host_id: hex(&[7; 16]),
                ..keyed(foreign().key.encode() + 1)
            };
            report.rows.extend([row(foreign(), false), third]);
        },
        &|report| report.rows.push(keyed(0)),
        // An epoch half of 0, an incarnation half of 0, and an incarnation half of the reserved value.
        &|report| report.rows.push(keyed(1)),
        &|report| report.rows.push(keyed(2 << 32)),
        &|report| report.rows.push(keyed((2 << 32) | 0xFFFF_FFFF)),
        &|report| {
            report.rows.push(Row {
                host_id: hex(&[0; 16]),
                ..row(foreign(), false)
            })
        },
        &|report| report.reservation = 1,
        &|report| report.rows[0].holder = false,
        &|report| report.rows[0].host_id = hex(&[2; 16]),
        &|report| report.rows[0].key += 1,
        &|report| report.rows.push(row(foreign(), true)),
        &|report| report.rows.push(row(own(), false)),
        &|report| {
            let key = own().key.encode() + 1;
            report.rows.push(Row {
                key,
                ..row(own(), false)
            });
        },
        &|report| report.rows.clear(),
    ];
    for (at, what) in [(0, ahead), (2, behind)] {
        for (row, change) in changes.iter().enumerate() {
            let changed = |all: &mut Vec<Command>| change(all[at].report.as_mut().unwrap());
            assert_eq!(judged(&changed), refused(what), "row {row} of command {at}");
        }
        let unread = |all: &mut Vec<Command>| all[at].report = None;
        assert_eq!(judged(&unread), refused(what));
        let mistaken = |all: &mut Vec<Command>| all[at].kind = Kind::Register;
        assert_eq!(judged(&mistaken), refused(what));
        let attributed = |all: &mut Vec<Command>| {
            all[at].issuer = foreign().into();
            all[at].report.as_mut().unwrap().rows = vec![row(foreign(), true)];
        };
        assert_eq!(judged(&attributed), refused(what));
        for (status, how) in [(Raw::Nvme(262), "Nvme(262)"), (Raw::Kernel(0), "Kernel(0)")] {
            let given = judged(&|all| all[at].status = Some(status));
            assert_eq!(given, ended(what, at + 1, "Report", how));
        }
    }
    // The nearest Report on each side decides, whatever another one shows.
    let (whole, gone) = (vec![row(own(), true)], vec![row(foreign(), true)]);
    for (at, what) in [(1, ahead), (3, behind)] {
        let nearer = |rows: &Vec<Row>| judged(&|all| all.insert(at, report(rows.clone())));
        assert_eq!([nearer(&gone), nearer(&whole)], [refused(what), Ok(())]);
        let recovers = |all: &mut Vec<Command>| {
            all[at - 1].report.as_mut().unwrap().rows = gone.clone();
            all.insert(at, report(whole.clone()));
        };
        assert_eq!(judged(&recovers), Ok(()));
        let failed = |all: &mut Vec<Command>| {
            let status = Some(Raw::Nvme(262));
            let failed = command(Kind::Report, (None, None), None);
            all.insert(at, Command { status, ..failed });
        };
        assert_eq!(judged(&failed), ended(what, at + 1, "Report", "Nvme(262)"));
    }
    // Two own preempts that succeeded, each with a Report ahead of it: the last one stands between the Reports that
    // decide, whatever the Report ahead of the first one shows.
    let twice = |first: &Vec<Row>, second: &Vec<Row>| {
        judged(&|all| {
            all[0] = report(first.clone());
            all[2] = report(second.clone());
            all.extend(restart().into_iter().skip(1));
        })
    };
    assert_eq!(
        [twice(&gone, &whole), twice(&whole, &gone)],
        [Ok(()), refused(ahead)]
    );
}

/// A Report shorter than its header of 64 bytes, or than the rows it declares, does not read. One that lists nothing
/// reads as an empty listing.
#[test]
fn a_report_reads_only_where_its_header_and_each_declared_row_are_whole() {
    let registrant = Registrant {
        cntlid: 1,
        holder: true,
        pair: own(),
    };
    let mut bytes = encode_report(2, &[registrant]);
    bytes[..4].copy_from_slice(&[4, 3, 2, 1]);
    let read = Report::of(&bytes).unwrap();
    assert_eq!((read.generation, read.reservation), (0x0102_0304, 2));
    assert_eq!(read.rows, [row(own(), true)]);
    assert_eq!(Report::of(&bytes[..127]), None);
    let empty = encode_report(0, &[]);
    assert_eq!(Report::of(&empty).map(|read| read.rows), Some(Vec::new()));
    for short in [7, 63] {
        assert_eq!(Report::of(&empty[..short]), None, "{short} bytes");
    }
}

/// A disk of a case over a bare driver, with the reservation commands that the case hands it, each under a token of its
/// own. The bytes of a Report come in the buffer that it was submitted over, as the command table hands them.
struct Opens<'a> {
    setup: Setup,
    inner: Handle,
    disk: Recorder<'a, Handle>,
    issued: u64,
}

/// What the disk returns for a Report over the bare driver, which checks none.
const UNCHECKED: Result<(), ReportError> = Err(ReportError::Unchecked);
const REPORT: ReservationCommand = ReservationCommand::Report { not_before: 3 };

impl<'a> Opens<'a> {
    fn new(arena: &'a BufferArena<TestPlatform>) -> Self {
        let (setup, inner) = (owner_setup(), Handle::default());
        let desk = armed(&setup, 0);
        let disk = Recorder::new(inner.clone(), own(), desk, arena, Kept::default());
        Self {
            setup,
            inner,
            disk,
            issued: 0,
        }
    }

    /// `tries` submits `command` over `buffer` under the next token and returns the driver's answer.
    fn tries(
        &mut self,
        command: ReservationCommand,
        buffer: &Buffer<'_>,
    ) -> (CommandToken, Result<(), SubmitRefusal>) {
        self.issued += 1;
        let token = CommandToken::from_raw(self.issued << 16);
        let whole = buffer.range(4096).unwrap();
        let len = match command {
            ReservationCommand::Report { .. } => limits().report_bytes(),
            _ => 16,
        };
        let memory = DmaRange::new(whole.addr(), whole.offset(), len);
        // SAFETY: `memory` is of the command's own length inside a buffer that the case keeps to the command's end, no
        // other outstanding command has `token`, and the driver reads and writes no memory for a reservation command.
        let submitted = unsafe { self.disk.submit_reservation(token, command, memory) };
        (token, submitted)
    }

    fn submits(&mut self, command: ReservationCommand, buffer: &Buffer<'_>) -> CommandToken {
        let (token, submitted) = self.tries(command, buffer);
        submitted.unwrap();
        token
    }

    fn ran(&mut self, command: ReservationCommand, buffer: &Buffer<'_>, status: DeviceStatus) {
        let token = self.submits(command, buffer);
        self.inner.ends(token, status);
        assert_eq!(picked(&mut self.disk, 8).len(), 1);
    }

    /// `reads` hands the disk `report` in `buffer`, as behind the terminal of the Report submitted over it.
    fn reads(&self, buffer: &mut Buffer<'_>, report: &[u8]) {
        let bytes = &mut buffer.bytes_mut()[..limits().report_bytes() as usize];
        bytes.fill(0);
        bytes[..report.len()].copy_from_slice(report);
        assert_eq!(self.disk.check_reservation_report(bytes), UNCHECKED);
    }

    fn reported(&mut self, buffer: &mut Buffer<'_>, report: &[u8]) {
        self.ran(REPORT, buffer, LANDED);
        self.reads(buffer, report);
    }

    /// `states` asks the disk for its fence and returns the record.
    fn states(&mut self, ask: u64) -> Value {
        let dir = self.setup.state.as_path();
        let read = || state::read(dir, &record_name("fence", 1)).unwrap();
        asks(dir, ask, Act::Fence);
        turn(&self.disk.desk);
        let before = read();
        picked(&mut self.disk, 8);
        assert_eq!(read(), before, "a pick publishes no record");
        turn(&self.disk.desk);
        serde_json::from_str(&read().unwrap()).unwrap()
    }
}

/// The bytes of a Report of the generation `generation` and the reservation's type `kind`, with one registrant.
pub(super) fn listing(generation: u32, kind: u8, (pair, holder): (Pair, bool)) -> Vec<u8> {
    let registrant = Registrant {
        cntlid: 1,
        holder,
        pair,
    };
    let mut bytes = encode_report(kind, &[registrant]);
    bytes[..4].copy_from_slice(&generation.to_le_bytes());
    bytes
}

/// What a record states for a Report of [`listing`].
pub(super) fn listed(generation: u32, kind: u8, (pair, holder): (Pair, bool)) -> Value {
    json!({"generation": generation, "type": kind, "rows": [row(pair, holder)]})
}

/// What a record states for a command of the own pair.
fn noted(kind: &str, keys: [Option<u64>; 2], status: Option<u16>, report: Value) -> Value {
    let status = status.map(|status| json!({"nvme": status}));
    json!({
        "kind": kind, "issuer": {"host_id": "01".repeat(16), "key": own().key.encode()},
        "current": keys[0], "next": keys[1], "status": status, "report": report,
    })
}

/// The disk states each reservation command of the open in its order, with the keys of its payload and its raw
/// status, gives each Report that succeeded its rows, and counts a Report behind the gate pass as a serving one.
/// The first of those that does not show the own pair holding, in a listing under the owner's limits, stands under
/// `lost` and no later one replaces it, not one that lists the own pair no more behind one that still did. A Report of
/// the open is noted with no look at the desk, which a turn of the owner can hold.
#[test]
fn the_fence_record_holds_each_command_of_the_open_and_the_first_serving_report_with_no_own_hold() {
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut buffer = arena.acquire(PoolKind::Maintenance).unwrap();
    let mut opening = Opens::new(&arena);
    let (key, held) = (own().key, (own(), true));
    opening.ran(ReservationCommand::Register { new: key }, &buffer, LANDED);
    opening.ran(REPORT, &buffer, CONFLICT);
    opening.ran(REPORT, &buffer, LANDED);
    let desk = Rc::clone(&opening.disk.desk);
    let turning = desk.borrow_mut();
    opening.reads(&mut buffer, &listing(5, 0, (own(), false)));
    drop(turning);
    let acquire = ReservationCommand::Acquire { current: key };
    opening.ran(acquire, &buffer, LANDED);
    opening.reported(&mut buffer, &listing(6, 2, held));
    passed(&mut opening.disk);
    let key = Some(key.encode());
    let mut expected = json!({
        "form": 1, "run": RUN, "cycle": CYCLE, "ordinal": 1, "started": digest(&opening.setup.state),
        "session": SESSION, "ask": 1,
        "commands": [
            noted("register", [None, key], Some(0), Value::Null),
            noted("report", [None; 2], Some(0x83 << 1), Value::Null),
            noted("report", [None; 2], Some(0), listed(5, 0, (own(), false))),
            noted("acquire", [key, None], Some(0), Value::Null),
            noted("report", [None; 2], Some(0), listed(6, 2, held)),
        ],
        "serving": 1, "lost": null,
    });
    opening.reported(&mut buffer, &listing(6, 2, held));
    assert_eq!(opening.states(1), expected);
    expected["ask"] = json!(2);
    expected["serving"] = json!(5);
    opening.reported(&mut buffer, &listing(6, 2, held));
    // A table whose one row names no key is no listing.
    let mut unnamed = listing(6, 2, held);
    unnamed[72..80].fill(0);
    opening.reported(&mut buffer, &unnamed);
    let gone = (foreign(), true);
    opening.reported(&mut buffer, &listing(7, 2, gone));
    let at_us = STEPPED_US.get();
    opening.reported(&mut buffer, &encode_report(0, &[]));
    expected["lost"] = json!({"at_us": at_us, "report": listed(7, 2, gone)});
    assert_eq!(opening.states(2), expected);

    let mut opening = Opens::new(&arena);
    passed(&mut opening.disk);
    let displaced = (own(), false);
    opening.reported(&mut buffer, &listing(7, 2, displaced));
    let at_us = STEPPED_US.get();
    opening.reported(&mut buffer, &listing(8, 2, gone));
    let lost = json!({"at_us": at_us, "report": listed(7, 2, displaced)});
    assert_eq!(opening.states(1)["lost"], lost);
}

/// The bytes of a Report come with no token, and one pick can bring the terminals of two. Each listing stays with the
/// command whose buffer brought it, in either order of the two, beside a neighbor that failed, and also where the gate
/// passed ahead of the bytes. A buffer that another command took since brings no listing for the first.
#[test]
fn two_reports_of_one_pick_each_keep_the_listing_of_their_own_buffer() {
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut buffers = [0, 1].map(|_| arena.acquire(PoolKind::ReceiveWrite).unwrap());
    let listings = [(1, (own(), true)), (2, (foreign(), true))];
    let row = |at: usize, status: DeviceStatus, read: bool| {
        let (generation, shown) = listings[at];
        let report = if read {
            listed(generation, 2, shown)
        } else {
            Value::Null
        };
        let status = if status == LANDED { 0 } else { 0x83 << 1 };
        noted("report", [None; 2], Some(status), report)
    };
    for (order, statuses) in [
        ([0, 1], [LANDED; 2]),
        ([1, 0], [LANDED; 2]),
        ([0, 1], [LANDED, CONFLICT]),
        ([0, 1], [CONFLICT, LANDED]),
    ] {
        let mut opening = Opens::new(&arena);
        let tokens = [0, 1].map(|at: usize| opening.submits(REPORT, &buffers[at]));
        for at in order {
            opening.inner.ends(tokens[at], statuses[at]);
        }
        assert_eq!(picked(&mut opening.disk, 8).len(), 2);
        passed(&mut opening.disk);
        for at in order.into_iter().filter(|&at| statuses[at] == LANDED) {
            let (generation, shown) = listings[at];
            opening.reads(&mut buffers[at], &listing(generation, 2, shown));
        }
        let fence = opening.states(1);
        let rows = [0, 1].map(|at: usize| row(at, statuses[at], statuses[at] == LANDED));
        assert_eq!(fence["commands"], json!(rows), "{order:?} {statuses:?}");
        assert_eq!(fence["serving"], 0, "{order:?} {statuses:?}");
    }
    let mut opening = Opens::new(&arena);
    opening.ran(REPORT, &buffers[0], CONFLICT);
    passed(&mut opening.disk);
    opening.reported(&mut buffers[0], &listing(1, 2, (own(), true)));
    let fence = opening.states(1);
    assert_eq!(fence["commands"], json!([row(0, CONFLICT, false)]));
    assert_eq!(fence["serving"], 1, "a serving Report over the same buffer");
}

/// The fence of a takeover from a former that serves: a Report of the former's hold, the own Register, the
/// Preempt-and-Abort that names the former's key, and a Report of the own hold alone. Each row takes one thing from it. A
/// rule that read a restart's preempt, a preempt of any key or of a host with no registration, any holder ahead of it or
/// a former that stays registered behind it would pass one of them, and so would one that took a second change of the
/// reservation between the two Reports. A first Report that lists the own pair already needs
/// no Register. The sequence of a restart is none of this rule's, and this one none of a restart's.
#[test]
fn a_takeover_s_fence_names_the_former_s_key_between_its_hold_and_its_loss() {
    let whole = || {
        let report = |rows| command(Kind::Report, (None, None), Some(rows));
        vec![
            report(vec![row(foreign(), true)]),
            command(Kind::Register, (None, Some(own())), None),
            command(Kind::PreemptAndAbort, (Some(own()), Some(foreign())), None),
            report(vec![row(own(), true)]),
        ]
    };
    let former = Issuer::from(foreign());
    let judged = |change: &dyn Fn(&mut Vec<Command>)| {
        let mut commands = whole();
        change(&mut commands);
        fence(commands).took(own(), &former)
    };
    let refused = |what: &str| Err(format!("the fence of start 2 holds no {what}"));
    assert_eq!(judged(&|_| ()), Ok(()));
    let preempt = "Preempt-and-Abort that names the former's key and succeeded";
    let ahead = "Report ahead of its Preempt-and-Abort that shows the former's pair alone holding";
    let behind = "last Report that shows the own pair alone holding";
    let left = "last Report with no registration of the former";
    let unregistered = "registration of the own pair ahead of its Preempt-and-Abort";
    assert_eq!(judged(&|all| drop(all.remove(2))), refused(preempt));
    let conflicted = |all: &mut Vec<Command>| all[2].status = Some(Raw::Nvme(262));
    let how = ": its command 3, PreemptAndAbort, ended with Nvme(262)";
    assert_eq!(judged(&conflicted), refused(&format!("{preempt}{how}")));
    type Change<'c> = &'c dyn Fn(&mut Vec<Command>);
    let failed = |all: &mut Vec<Command>| all[1].status = Some(Raw::Nvme(262));
    let how = ": its command 2, Register, ended with Nvme(262)";
    assert_eq!(judged(&failed), refused(&format!("{unregistered}{how}")));
    let changes: [(Change<'_>, &str); 19] = [
        (&|all| drop(all.remove(1)), unregistered),
        (&|all| all[1].report = all[0].report.clone(), unregistered),
        (
            &|all| all[1].current = Some(own().key.encode()),
            unregistered,
        ),
        (
            &|all| all[1].next = Some(foreign().key.encode()),
            unregistered,
        ),
        (&|all| all[1].issuer = foreign().into(), unregistered),
        (&|all| all.swap(0, 1), unregistered),
        (&|all| all[2].next = Some(own().key.encode()), preempt),
        (
            &|all| all[2].current = Some(foreign().key.encode()),
            preempt,
        ),
        (&|all| all[2].issuer = foreign().into(), preempt),
        (&|all| all[2].kind = Kind::PreemptEnded, preempt),
        (&|all| drop(all.remove(0)), ahead),
        (
            &|all| all[0].report.as_mut().unwrap().rows[0].holder = false,
            ahead,
        ),
        (
            &|all| all[0].report.as_mut().unwrap().rows = vec![row(own(), true)],
            ahead,
        ),
        (&|all| all[0].issuer = foreign().into(), ahead),
        (&|all| drop(all.pop()), behind),
        (
            &|all| all[3].report.as_mut().unwrap().rows = vec![row(foreign(), true)],
            behind,
        ),
        (
            &|all| {
                all[3]
                    .report
                    .as_mut()
                    .unwrap()
                    .rows
                    .push(row(foreign(), false))
            },
            left,
        ),
        (
            &|all| {
                let host_id = hex(&[7; 16]);
                let moved = Row {
                    host_id,
                    ..row(foreign(), false)
                };
                all[3].report.as_mut().unwrap().rows.push(moved);
            },
            left,
        ),
        (
            &|all| {
                let rekeyed = Row {
                    key: (3 << 32) | 3,
                    ..row(foreign(), false)
                };
                all[3].report.as_mut().unwrap().rows.push(rekeyed);
            },
            left,
        ),
    ];
    for (at, (change, what)) in changes.into_iter().enumerate() {
        assert_eq!(judged(change), refused(what), "row {at}");
    }
    // Another granted change of the reservation on either side of the preempt is none of a takeover's, and one that the
    // device refused changed nothing. One with no terminal, or with a status that is no answer to such a command, may have
    // been granted.
    let others = [
        (Kind::Acquire, (Some(own()), None)),
        (Kind::PreemptAndAbort, (Some(own()), Some(own()))),
        (Kind::PreemptEnded, (Some(own()), Some(foreign()))),
        (Kind::Register, (Some(own()), Some(own()))),
    ];
    for (kind, keys) in others {
        for at in [2, 3] {
            let beside = |status: Option<Raw>| {
                judged(&|all| {
                    let mut other = command(kind, keys, None);
                    other.status = status;
                    all.insert(at, other);
                })
            };
            let holds = |ended: &str| {
                Err(format!(
                    "the fence of start 2 holds {ended} {kind:?} beside its Preempt-and-Abort between the two Reports"
                ))
            };
            let granted = beside(Some(Raw::Nvme(0)));
            assert_eq!(granted, holds("a granted"), "{kind:?} at {at}");
            for unanswered in [None, Some(Raw::Kernel(0)), Some(Raw::Unsent)] {
                let judged = beside(unanswered);
                assert_eq!(judged, holds("an unanswered"), "{kind:?} at {at}");
            }
            assert_eq!(beside(Some(Raw::Nvme(262))), Ok(()), "{kind:?} at {at}");
        }
    }
    // A registrant of a third host that holds nothing is no row of the former's.
    let third = Row {
        host_id: hex(&[7; 16]),
        key: (3 << 32) | 3,
        ..row(foreign(), false)
    };
    for at in [0, 3] {
        let beside = |all: &mut Vec<Command>| {
            all[at].report.as_mut().unwrap().rows.push(third.clone());
        };
        assert_eq!(judged(&beside), Ok(()), "command {at}");
    }
    let already = |all: &mut Vec<Command>| {
        let first = all[0].report.as_mut().unwrap();
        first.rows.push(row(own(), false));
        all.remove(1);
    };
    assert_eq!(judged(&already), Ok(()), "registered ahead of its Report");
    // A row that no driver's Report states is no evidence that the former is gone: another spelling of its host, a host
    // cut short, one that is no hexadecimal, and one key under two hosts.
    let host = "0a".repeat(16);
    let hosted = Issuer {
        host_id: host.clone(),
        key: foreign().key.encode(),
    };
    let named = |host_id: &str| Row {
        host_id: host_id.to_owned(),
        key: (3 << 32) | 3,
        ..row(foreign(), false)
    };
    let spelled = |rows: &[Row]| {
        let mut report = whole()[3].report.clone().unwrap();
        report.rows = rows.to_vec();
        report.lists_none_of(&hosted)
    };
    assert!(spelled(&[row(own(), true), named(&"0b".repeat(16))]));
    for other in [host.to_uppercase(), host[..30].to_owned(), "zz".repeat(16)] {
        assert!(!spelled(&[row(own(), true), named(&other)]), "{other}");
    }
    let shared = Row {
        key: own().key.encode(),
        ..named(&"0b".repeat(16))
    };
    assert!(!spelled(&[row(own(), true), shared]));
    assert!(fence(whole()).preempted(own()).is_err());
    assert!(fence(restart()).took(own(), &former).is_err());
}

/// The open ends at the gate pass of the own pair alone: a gate of another pair, which a driver leaves without effect,
/// and a call that unwinds leave its commands noted as before. A command that the driver took ahead of an unwind is
/// noted with its later status, and one that the driver refused is not.
#[test]
fn the_open_s_commands_are_noted_until_the_own_pair_s_gate_and_through_an_unwound_submit() {
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut buffer = arena.acquire(PoolKind::Maintenance).unwrap();
    let mut opening = Opens::new(&arena);
    let shown = (own(), true);
    opening.disk.admit_medium(&Fenced::assumed_for(foreign()));
    opening.reported(&mut buffer, &listing(1, 2, shown));
    opening.inner.0.borrow_mut().gate_unwinds = true;
    let gate = AssertUnwindSafe(|| passed(&mut opening.disk));
    assert!(catch_unwind(gate).is_err());
    opening.inner.0.borrow_mut().takes = Some(0);
    let (_, refused) = opening.tries(REPORT, &buffer);
    assert!(refused.is_err());
    opening.inner.0.borrow_mut().takes = None;
    opening.inner.0.borrow_mut().unwinds = true;
    let acquire = ReservationCommand::Acquire { current: own().key };
    let submit = AssertUnwindSafe(|| opening.tries(acquire, &buffer));
    assert!(catch_unwind(submit).is_err());
    let token = CommandToken::from_raw(opening.issued << 16);
    opening.inner.ends(token, LANDED);
    assert_eq!(picked(&mut opening.disk, 8).len(), 1);
    opening.reported(&mut buffer, &listing(2, 2, shown));
    passed(&mut opening.disk);
    opening.reported(&mut buffer, &listing(3, 2, shown));
    let fence = opening.states(1);
    let expected = [
        noted("report", [None; 2], Some(0), listed(1, 2, shown)),
        noted(
            "acquire",
            [Some(own().key.encode()), None],
            Some(0),
            Value::Null,
        ),
        noted("report", [None; 2], Some(0), listed(2, 2, shown)),
    ];
    assert_eq!(fence["commands"], json!(expected));
    assert_eq!(fence["serving"], 1);
}

/// What a command of a tenure gave: its exit and its output.
pub(super) type Run = (i32, String);

pub(super) fn ran(command: impl FnOnce(Timing<'_>, &mut Vec<u8>) -> i32) -> Run {
    let mut out = Vec::new();
    let timing: Timing<'_> = (&mut clock_us, &mut |pause| std::thread::sleep(pause));
    let exit = command(timing, &mut out);
    (exit, String::from_utf8(out).unwrap())
}

fn succeeded(exercise: &Exercise) -> Run {
    ran(|timing, out| successor(exercise, (own_euid(), Form::Own), issued(), timing, out))
}

/// What a form that is added later answers on its taking start until its own change names it: it runs on no second
/// host, and it may not open cold.
const LATER: Taker = Taker {
    second: false,
    cold: false,
};

/// The open record `text` as an owner that opened cold states it.
fn cold(text: &str) -> Option<String> {
    let mut record: Value = serde_json::from_str(text).unwrap();
    (record["open"], record["reason_code"]) = ("cold".into(), "opened cold".into());
    for member in ["load", "warm_reads_peak"] {
        if record.get(member).is_some() {
            record[member] = Value::Null;
        }
    }
    Some(format!("{record}\n"))
}

/// `reread` runs `overwrite` and then `readback`, with no wait, on the serving tenure of the form `self`, and returns
/// the two exits.
fn reread(exercise: &Exercise) -> [i32; 2] {
    let by = (own_euid(), Form::Own);
    let written = ran(|timing, out| overwrite(exercise, by, shape().bytes, timing, out));
    let read = ran(|timing, out| readback(exercise, by, (shape().bytes, 0), timing, out));
    [written.0, read.0]
}

/// What a check of the form `form` is given over the rig of these cases, whose tenures issue their commands as
/// [`issued`].
fn given_by(form: Form) -> Taking {
    Taking {
        form,
        bound: shape().bytes,
        own: issued(),
    }
}

/// `checked` runs the gated check of start `ordinal` in `arm` and returns its exit, the `RESULT` it printed and the
/// report that stands behind it. A verdict is one `RESULT` line with one `CLOCK` line behind it, and a check with none
/// prints nothing.
fn checked(exercise: &Exercise, arm: Arm, taking: Option<Form>, ordinal: u64) -> Checked {
    reaching(exercise, arm, taking, ordinal).0
}

/// `reaching` is [`checked`] with whether the check reached a seam of the standing check: the look for a listening
/// owner or the connection. A check that ends ahead of the standing check reaches neither, so it asks the owner for
/// nothing and appends no row.
fn reaching(exercise: &Exercise, arm: Arm, taking: Option<Form>, ordinal: u64) -> (Checked, bool) {
    let mut exercise = exercise.clone();
    exercise.arm = arm;
    let dir = exercise.base.state.clone();
    let seen = Seen {
        boot: None,
        host_time: false,
    };
    let reached = Cell::new(false);
    let listening = |dir: &Path| {
        reached.set(true);
        commands::answering(dir)
    };
    let connect = |exercise: &Exercise, pattern: &Pattern, opening: &Opening| {
        reached.set(true);
        commands::remote(exercise, pattern, opening)
    };
    let seams = (listening, connect);
    let mut out = Vec::new();
    let by = (own_euid(), taking.map(given_by));
    let exit = checking(exercise, by, &seen, seams, &mut clock_us, &mut out);
    let report = state::read(&dir, &record_name("check", ordinal)).unwrap();
    let out = String::from_utf8(out).unwrap();
    let result = tagged(&out, "RESULT");
    let lines = out.lines().filter(|line| !line.is_empty());
    let tags: Vec<_> = lines.map(|line| line.split(' ').next()).collect();
    let lines = [Some("RESULT"), Some("CLOCK")];
    let expected = if exit == 0 { &lines[..] } else { &[] };
    assert_eq!((tags.as_slice(), result.is_some()), (expected, exit == 0));
    let report = report.map_or(Value::Null, |text| serde_json::from_str(&text).unwrap());
    ((exit, result, report), reached.get())
}

type Checked = (i32, Option<Value>, Value);

pub(super) fn standing(dir: &Path, kind: &str, ordinal: u64) -> Option<Value> {
    let text = state::read(dir, &record_name(kind, ordinal)).unwrap();
    text.map(|text| serde_json::from_str(&text).unwrap())
}

/// `without` runs `act` while the record of `kind` stands as `change` leaves it, or gone for a null value, and puts
/// the record back behind it.
pub(super) fn without<T>(
    dir: &Path,
    (kind, ordinal): (&str, u64),
    change: &dyn Fn(&str) -> Option<String>,
    act: impl FnOnce() -> T,
) -> T {
    let name = record_name(kind, ordinal);
    let stood = state::read(dir, &name).unwrap().expect("the record");
    match change(&stood) {
        Some(text) => state::publish(dir, &name, text.as_bytes()).unwrap(),
        None => std::fs::remove_file(dir.join(&name)).unwrap(),
    }
    let done = act();
    state::publish(dir, &name, stood.as_bytes()).unwrap();
    done
}

/// `unequal` is the record `text` with another byte read in its first extent.
pub(super) fn unequal(text: &str) -> Option<String> {
    let row = |row: &mut Reread| (row.equal, row.differs) = (false, Some(OTHER));
    if let Ok(mut record) = serde_json::from_str::<Overwrite>(text) {
        row(&mut record.extents[0].read);
        return Some(line(&record));
    }
    let mut record: Readback = serde_json::from_str(text).unwrap();
    row(&mut record.extents[0]);
    Some(line(&record))
}

/// `closing` has a disk of the start 1 write the closing record of a stream of which its driver took the first `taken`
/// writes and refused each other one, over `cycle`'s own directory, and returns it. With fewer than four the disk never
/// had a write out on each extent, so no `pending` prints a line for that stream. The ask and the record that stood there
/// stand again behind it.
fn closing(cycle: &Cycle, taken: usize) -> String {
    let (dir, session) = (cycle.dir(), cycle.ledger().lines[0].session);
    let arena = shape().arena(TestPlatform::heap(4096));
    let inner = Handle::default();
    inner.0.borrow_mut().takes = Some(taken);
    let desk = served(Armed {
        dir: dir.to_owned(),
        base: cycle.base().clone(),
        ordinal: 1,
        form: Form::Own,
        former: true,
        ends: FIRST,
        clock: stepped,
        patience_us: 0,
    });
    let mut disk = Recorder::new(inner.clone(), own(), desk, &arena, Kept::default());
    let gone = |_: &str| None;
    without(dir, (ASK, 1), &gone, || {
        without(dir, ("pending", 1), &gone, || {
            asks_as(dir, 1, session, Act::Pending);
            passed(&mut disk);
            turned(&mut disk, 8);
            assert_eq!(inner.own(0).len(), taken);
            assert_eq!(standing(dir, "pending", 1).is_some(), taken == 4);
            drop(disk.returned());
            let closing = state::read(dir, &record_name("pending", 1)).unwrap();
            assert!(!standing(dir, "pending", 1).unwrap()["ended"].is_null());
            closing.expect("the closing record")
        })
    })
}

/// `left` is the pending record `text` with its stream's end stated anew: four writes submitted, `outstanding` of them
/// with no terminal, and each row of `terminals` a status with the count of the writes that ended with it.
fn left(text: &str, terminals: &[(DeviceStatus, u64)], outstanding: u64) -> Option<String> {
    use super::records::{Ended, Terminals};
    let mut record: Pending = serde_json::from_str(text).unwrap();
    let terminals = terminals.iter().map(|&(status, count)| Terminals {
        status: status.into(),
        count,
    });
    record.ended = Some(Ended {
        submitted: 4,
        terminals: terminals.collect(),
        outstanding,
    });
    Some(line(&record))
}

/// A cycle of the form `self`: the former fills, keeps its writes out and is killed, and the same host starts again.
/// The first tenure preempted nothing, so its `successor` prints no line. The restart's prints its fence, and the
/// check is a result whose one report holds the records. In the tenure of the restart each record is then taken
/// away or changed in turn: the arm `event` withholds the result or fails it by the record's own rule. The arm
/// `control` fails it by the same rule for an unequal extent, and keeps the standing verdict beside each other change, a
/// refused record among them, with no refusal in its report. A pending record of the restart itself stands all along and
/// takes the former's place in none of them. A closing record that the disk left for a stream of three writes or of none
/// takes it no more, and one of a stream that had four out at a pick does only where it shows a write of the former
/// at its end: one that the end found out, or one that ended with a status that deposes. A stream whose four writes
/// all landed, or of which one failed with another status, shows none. A rule that read `together` alone, or that took
/// any failed write for a deposed one, would pass one of the two. With no readback record of the restart the arm
/// `event` withholds the result by that record's name: the standing verdict alone shows no read of the named extents.
/// A failed record of an earlier start, of either
/// kind, fails the later start's check, and a verdict that a standing rule failed keeps that rule beside one in both
/// arms. A record that is no evidence, of another session, short of an extent or of a member, unreadable or gone behind
/// its listing, withholds the result by its name, and leaves a failure that another record proves as it is. So does one
/// that states another start record than the one at its ordinal, for each kind, also where a later launch's start record
/// took that name, and one whose start record is gone or does not read, which other readers of the check refuse ahead of
/// these rules. A readback of any start that began ahead of its asked wait withholds it too, where no extent of it
/// differs. So does one that names another overwrite than its start's standing one, behind a further overwrite, with no
/// overwrite record, and beside another start's of that number; a further readback behind the further overwrite mends
/// the cycle.
#[test]
fn an_armed_check_is_a_result_only_behind_the_restart_s_fence_and_fails_by_the_extents_that_differ()
{
    // The rows below that the arm `event` withholds. It judges the last five.
    const WITHHELD: usize = 33;
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, mut doubled) = (roomy(&arena), Doubled::new());
    let gone = |_: &str| None;
    let commands = |kill: &AtomicBool| {
        assert_eq!(fill(exercise, &OWN), (0, String::new()));
        let unmade = succeeded(exercise);
        assert_eq!(
            standing(dir, ASK, 1),
            None,
            "a first start asks for no fence"
        );
        // An owner that states its form behind the check's first look is found at the start that the check judged.
        let stated = state::read(dir, &record_name("takeover", 1))
            .unwrap()
            .unwrap();
        let lodging = dir.to_owned();
        let late = without(dir, ("takeover", 1), &gone, || {
            STOOD.set(Some(Box::new(move || {
                let name = record_name("takeover", 1);
                state::publish(&lodging, &name, stated.as_bytes()).unwrap();
            })));
            checked(exercise, Arm::Event, None, 1)
        });
        assert_eq!((late.0, late.2), (2, Value::Null), "a form stated since");
        let streamed = ran(|timing, out| {
            pending(
                exercise,
                (own_euid(), Form::Own),
                shape().bytes,
                timing,
                out,
            )
        });
        kill.store(true, Ordering::Release);
        (unmade, streamed.0)
    };
    let rigs = (&mut rig, &mut doubled);
    let (former, lines, _) = tenure_over(&cycle, rigs, (1, &OWN), untouched(), commands);
    assert_eq!(lines, ((1, String::new()), 0), "{former:?}");
    let closings = [3, 0, 4].map(|taken| closing(&cycle, taken));
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    rig.grant = Some(12);
    let conflict = |text: &str| {
        let mut fence: Fence = serde_json::from_str(text).unwrap();
        let preempts = |command: &&mut Command| command.kind == Kind::PreemptAndAbort;
        let preempt = fence.commands.iter_mut().find(preempts);
        preempt.expect("the restart's preempt").status = Some(Raw::Nvme(0x83 << 1));
        Some(line(&fence))
    };
    let commands = |_: &AtomicBool| {
        // The restart's form record alone is lost, ahead of any record of its disk: the former's shows the form, and
        // the check ends ahead of the standing check.
        let lost = || reaching(exercise, Arm::Event, None, 2);
        let (lost, reached) = without(dir, ("takeover", 2), &gone, lost);
        assert_eq!(
            (lost.0, lost.2, reached),
            (2, Value::Null, false),
            "a lost form record"
        );
        // A form that is added later answers neither question on its taking start, so that start is held to a warm open
        // ahead of the choice of the fence's road: over a restart whose open record says cold its `successor` asks the disk
        // for nothing. One that chose the road first would take the restart's road here and print the fence.
        let by_later = |timing: Timing<'_>, out: &mut Vec<u8>| {
            let by = ((own_euid(), Form::Own), LATER);
            succeeding(exercise, by, issued(), timing, out)
        };
        let unasked = without(dir, ("open", 2), &cold, || ran(by_later));
        assert_eq!(unasked, (1, String::new()), "a later form's cold open");
        let asked = [ASK, "fence"].map(|kind| standing(dir, kind, 2));
        assert_eq!(asked, [None, None], "no ask and no fence");
        let first = succeeded(exercise);
        assert_eq!(first.0, 0, "{first:?} {:?}", standing(dir, "fence", 2));
        std::fs::remove_file(dir.join(record_name(ASK, 2))).unwrap();
        let fenced = succeeded(exercise);
        let number = tagged(&fenced.1, "SUCCESSOR").map(|fence| fence["ask"].clone());
        assert_eq!(number, Some(json!(2)), "an ask above the fence that stands");
        let writes = || {
            ran(|timing, out| {
                overwrite(
                    exercise,
                    (own_euid(), Form::Own),
                    shape().bytes,
                    timing,
                    out,
                )
            })
        };
        let reads = || {
            ran(|timing, out| {
                readback(
                    exercise,
                    (own_euid(), Form::Own),
                    (shape().bytes, 0),
                    timing,
                    out,
                )
            })
        };
        let once = [writes().0, reads().0, writes().0];
        // The readback stands behind the first overwrite, and the record of the second one took that one's place.
        let behind = checked(exercise, Arm::Event, OWN.takeover, 2);
        let reread = reads();
        assert_eq!((fenced.0, once, reread.0), (0, [0; 3], 0), "{fenced:?}");
        let session = |kind: &str, ordinal| {
            let record = standing(dir, kind, ordinal).expect("the record");
            format!("\"session\":{}", record["session"])
        };
        let sessions = [session("pending", 1), session("fence", 2)];
        assert_ne!(sessions[0], sessions[1]);
        let started = |kind: &str, ordinal| {
            let record = standing(dir, kind, ordinal).expect("the record");
            format!("\"started\":{}", record["started"])
        };
        let digests = [started("pending", 1), started("fence", 2)];
        assert_ne!(digests[0], digests[1]);
        let as_start = |text: String, from: usize, to: usize| {
            let ordinals = [from, to].map(|ordinal| format!("\"ordinal\":{ordinal}"));
            let text = text.replacen(&ordinals[0], &ordinals[1], 1);
            let text = text.replacen(&digests[from - 1], &digests[to - 1], 1);
            let text = text.replacen(&sessions[from - 1], &sessions[to - 1], 1);
            match serde_json::from_str::<Overwrite>(&text) {
                Ok(record) => line(&restated(record)),
                Err(_) => text,
            }
        };
        let another = |text: &str| {
            let stated = sessions
                .iter()
                .find(|session| text.contains(*session))
                .unwrap();
            Some(text.replacen(stated, &format!("{stated}0"), 1))
        };
        let laid = |kind: &str, ordinal: u64, text: String| {
            state::publish(dir, &record_name(kind, ordinal), text.as_bytes()).unwrap();
        };
        let text = |kind: &str, ordinal| state::read(dir, &record_name(kind, ordinal)).unwrap();
        laid("pending", 2, as_start(text("pending", 1).unwrap(), 1, 2));
        let check = |arm| checked(exercise, arm, OWN.takeover, 2);
        let whole = check(Arm::Event);
        let ((unworded, ..), reached) = reaching(exercise, Arm::Event, None, 2);
        assert_eq!(
            (unworded, reached),
            (2, false),
            "a check with no word ends ahead of the standing check"
        );
        type Change<'c> = &'c dyn Fn(&str) -> Option<String>;
        let unread = |_: &str| Some("{}\n".to_owned());
        let displaced = |text: &str| Some(text.replacen(&format!("[{FIRST},"), "[0,", 1));
        let [three, none, four] = [0, 1, 2]
            .map(|at: usize| closings[at].clone())
            .map(|text| move |_: &str| Some(text.clone()));
        // The stream of four writes that were out together, as it ended: each landed; one failed with a status
        // that deposes nobody; one ended by a reservation conflict; one had no terminal.
        let failed = DeviceStatus::Nvme(0x04 << 1);
        let landed = |_: &str| left(&closings[2], &[(LANDED, 4)], 0);
        let unsound = |_: &str| left(&closings[2], &[(LANDED, 3), (failed, 1)], 0);
        let deposed = |_: &str| left(&closings[2], &[(LANDED, 3), (CONFLICT, 1)], 0);
        let out = |_: &str| left(&closings[2], &[(LANDED, 3)], 1);
        let untold = |text: &str| Some(lacking(text, "together"));
        let early = |text: &str| {
            let mut record: Readback = serde_json::from_str(text).unwrap();
            record.asked_wait_us = record.waited_us + 1;
            Some(line(&record))
        };
        let unasked = |text: &str| Some(lacking(text, "asked_wait_us"));
        let stored = |text: &str| {
            let mut record: Pending = serde_json::from_str(text).unwrap();
            record.store_files = Some(Some(Vec::new()));
            Some(line(&record))
        };
        let renamed = |text: &str| {
            let mut record: Readback = serde_json::from_str(text).unwrap();
            record.overwrite_ask += 1;
            Some(line(&record))
        };
        let further = |text: &str| {
            let mut record: Overwrite = serde_json::from_str(text).unwrap();
            record.of.ask += 2;
            Some(line(&record))
        };
        let undigested = |text: &str| {
            let mut record: Overwrite = serde_json::from_str(text).unwrap();
            record.extents[2].sha256 = record.extents[1].sha256.clone();
            Some(line(&record))
        };
        let relaunched = |text: &str| {
            let stated = digests.iter().find(|digest| text.contains(*digest));
            let zeros = format!("\"started\":\"{}\"", "0".repeat(64));
            Some(text.replacen(stated.unwrap(), &zeros, 1))
        };
        let unstarted = |text: &str| Some(lacking(text, "started"));
        let later = |_: &str| {
            let clock = (2_000_000, None, None);
            Some(start_record(&exercise.base, 1, FIRST_BOOT, clock, true))
        };
        let rows: [((&str, u64), Change<'_>); WITHHELD + 5] = [
            (("overwrite", 2), &undigested),
            (("pending", 1), &stored),
            (("fence", 2), &gone),
            (("fence", 2), &conflict),
            (("pending", 1), &gone),
            (("overwrite", 2), &unread),
            (("readback", 2), &unread),
            (("fence", 2), &unread),
            (("pending", 1), &unread),
            (("fence", 2), &another),
            (("pending", 1), &another),
            (("overwrite", 2), &another),
            (("readback", 2), &another),
            (("pending", 1), &displaced),
            (("overwrite", 2), &displaced),
            (("readback", 2), &displaced),
            (("pending", 1), &three),
            (("pending", 1), &none),
            (("pending", 1), &untold),
            (("readback", 2), &early),
            (("readback", 2), &unasked),
            (("fence", 2), &relaunched),
            (("pending", 1), &relaunched),
            (("overwrite", 2), &relaunched),
            (("readback", 2), &relaunched),
            (("fence", 2), &unstarted),
            (("start", 1), &later),
            (("readback", 2), &renamed),
            (("overwrite", 2), &further),
            (("overwrite", 2), &gone),
            (("readback", 2), &gone),
            (("pending", 1), &landed),
            (("pending", 1), &unsound),
            (("overwrite", 2), &unequal),
            (("readback", 2), &unequal),
            (("pending", 1), &four),
            (("pending", 1), &deposed),
            (("pending", 1), &out),
        ];
        let arms = [Arm::Event, Arm::Control];
        let judged =
            rows.map(|(of, change)| arms.map(|arm| without(dir, of, change, || check(arm))));
        let both = without(dir, ("overwrite", 2), &unequal, || {
            without(dir, ("readback", 2), &unequal, || check(Arm::Event))
        });
        // The takeover's rules alone, behind a standing verdict of the case.
        let ruled = |arm: Arm, ok: bool, code: &str| {
            let mut exercise = exercise.clone();
            exercise.arm = arm;
            let result = json!({"ok": ok, "reason_code": code});
            let report = json!({"result": result});
            let taken = Taken::of(&exercise, 2, given_by(Form::Own), None);
            let (_, verdict) = taken.ruled(report, Ok((result, "{}".to_owned())));
            verdict.map(|(result, _)| result["reason_code"].clone())
        };
        for arm in arms {
            let kept = || ruled(arm, false, "check:3");
            let kept = without(dir, ("overwrite", 2), &unequal, kept);
            assert_eq!(kept, Ok(json!("check:3")), "a standing failure's rule");
        }
        let warm = || ruled(Arm::Event, true, "opened warm");
        assert_eq!(warm(), Ok(json!("opened warm")));
        // The check puts the same question ahead of the fence's road. A later form behind a cold open has its verdict
        // withheld, and behind the warm one that stands it is judged as `self` is; `self` may open cold, and no rule here asks
        // how it opened.
        let judged_as = |taker: Taker| {
            let mut exercise = exercise.clone();
            exercise.arm = Arm::Event;
            let result = json!({"ok": true, "reason_code": "opened warm"});
            let report = json!({"result": result});
            let taken = Taken::by(&exercise, 2, (given_by(Form::Own), taker), None);
            let (_, verdict) = taken.ruled(report, Ok((result, "{}".to_owned())));
            verdict.map(|(result, _)| result["ok"].clone())
        };
        assert_eq!(
            judged_as(LATER),
            Ok(json!(true)),
            "a later form's warm open"
        );
        let cold_judged = without(dir, ("open", 2), &cold, || {
            [LATER, Form::Own.taker()].map(judged_as)
        });
        let why = "the open record of start 2 says cold: the start that takes the volume over in this form opens warm";
        assert_eq!(
            cold_judged,
            [Err(why.to_owned()), Ok(json!(true))],
            "a later form and `self` behind a cold open"
        );
        for change in [&unread as Change<'_>, &gone] {
            let unstarted = without(dir, ("start", 2), change, warm);
            let why = "cell-fence.2 does not state the start record that stands at its ordinal";
            assert_eq!(unstarted, Err(why.to_owned()));
        }
        let beside =
            [("overwrite", "readback"), ("readback", "overwrite")].map(|(fails, reads)| {
                without(dir, (fails, 2), &unequal, || {
                    without(dir, (reads, 2), &unread, || check(Arm::Event))
                })
            });
        let vanished = without(dir, ("readback", 2), &unequal, || {
            let name = dir.join(record_name("readback", 2));
            let leaves = move |reader: &str| {
                if reader == "readback" {
                    std::fs::remove_file(&name).unwrap();
                }
            };
            LISTED.set(Some(Box::new(leaves)));
            let given = check(Arm::Event);
            LISTED.set(None);
            given
        });
        let earlier = ["readback", "overwrite"].map(|kind| {
            let failed = unequal(&text(kind, 2).unwrap()).unwrap();
            laid(kind, 1, as_start(failed, 2, 1));
            let given = check(Arm::Event);
            std::fs::remove_file(dir.join(record_name(kind, 1))).unwrap();
            given
        });
        let differs = |text: &str| early(&unequal(text).unwrap());
        let differs = without(dir, ("readback", 2), &differs, || check(Arm::Event));
        laid(
            "readback",
            1,
            as_start(early(&text("readback", 2).unwrap()).unwrap(), 2, 1),
        );
        let before = check(Arm::Event);
        std::fs::remove_file(dir.join(record_name("readback", 1))).unwrap();
        let differs_apart = |text: &str| renamed(&unequal(text).unwrap());
        let differs_apart = without(dir, ("readback", 2), &differs_apart, || check(Arm::Event));
        laid(
            "overwrite",
            1,
            as_start(text("overwrite", 2).unwrap(), 2, 1),
        );
        let elsewhere = without(dir, ("overwrite", 2), &gone, || check(Arm::Event));
        std::fs::remove_file(dir.join(record_name("overwrite", 1))).unwrap();
        let short = (differs, before);
        let apart = (behind, differs_apart, elsewhere);
        (
            fenced.1,
            whole,
            judged,
            both,
            (earlier, beside, vanished, short, apart),
        )
    };
    let rigs = (&mut rig, &mut doubled);
    let (second, done, _) = tenure_over(&cycle, rigs, (2, &OWN), untouched(), commands);
    let (fenced, whole, judged, both, records) = done;
    let (earlier, beside, vanished, (differs, before), apart) = records;
    let (behind, differs_apart, elsewhere) = apart;
    assert_eq!(
        (second.open, &second.stopped),
        (Opened::Warm, &Stopped::Clean),
        "{second:?}"
    );
    let fence = standing(dir, "fence", 2);
    assert_eq!(tagged(&fenced, "SUCCESSOR"), fence);
    let own_key = issued().key.encode();
    let commands = fence.as_ref().unwrap()["commands"].as_array().unwrap();
    let shown = commands
        .iter()
        .map(|command| (&command["kind"], &command["status"]));
    let kinds = ["report", "preempt-and-abort", "report"].map(Value::from);
    let landed = json!({"nvme": 0});
    assert_eq!(
        shown.collect::<Vec<_>>(),
        kinds.each_ref().map(|kind| (kind, &landed))
    );
    let keys = [&commands[1]["current"], &commands[1]["next"]];
    assert_eq!(keys, [&json!(own_key); 2]);
    let (exit, result, report) = whole;
    assert_eq!(
        (exit, &result.unwrap()["ok"]),
        (0, &json!(true)),
        "{report}"
    );
    let taken = json!({
        "form": "self", "fence": fence,
        "pending": [standing(dir, "pending", 1), standing(dir, "pending", 2)],
        "overwrite": [standing(dir, "overwrite", 2)], "readback": [standing(dir, "readback", 2)],
    });
    assert_eq!(report["takeover"], taken);
    assert_eq!(report["result"]["ok"], true);
    let withheld = "withheld".to_owned();
    let read = |(exit, result, report): &Checked| {
        let printed = result.as_ref().unwrap_or(&Value::Null);
        assert_eq!(
            &report["result"], printed,
            "one report, with the verdict that was printed"
        );
        match result {
            Some(result) if result["ok"] == true => (*exit, "holds".to_owned()),
            Some(result) => (*exit, result["reason_code"].as_str().unwrap().to_owned()),
            None => (*exit, withheld.clone()),
        }
    };
    // Each row in the arm `event` and in the arm `control`.
    let mut expected = vec![[(1, "withheld"), (0, "holds")]; WITHHELD];
    expected.extend([[(0, "check:overwrite"); 2], [(0, "check:readback"); 2]]);
    expected.extend([[(0, "holds"); 2]; 3]);
    let expected: Vec<_> = expected
        .into_iter()
        .map(|arms| arms.map(|(exit, word)| (exit, word.to_owned())))
        .collect();
    let given: Vec<_> = judged
        .iter()
        .map(|arms| arms.each_ref().map(read))
        .collect();
    assert_eq!(given, expected);
    let mut control = judged.iter().map(|[_, control]| &control.2["refused"]);
    assert!(control.all(Value::is_null), "a refusal told in `control`");
    assert_eq!(read(&both), (0, "check:overwrite".to_owned()));
    for (given, rule) in earlier.iter().zip(["check:readback", "check:overwrite"]) {
        assert_eq!(
            read(given),
            (0, rule.to_owned()),
            "an earlier start's record"
        );
    }
    for (given, rule, refused) in [
        (&beside[0], "check:overwrite", "cell-readback.2"),
        (&beside[1], "check:readback", "cell-overwrite.2"),
        (&differs, "check:readback", "the readback of start 2 waited"),
        (
            &differs_apart,
            "check:readback",
            "the readback of start 2 names the overwrite",
        ),
    ] {
        assert_eq!(read(given), (0, rule.to_owned()));
        let told = given.2["refused"].as_str().unwrap();
        assert!(told.contains(refused), "{told}");
    }
    assert_eq!(read(&vanished), (1, withheld.clone()));
    assert_eq!(read(&before), (1, withheld.clone()));
    let why = before.2["no_result"].as_str().unwrap();
    assert!(why.starts_with("the readback of start 1 waited"), "{why}");
    for (given, row) in [
        (&behind, "behind a second overwrite"),
        (&elsewhere, "beside another start's overwrite"),
    ] {
        assert_eq!(read(given), (1, withheld.clone()), "{row}");
        let why = given.2["no_result"].as_str().unwrap();
        let names = "the readback of start 2 names the overwrite of ask ";
        assert!(why.starts_with(names), "{row}: {why}");
    }
    let reasons =
        std::array::from_fn::<_, WITHHELD, _>(|at| judged[at][0].2["no_result"].as_str().unwrap());
    let gone = vanished.2["no_result"].as_str().unwrap();
    assert!(gone.starts_with("cell-readback.2 was listed"), "{gone}");
    let named: [&str; WITHHELD] = [
        "cell-overwrite.2 does not state the four named extents",
        "cell-pending.1 states store_files",
        "cell-fence.2 does not stand",
        "PreemptAndAbort",
        "pending record",
        "cell-overwrite.2",
        "cell-readback.2",
        "cell-fence.2",
        "cell-pending.1",
        "cell-fence.2 is of another session",
        "cell-pending.1 is of another session",
        "cell-overwrite.2 is of another session",
        "cell-readback.2 is of another session",
        "cell-pending.1 does not state the four named extents",
        "cell-overwrite.2 does not state the four named extents",
        "cell-readback.2 does not state the four named extents",
        "cell-pending.1 states no pick with a write out on each of the four",
        "cell-pending.1 states no pick with a write out on each of the four",
        "cell-pending.1 holds other members",
        "the readback of start 2 waited",
        "cell-readback.2 holds other members",
        "cell-fence.2 does not state the start record",
        "cell-pending.1 does not state the start record",
        "cell-overwrite.2 does not state the start record",
        "cell-readback.2 does not state the start record",
        "cell-fence.2 holds other members",
        "cell-pending.1 does not state the start record",
        "the readback of start 2 names the overwrite of ask",
        "the readback of start 2 names the overwrite of ask",
        "the readback of start 2 names the overwrite of ask",
        "cell-readback.2 does not stand: the step readback asks for it",
        "cell-pending.1 states a stream that ended with no write out and none that a status deposed",
        "cell-pending.1 states a stream that ended with no write out and none that a status deposed",
    ];
    for (reason, name) in reasons.into_iter().zip(named) {
        assert!(reason.contains(name), "{name}: {reason}");
    }
    let reports = std::fs::read_dir(dir).unwrap().filter(|entry| {
        let name = entry.as_ref().unwrap().file_name();
        name.to_string_lossy().starts_with("cell-check")
    });
    assert_eq!(reports.count(), 1, "no second report of the check");
}

/// The arm `control` runs `start`, `fill`, `pending`, `overwrite`, `check` and `readback` in one tenure on the first
/// host, in each form: the check asks no fence record and keeps the standing verdict, and the report states the
/// records that stand. Where the overwrite record states an unequal extent, the check fails that tenure as
/// `check:overwrite`, with no fence record and no former behind it. The arm `event` withholds the result of the same
/// tenure. In the two forms whose successor is the second host's the reason is the event, which is not `successor`, and
/// the command `successor` exits 2, publishes no report and asks for nothing.
#[test]
fn the_control_arm_judges_one_tenure_of_each_form_by_the_standing_rules_and_an_unequal_extent() {
    for form in [Form::Own, Form::Foreign, Form::Refused] {
        let mut cycle = Cycle::new();
        cycle.exercise.arm = Arm::Control;
        let (exercise, dir) = (&cycle.exercise, cycle.dir());
        let given = Given {
            takeover: Some(form),
            ..OWN
        };
        let by = (own_euid(), form);
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, mut doubled) = (roomy(&arena), Doubled::new());
        let commands = |_: &AtomicBool| {
            assert_eq!(fill(exercise, &given), (0, String::new()));
            let streamed = ran(|timing, out| pending(exercise, by, shape().bytes, timing, out));
            let written = ran(|timing, out| overwrite(exercise, by, shape().bytes, timing, out));
            let check = || checked(exercise, Arm::Control, Some(form), 1);
            let (exit, failed, _) = without(dir, ("overwrite", 1), &unequal, check);
            let rule = failed.map(|result| result["reason_code"].clone());
            assert_eq!(
                (exit, rule),
                (0, Some(json!("check:overwrite"))),
                "{form:?}"
            );
            let (exit, none, _) = without(dir, ("overwrite", 1), &untried, check);
            assert_eq!((exit, none), (1, None), "{form:?}: a read never tried");
            let control = check();
            let stood = standing(dir, ASK, 1);
            let fence = ran(|timing, out| successor(exercise, by, issued(), timing, out));
            assert_eq!(standing(dir, ASK, 1), stood, "{form:?}");
            let event = checked(exercise, Arm::Event, Some(form), 1);
            let reread = ran(|timing, out| readback(exercise, by, (shape().bytes, 0), timing, out));
            ([streamed.0, written.0, reread.0], control, (event, fence))
        };
        let rigs = (&mut rig, &mut doubled);
        let (tenured, done, _) = tenure_over(&cycle, rigs, (1, &given), untouched(), commands);
        assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
        let (exits, (control, result, report), ((event, withheld, behind), fence)) = done;
        let refused = if form == Form::Own { 1 } else { 2 };
        assert_eq!(fence, (refused, String::new()), "{form:?}");
        assert_eq!(behind["result"], Value::Null, "{form:?}");
        let event_told = behind["no_result"]
            .as_str()
            .unwrap()
            .contains("KESTRIKE_CELL_EVENT");
        assert_eq!(event_told, form != Form::Own, "{behind}");
        assert_eq!(
            (exits, control, event),
            ([0; 3], 0, 1),
            "{form:?}: {report}"
        );
        assert_eq!(
            (&result.unwrap()["ok"], withheld),
            (&json!(true), None),
            "{form:?}"
        );
        let taken = json!({
            "form": form.word(), "fence": null, "pending": [standing(dir, "pending", 1)],
            "overwrite": [standing(dir, "overwrite", 1)], "readback": [],
        });
        assert_eq!(report["takeover"], taken, "{form:?}");
    }
}

/// The second host starts behind the line of `pending`, so `pending` tells ahead of it a reading that bounds no rows of the
/// cycle's ledger: one with a torn row behind the last whole one, and one of another cycle's rows. No later command would
/// give such a cycle a result.
#[test]
fn pending_prints_no_line_over_bytes_that_are_no_whole_rows_of_the_cycle() {
    for torn in [true, false] {
        let cycle = Cycle::new();
        let (exercise, ledger) = (&cycle.exercise, cycle.dir().join(LEDGER));
        let own = format!("\"cycle\":{}", cycle.base().cycle);
        let given = Given {
            takeover: Some(Form::Foreign),
            ..OWN
        };
        let by = (own_euid(), Form::Foreign);
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, mut doubled) = (roomy(&arena), Doubled::new());
        let commands = |_: &AtomicBool| {
            assert_eq!(fill(exercise, &given), (0, String::new()));
            let whole = std::fs::read_to_string(&ledger).unwrap();
            let laid = match torn {
                true => format!("{whole}{{\"seq\""),
                false => whole.replacen(&own, "\"cycle\":999", 1),
            };
            assert_ne!(laid, whole);
            std::fs::write(&ledger, laid).unwrap();
            let asked = ran(|timing, out| pending(exercise, by, shape().bytes, timing, out));
            std::fs::write(&ledger, whole).unwrap();
            asked
        };
        let rigs = (&mut rig, &mut doubled);
        let (_, asked, _) = tenure_over(&cycle, rigs, (1, &given), untouched(), commands);
        assert_eq!(asked, (1, String::new()), "torn: {torn}");
    }
}

/// A hit with other bytes is a failure whatever the takeover's records show: with no record standing the verdict of
/// rule 1 or 2 is kept beside the refusal, and any other verdict is withheld. A withheld verdict takes the count of its
/// carried misses with it, which the report states beside a verdict alone, and leaves an earlier refusal.
#[test]
fn a_standing_failure_of_rule_1_or_2_stands_ahead_of_a_missing_fence() {
    let cycle = Cycle::new();
    let exercise = &cycle.exercise;
    let ruled = |ok: bool, code: &str, refused: Value| {
        let result = json!({"ok": ok, "reason_code": code});
        let report = json!({"result": result, "refused": refused, "missed_carried": 1});
        let clock = "{}".to_owned();
        Taken::of(exercise, 1, given_by(Form::Own), None).ruled(report, Ok((result, clock)))
    };
    for code in ["check:1", "check:2"] {
        let (report, verdict) = ruled(false, code, Value::Null);
        let kept = verdict.map(|(result, _)| result["reason_code"].clone());
        assert_eq!(kept, Ok(json!(code)));
        let refused = report["refused"].as_str().unwrap();
        assert!(
            refused.starts_with("cell-fence.1 does not stand"),
            "{refused}"
        );
        assert_eq!(report["result"]["reason_code"], code);
        assert_eq!(report["missed_carried"], 1);
        let (report, _) = ruled(false, code, json!("the crash's"));
        assert_eq!(report["refused"], "the crash's", "an earlier refusal stays");
    }
    for (ok, code) in [
        (false, "check:3"),
        (false, "check:missed-fill"),
        (true, "held"),
    ] {
        let (report, verdict) = ruled(ok, code, json!("the crash's"));
        assert!(verdict.is_err(), "{code}: {report}");
        assert_eq!(report.get("result"), Some(&Value::Null));
        assert_eq!(report.get("missed_carried"), None, "{code}");
        assert_eq!(report["refused"], "the crash's", "{code}");
    }
}

/// A start that stands behind a clean stop took nothing over, also where it preempted its own registration between two
/// Reports, as each restart over a standing reservation does. So `successor` prints no line and asks for nothing, and
/// the arm `event` withholds a verdict that holds. The same history behind a failed end is a takeover, whose check is a
/// result only behind the restart's `overwrite` and `readback`: ahead of the two, with neither record, it is withheld by
/// the readback record's name. The readback is the judged start's own: behind a second restart the first restart's
/// readback stands, and a rule that took any start's readback would pass the check of the second. The pending
/// record that the arm asks for is the interrupted start's own: behind a second restart the first start's record serves
/// no more.
#[test]
fn a_restart_behind_a_former_that_stopped_clean_is_no_takeover() {
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let by = (own_euid(), Form::Own);
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, mut doubled) = (roomy(&arena), Doubled::new());
    let commands = |_: &AtomicBool| {
        assert_eq!(fill(exercise, &OWN), (0, String::new()));
        ran(|timing, out| pending(exercise, by, shape().bytes, timing, out)).0
    };
    let rigs = (&mut rig, &mut doubled);
    let (former, streamed, _) = tenure_over(&cycle, rigs, (1, &OWN), untouched(), commands);
    assert_eq!(
        (streamed, &former.stopped),
        (0, &Stopped::Clean),
        "{former:?}"
    );
    let clean = end_record(cycle.base(), 1, Ended::Clean);
    let failed = end_record(cycle.base(), 1, Ended::Failed);
    let end = record_name("end", 1);
    state::publish(dir, &end, failed.as_bytes()).unwrap();
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    rig.grant = Some(12);
    let commands = |_: &AtomicBool| {
        let check = || checked(exercise, Arm::Event, OWN.takeover, 2);
        let fenced = succeeded(exercise).0;
        let unread = check();
        let behind_failed = (fenced, reread(exercise), check());
        state::publish(dir, &end, clean.as_bytes()).unwrap();
        let stood = standing(dir, ASK, 2);
        let behind_clean = (succeeded(exercise), check());
        assert_eq!(standing(dir, ASK, 2), stood);
        state::publish(dir, &end, failed.as_bytes()).unwrap();
        (unread, behind_failed, behind_clean)
    };
    let rigs = (&mut rig, &mut doubled);
    let (second, done, _) = tenure_over(&cycle, rigs, (2, &OWN), untouched(), commands);
    assert_eq!(second.open, Opened::Warm, "{second:?}");
    let (unread, (fenced, steps, (exit, result, _)), (unmade, (withheld, none, report))) = done;
    assert_eq!((unread.0, &unread.1), (1, &None), "{}", unread.2);
    let why = unread.2["no_result"].as_str().unwrap();
    let asked = "cell-readback.2 does not stand: the step readback asks for it";
    assert_eq!(why, asked);
    assert_eq!((fenced, steps), (0, [0; 2]));
    assert_eq!((exit, &result.unwrap()["ok"]), (0, &json!(true)));
    assert_eq!((unmade, withheld, none), ((1, String::new()), 1, None));
    let why = report["no_result"].as_str().unwrap();
    assert!(why.ends_with("start 1 ahead of it stopped clean"), "{why}");

    let failed = end_record(cycle.base(), 2, Ended::Failed);
    state::publish(dir, &record_name("end", 2), failed.as_bytes()).unwrap();
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    rig.grant = Some(12);
    let commands = |_: &AtomicBool| {
        let check = || checked(exercise, Arm::Event, OWN.takeover, 3);
        let fenced = succeeded(exercise).0;
        let without_its_own = check();
        let left = state::read(dir, &record_name("pending", 1)).unwrap();
        let mut own: Pending = serde_json::from_str(&left.unwrap()).unwrap();
        let fence: Fence = serde_json::from_value(standing(dir, "fence", 2).unwrap()).unwrap();
        (own.of.ordinal, own.of.session) = (2, fence.of.session);
        own.of.started = fence.of.started;
        state::publish(dir, &record_name("pending", 2), line(&own).as_bytes()).unwrap();
        // The readback of start 2 stands, and start 3 has left none.
        let unread = (standing(dir, "readback", 2).is_some(), check());
        ((fenced, reread(exercise)), without_its_own, unread, check())
    };
    let rigs = (&mut rig, &mut doubled);
    let (third, done, _) = tenure_over(&cycle, rigs, (3, &OWN), untouched(), commands);
    let (fenced, (withheld, none, report), unread, (exit, result, whole)) = done;
    let (earlier, (unread, none_read, another)) = unread;
    assert_eq!((earlier, unread, none_read), (true, 1, None), "{another}");
    let asked = "cell-readback.3 does not stand: the step readback asks for it";
    assert_eq!(another["no_result"], asked);
    assert_eq!(
        (fenced, withheld, none),
        ((0, [0; 2]), 1, None),
        "{third:?}"
    );
    let why = report["no_result"].as_str().unwrap();
    assert!(why.starts_with("start 2, which start 3 took over"), "{why}");
    let ok = result.map(|result| result["ok"].clone());
    assert_eq!((exit, ok), (0, Some(json!(true))), "{whole}");
}

/// A start that begins behind the check's choice of the open, and that has stated no form yet, is the cycle's last start
/// and not the judged one. The check holds its word to the start that it judged: with no word it exits 2 over the form
/// that this start stated meanwhile and publishes no report. With that form's word it judges this start: its report is
/// this start's and holds the takeover's records, and the crash's rules withhold the verdict, since the later start left
/// no open record. A check that held its word to no start behind that choice would report on an armed cycle by the
/// standing rules in the first run, and one that held it to the last start would exit 2 in the second.
#[test]
fn a_later_start_that_has_stated_no_form_leaves_the_armed_check_at_the_start_that_it_judged() {
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, mut doubled) = (roomy(&arena), Doubled::new());
    let (form, start) = (record_name("takeover", 1), record_name("start", 2));
    let later = start_record(&exercise.base, 2, FIRST_BOOT, (2_000_000, None, None), true);
    let commands = |_: &AtomicBool| {
        assert_eq!(fill(exercise, &OWN), (0, String::new()));
        let stated = state::read(dir, &form).unwrap().unwrap();
        // While the check runs, the owner of the start 1 states its form and the start 2 begins.
        let beside = |taking: Option<Form>| {
            let laid = [
                (form.clone(), stated.clone()),
                (start.clone(), later.clone()),
            ];
            let state = dir.to_owned();
            STOOD.set(Some(Box::new(move || {
                for (name, text) in laid {
                    state::publish(&state, &name, text.as_bytes()).unwrap();
                }
            })));
            let given = checked(exercise, Arm::Control, taking, 1);
            std::fs::remove_file(dir.join(&start)).unwrap();
            given
        };
        let unworded = without(dir, ("takeover", 1), &|_| None, || beside(None));
        (unworded, beside(Some(Form::Own)))
    };
    let rigs = (&mut rig, &mut doubled);
    let (tenured, done, _) = tenure_over(&cycle, rigs, (1, &OWN), untouched(), commands);
    let (unworded, (exit, _, report)) = done;
    assert_eq!((unworded.0, unworded.2), (2, Value::Null), "{tenured:?}");
    let judged = [&report["ordinal"], &report["takeover"]["form"]];
    assert_eq!((exit, judged), (1, [&json!(1), &json!("self")]), "{report}");
    assert_eq!(report["no_result"], "the last start left no open record");
}

/// The command itself over an armed cycle whose judged start stands behind a killed one, under the word of a
/// replacement. The cell's check has a publisher there and refuses no takeover's cycle by itself, and that start filled
/// nothing, so the two seams that the command hands it are all that ends the check: it exits 2, prints nothing and leaves
/// no report. A command that handed the bare seams would dial the owner, which has ended here, and exit 1, as a cycle of no
/// form does. The first tenure's fill is the crash exercise's, which asks for the owner's record and so leaves two
/// records of a crash exercise at start 1, its ask and the owner's answer: the case takes both away, so that the
/// check's refusal of a crash exercise's record does not end it ahead of its seams, under the word and with none. The
/// command needs the host's PID namespace, and the case returns with no row where the process runs in
/// another one.
#[test]
fn the_gated_check_s_command_ends_a_replacement_s_check_over_an_armed_cycle_at_its_own_seams() {
    let host = super::super::super::cell::binding::Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the command's rows need the host's PID namespace");
        return;
    }
    for (takeover, expected) in [(Some(Form::Own), 2), (None, 1)] {
        let cycle = Cycle::new();
        let (exercise, base) = (&cycle.exercise, cycle.base());
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, mut doubled) = (roomy(&arena), Doubled::new());
        let given = Given { takeover, ..OWN };
        let commands = |kill: &AtomicBool| {
            let filled = fill(exercise, &given);
            kill.store(true, Ordering::Release);
            filled
        };
        let rigs = (&mut rig, &mut doubled);
        let (_, filled, _) = tenure_over(&cycle, rigs, (1, &given), untouched(), commands);
        assert_eq!(filled, (0, String::new()));
        for kind in ["ask", "instant"] {
            std::fs::remove_file(cycle.dir().join(record_name(kind, 1))).unwrap();
        }
        let fresh = shape().arena(TestPlatform::heap(4096));
        let mut rig = rebooted(&rig, &fresh);
        rig.grant = Some(12);
        let rigs = (&mut rig, &mut doubled);
        let (second, ..) = tenure_over(&cycle, rigs, (2, &given), untouched(), |_| ());
        assert_eq!(second.open, Opened::Warm, "{second:?}");
        let words = [
            ("RUN", base.run.clone()),
            ("CYCLE", base.cycle.to_string()),
            ("DEVICE", "/dev/nvme1n1".to_owned()),
            ("BYTES", base.bytes.to_string()),
            ("STATE", cycle.dir().to_str().unwrap().to_owned()),
            ("LIMIT_S", "2".to_owned()),
            ("WC_MANIFEST", "/etc/kestrike/wc.json".to_owned()),
            ("WORKLOAD", exercise.workload.to_str().unwrap().to_owned()),
            ("SEED", exercise.seed.to_string()),
            ("KEYS", exercise.keys.to_string()),
            ("EVENT", "replace".to_owned()),
        ];
        let var = |name: &str| {
            let short = name.strip_prefix("KESTRIKE_CELL_")?;
            let (_, value) = words.iter().find(|(word, _)| *word == short)?;
            Some(value.into())
        };
        let mut out = Vec::new();
        let exit = checked_for(&var, (own_euid(), (0, &host)), &mut out);
        assert_eq!((exit, out.as_slice()), (expected, &[][..]), "{takeover:?}");
        assert_eq!(standing(cycle.dir(), "check", 2), None, "{takeover:?}");
    }
}

/// The gated check of the writes record refuses every word of a takeover, ahead of its other variables.
#[test]
fn the_gated_check_of_the_writes_record_refuses_each_word_of_a_takeover() {
    let named = |word: &str| format!("KESTRIKE_CELL_TAKEOVER: {word}: ");
    for word in ["self", "foreign", "refused", "another"] {
        let var = |name: &str| (name == "KESTRIKE_CELL_TAKEOVER").then(|| word.into());
        let refused = super::commands::unarmed(&var).unwrap_err();
        assert!(refused.starts_with(&named(word)), "{refused}");
        assert_eq!(check_command(&var), 2, "{word}");
    }
    assert_eq!(super::commands::unarmed(&|_| None), Ok(()));
}

/// The gated check gives a verdict by the standing rules alone, so each start of its cycle has to be one of no form. It
/// looks from inside the cell's check, at either of that check's two seams, behind its choice of the open: an owner
/// states its form ahead of its open and can do so behind any earlier look. A form record that is lost behind an earlier
/// start's is refused too, and so is an exercise that does not read. The seam then goes no further, and the command
/// exits 2 and prints nothing, whatever the cell's check returned.
#[test]
fn the_gated_check_exits_2_over_a_cycle_whose_form_its_own_seam_finds() {
    let opened = |base: &Base| Opening::parse(&accepted(base)).unwrap();
    let given = |before: &[Option<Form>], lodges: bool, read: bool, listens: bool| {
        let cycle = Cycle::new();
        let (exercise, base) = (&cycle.exercise, cycle.base());
        for (ordinal, form) in (1..).zip(before) {
            enters(base, ordinal, *form);
        }
        let (pattern, _) = exercise.loaded().unwrap();
        let reached = Cell::new(false);
        let cell = |printed: &mut Vec<u8>, seen: &Witness| {
            if lodges {
                lodged(base, before.len() as u64, Some(Form::Own)).unwrap();
            }
            let state = if read {
                Ok(base.clone())
            } else {
                Err("unread".to_owned())
            };
            let listening = |_: &Path| {
                reached.set(true);
                Ok(true)
            };
            let connect = |_: &Exercise, _: &Pattern, _: &Opening| {
                reached.set(true);
                Ok(())
            };
            let answers = listened(seen, state, listening);
            let calls = connected(seen, connect);
            let passed = match listens {
                true => answers(&base.state).is_ok(),
                false => calls(exercise, &pattern, &opened(base)).is_ok(),
            };
            assert_eq!(passed, reached.get());
            printed.extend_from_slice(b"RESULT {\"ok\":true}\nCLOCK {}\n");
            0
        };
        let mut out = Vec::new();
        let exit = check_by(&|_| None, own_euid(), cell, &mut out);
        (reached.get(), exit == 2 && out.is_empty())
    };
    let (passes, ends) = ((true, false), (false, true));
    for listens in [true, false] {
        assert_eq!(given(&[None], false, true, listens), passes);
        assert_eq!(given(&[None], true, true, listens), ends, "stated since");
        let lost = [Some(Form::Own), None];
        assert_eq!(given(&lost, false, true, listens), ends, "a lost record");
    }
    assert_eq!(given(&[None], false, false, true), ends, "no exercise");
}

/// The gated check looks for a form in the directory that the cell's check holds and hands to its seam. The path that the
/// exercise configures can name another directory by then: here it names a cycle of no form, and the held one is armed. A
/// seam that looked under the configured path would go on, and the command would not exit 2.
#[test]
fn the_gated_check_finds_a_form_in_the_held_directory_and_not_under_the_configured_path() {
    let (configured, armed) = (Cycle::new(), Cycle::new());
    enters(configured.base(), 1, None);
    enters(armed.base(), 1, Some(Form::Own));
    let holding = |held: &Path| {
        let reached = Cell::new(false);
        let cell = |printed: &mut Vec<u8>, seen: &Witness| {
            let listening = |_: &Path| {
                reached.set(true);
                Ok(true)
            };
            let answers = listened(seen, Ok(configured.base().clone()), listening);
            assert_eq!(answers(held).is_ok(), reached.get());
            printed.extend_from_slice(b"RESULT {\"ok\":true}\nCLOCK {}\n");
            0
        };
        let mut out = Vec::new();
        let exit = check_by(&|_| None, own_euid(), cell, &mut out);
        (reached.get(), exit == 2 && out.is_empty())
    };
    assert_eq!(holding(configured.dir()), (true, false));
    assert_eq!(holding(armed.dir()), (false, true));
}
