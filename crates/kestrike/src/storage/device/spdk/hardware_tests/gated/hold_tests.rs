//! The recording wrapper: the driver contract it meets, the lines it makes durable ahead of what it passes on and
//! hands over, its latch, the record's creation, and the record a cut tenure leaves.

use std::cell::{Cell, RefCell};
use std::io;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use serde_json::{Value, json};

use super::super::cell::binding::{RecordStep, SCRIPT, Script, Scripted};
use super::super::cell::cap::Capped;
use super::super::cell::measure::Stopped;
use super::super::cell::owner::Opened;
use super::super::cell::tools::sha256_of;
use super::commands_tests::killed;
use super::hold::{
    HOLDS, Header, HoldAt, Journal, PENDING, PIECE, Printer, Recording, STRANDED, TRIP, Trip,
    WRITES, Writes, pending, standing, written_once,
};
use super::instant::Instant;
use super::owner::Inside;
use super::owner_tests::{Doubled, Run, rig, shape, tenured_by, widened};
use super::relay::Relayed;
use crate::bind::authority_tests::owner_setup;
use crate::failover::records::ROOT_UNITS;
use crate::storage::device::disk_contract::meets_the_disk_contract;
use crate::storage::device::loss_pairing::{Subject, reports, unlatched};
use crate::storage::device::sim::{
    Captured, Fault, QuiesceMode, SimConfig, SimControl, SimDisk, StatusForm, Unwind,
};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::volume_fixture::{arena, arena_with, attached, config_for};
use crate::storage::{
    CommandTable, CommandToken, Completion, CompletionSink, DeviceGeometry, DeviceRange,
    DeviceStatus, Disk, DmaRange, EngineBudget, Fenced, IO_UNIT, Operation, PersistenceProfile,
    PoolKind, QuiesceStatus, RefusalReason, ReservationCommand, SubmitRefusal, Terminal,
};

const UNIT: u64 = IO_UNIT as u64;

/// A directory of the test's own under the temporary base that no user but root and the test's own can rename
/// an entry of, removed with its entries at the drop. This `Scratch` stays apart from the tools crate's checked
/// helper: that helper is test-build code of the tools crate, and this crate has no dependency edge to it.
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new() -> Self {
        Self(crate::scratch::own_dir(
            &crate::bind::fixture::temp_base(),
            "gated-hold",
            0o700,
        ))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The cases lay their records by name under their scratch directory, which stands under a base that the
/// check of a scratch base admits for the case's user, whatever the temporary directory of the environment
/// is: no other user can rename the directory away.
#[test]
fn the_cases_scratch_stands_under_a_base_no_other_user_can_rename_in() {
    let scratch = Scratch::new();
    let base = scratch.path().parent().expect("the scratch's base");
    let checked = crate::scratch::checked(base, crate::bind::fixture::euid());
    assert!(checked.is_ok(), "{base:?}: {checked:?}");
}

fn header() -> Header {
    Header {
        run: super::super::cell::sim::RUN.to_owned(),
        cycle: super::super::cell::sim::CYCLE,
        ordinal: 1,
        started: sha256_of(b"the record of the start 1"),
        instant: Instant::SegmentWrite,
    }
}

pub(super) type Ahead = Box<dyn FnMut(&[Value])>;

/// A journal double: the bytes appended, and how many of them a sync made durable.
#[derive(Default)]
pub(super) struct Kept {
    pub(super) bytes: RefCell<Vec<u8>>,
    pub(super) durable: Cell<usize>,
    /// The next append lands this many bytes of its line and fails.
    pub(super) torn: Cell<Option<usize>>,
    /// While set, a sync fails and the appended bytes stay undurable.
    pub(super) unsynced: Cell<bool>,
    /// While set, a sync returns `Ok` and makes nothing durable: the control of the cases that read `durable`.
    idle: Cell<bool>,
    /// Runs at each sync's entry with the lines durable ahead of it. It reads nothing of the wrapper.
    pub(super) ahead: RefCell<Option<Ahead>>,
}

impl Kept {
    /// The lines a cut at this instant leaves: the whole lines of the durable prefix.
    fn durable(&self) -> Vec<Value> {
        let bytes = self.bytes.borrow();
        let text = std::str::from_utf8(&bytes[..self.durable.get()]).unwrap();
        text.split_inclusive('\n')
            .map(|line| {
                serde_json::from_str(line.strip_suffix('\n').expect("a whole line")).unwrap()
            })
            .collect()
    }
}

pub(super) struct Journaled(pub(super) Rc<Kept>);

impl Journal for Journaled {
    fn append(&mut self, bytes: &[u8]) -> io::Result<()> {
        let landed = self.0.torn.take().unwrap_or(bytes.len()).min(bytes.len());
        self.0
            .bytes
            .borrow_mut()
            .extend_from_slice(&bytes[..landed]);
        match landed == bytes.len() {
            true => Ok(()),
            false => Err(io::ErrorKind::WriteZero.into()),
        }
    }

    fn sync(&mut self) -> io::Result<()> {
        let durable = self.0.durable();
        if let Some(ahead) = self.0.ahead.borrow_mut().as_mut() {
            ahead(&durable);
        }
        if self.0.unsynced.get() {
            return Err(io::ErrorKind::Other.into());
        }
        if !self.0.idle.get() {
            self.0.durable.set(self.0.bytes.borrow().len());
        }
        Ok(())
    }
}

/// The lines of the record's file in `dir` behind its header. Each is whole: it ends with its line feed and parses.
fn filed(dir: &Path) -> Vec<Value> {
    let text = std::fs::read_to_string(dir.join(WRITES)).unwrap();
    let mut lines = text.split_inclusive('\n');
    assert_eq!(Header::parse(lines.next().unwrap()), Some(header()));
    lines
        .map(|line| serde_json::from_str(line.strip_suffix('\n').expect("a whole line")).unwrap())
        .collect()
}

fn stated<'l>(lines: &'l [Value], member: &str) -> Vec<&'l Value> {
    (lines.iter()).filter_map(|line| line.get(member)).collect()
}

/// Whether each `completed` line of a record stands once and names a stated write and, for a `whole` tenure,
/// each write has one.
fn completed_once(lines: &[Value], whole: bool) -> bool {
    let (writes, completed) = (stated(lines, "write"), stated(lines, "completed"));
    let once = |number: &&Value| completed.iter().filter(|other| other == &number).count() == 1;
    let each = completed
        .iter()
        .all(|number| once(number) && writes.contains(number));
    each && (!whole || completed.len() == writes.len())
}

/// A wrapped simulated device over the journal double.
struct Wrapped {
    held: HoldAt<SimDisk>,
    control: SimControl,
    kept: Rc<Kept>,
    writes: Rc<RefCell<Writes>>,
}

fn wrapped(config: SimConfig) -> Wrapped {
    let (disk, control) = attached(config);
    let kept = Rc::new(Kept::default());
    let writes = Writes::over(Box::new(Journaled(Rc::clone(&kept))));
    let writes = Rc::new(RefCell::new(writes));
    Wrapped {
        held: HoldAt::new(disk, Rc::clone(&writes)),
        control,
        kept,
        writes,
    }
}

fn token(raw: u64) -> CommandToken {
    CommandToken::from_raw(raw)
}

fn units(at: u64, count: u64) -> DeviceRange {
    DeviceRange::new(at * UNIT, (count * UNIT) as u32).unwrap()
}

/// Runs the driver contract over `disk`, whose buffers the simulated device behind `control` reaches.
fn contract<D: Disk>(disk: &mut D, control: &SimControl) {
    let arena = arena_with(disk.geometry().queue_depth, 4);
    control.set_quiesce(QuiesceMode::Reset);
    // SAFETY: the simulated device reaches the buffers only on this thread inside driver and control calls, so an unwind leaves no access in flight.
    unsafe { meets_the_disk_contract(disk, &arena, Duration::ZERO, || control.tick(u32::MAX)) };
    assert!(arena.release().is_ok());
}

/// PASS-THROUGH: the wrapper meets the driver contract, bare and inside a cap below the device, and the record's
/// file states each write the device accepted.
#[test]
fn the_wrapper_meets_the_disk_contract_bare_and_inside_a_cap() {
    for capped in [false, true] {
        let (disk, control) = attached(config_for(7));
        let scratch = Scratch::new();
        let writes = Writes::begin(scratch.path(), &header()).unwrap();
        let mut held = HoldAt::new(disk, Rc::new(RefCell::new(writes)));
        if capped {
            let cap = held.geometry().capacity - UNIT;
            let mut under = Capped::new(held, cap).unwrap_or_else(|_| panic!("a cap"));
            contract(&mut under, &control);
        } else {
            contract(&mut held, &control);
        }
        let lines = filed(scratch.path());
        let writes = control.accepted(Operation::Write);
        assert!(writes >= 4, "the contract writes");
        let passed = stated(&lines, "write").len() - stated(&lines, "refused").len();
        assert_eq!(passed, writes, "{lines:?}");
    }
}

#[test]
fn the_recording_wrapper_forwards_its_simulated_device_s_loss_and_word() {
    reports::<HoldAt<SimDisk>>(|| {
        let Wrapped { held, control, .. } = wrapped(config_for(7));
        Subject::simulated(held, control)
    });
}

type Answers = (
    DeviceGeometry,
    Vec<Result<(), SubmitRefusal>>,
    Vec<Completion>,
);

/// One script over `disk`: a write of one unit, a second of one unit, a third of two units with other bytes in
/// each, a fourth the device refuses, a pick with room for two, a read of the root area's last unit and one of
/// the unit behind it, and a pick with room for all. The device answers the write of token `faulted.0` with
/// `faulted.1`.
fn scripted<D: Disk>(disk: &mut D, control: &SimControl, faulted: (u64, Fault)) -> Answers {
    let arena = arena();
    let mut answers = Vec::new();
    let mut picked = Vec::with_capacity(16);
    let mut writes: Vec<_> = (0..4)
        .map(|_| arena.acquire(PoolKind::ReceiveWrite).unwrap())
        .collect();
    let ranges = [units(9, 1), units(10, 1), units(11, 2), units(13, 1)];
    for (at, (buffer, range)) in (0_u64..).zip(writes.iter_mut().zip(ranges)) {
        let filled = &mut buffer.bytes_mut()[..2 * IO_UNIT];
        filled[..IO_UNIT].fill(at as u8 + 1);
        filled[IO_UNIT..].fill(at as u8 + 101);
        if at == 3 {
            control.refuse_next(SubmitRefusal {
                reason: RefusalReason::QueueFull,
                code: Some(7),
            });
        }
        let memory = buffer.range(range.byte_len()).unwrap();
        // SAFETY: the simulated device reaches the buffer only on this thread inside driver and control calls, and the buffer outlives the script's last pick.
        answers.push(unsafe { disk.submit_write(token(at + 1), range, memory) });
    }
    control.fault(token(faulted.0), faulted.1);
    control.tick(64);
    disk.pick_completions(&mut CompletionSink::new(&mut picked, 2));
    let reads: Vec<_> = (0..2)
        .map(|_| arena.acquire(PoolKind::ReadResponse).unwrap())
        .collect();
    for (at, buffer) in (0_u64..).zip(&reads) {
        let memory = buffer.range(UNIT as u32).unwrap();
        // SAFETY: as for the writes.
        answers.push(unsafe {
            disk.submit_read(token(10 + at), units(ROOT_UNITS - 1 + at, 1), memory)
        });
    }
    control.tick(64);
    disk.pick_completions(&mut CompletionSink::new(&mut picked, 16));
    (disk.geometry(), answers, picked)
}

/// PASS-THROUGH and the record's lines: one script over a bare device and over a wrapped device of the same seed
/// gives the same geometry, the same answer to each submit and the same completions in the same order, in the
/// kernel's status form and in NVMe's. The durable record states the script in order, with one digest for each
/// piece of a write, what the profile of the attach qualifies of its range, and the status of each completion. A write the device fails and one it cuts short read `ok`
/// false, the short one with the count the device gave. Of the two reads, the one that starts in the root area's
/// last unit has a line and the one that starts behind it has none.
#[test]
fn the_wrapper_changes_no_geometry_refusal_status_or_order() {
    let rows = [
        (StatusForm::Kernel, 2, DeviceStatus::Kernel(-5), "kernel"),
        (StatusForm::Nvme, 2, DeviceStatus::Nvme(0x0004), "nvme"),
        (StatusForm::Kernel, 3, DeviceStatus::Kernel(4096), "kernel"),
    ];
    for (form, failing, failed, member) in rows {
        // The third write is of two units: the device moves its first unit alone and reports that count.
        let fault = match failing {
            3 => Fault::Short { units: 1 },
            _ => Fault::Status(failed),
        };
        let config = SimConfig {
            form,
            ..config_for(11)
        };
        let (mut bare, control) = attached(config);
        let plain = scripted(&mut bare, &control, (failing, fault));
        let Wrapped {
            mut held,
            control,
            kept,
            ..
        } = wrapped(config);
        let recorded = scripted(&mut held, &control, (failing, fault));
        assert_eq!(recorded, plain, "{member}");
        let (_, answers, picked) = plain;
        let refused = SubmitRefusal {
            reason: RefusalReason::QueueFull,
            code: Some(7),
        };
        assert_eq!(answers[3], Err(refused));
        assert_eq!(answers.iter().filter(|answer| answer.is_ok()).count(), 5);
        let of_writes: Vec<_> = (picked.iter())
            .filter(|completion| completion.token.raw() < 10)
            .collect();
        assert_eq!((picked.len(), of_writes.len()), (5, 3), "{picked:?}");
        let completed = |completion: &Completion| {
            let number = completion.token.raw() - 1;
            let raw = match completion.status {
                DeviceStatus::Kernel(result) => json!(result),
                DeviceStatus::Nvme(raw) => json!(raw),
                DeviceStatus::Unsent => json!("unsent"),
            };
            let ok = completion.token.raw() != failing;
            if !ok {
                assert_eq!(completion.status, failed, "the status the device gave");
            }
            json!({ "completed": number, "status": { member: raw }, "ok": ok })
        };
        let digest = |fill: u64| sha256_of(&[fill as u8; PIECE]);
        // A write's line states what the profile of the attach gives for its range: here a unit of one
        // piece, so the writes of one unit are qualified and the write of two is not.
        let facts = held.attach_facts().expect("the attach's facts");
        let profile = PersistenceProfile::derive(facts).expect("the attach's profile");
        let qualified = |at: u64, count: u64| profile.qualifies(units(at, count));
        assert_eq!((qualified(9, 1), qualified(11, 2)), (true, false));
        let write = |number: u64, at: u64| {
            json!({
                "write": number, "attach": 0, "start": at * UNIT, "len": UNIT,
                "sha256": [digest(number + 1)], "qualified": qualified(at, 1),
            })
        };
        let two = json!({
            "write": 2, "attach": 0, "start": 11 * UNIT, "len": 2 * UNIT,
            "sha256": [digest(3), digest(103)], "qualified": qualified(11, 2),
        });
        // Behind the attach, ahead of every other line, the record states the attach: its number, the facts
        // the driver stated, whole, and the summary of the profile as `derive` gave it: here a unit of eight
        // blocks of 512 bytes, with no boundary and no stripe.
        let derived = (
            (profile.sector_size(), profile.unit(), profile.granularity()),
            (profile.standard_boundary(), profile.vendor_boundary()),
            profile.limits().boundary,
        );
        assert_eq!(derived, ((512, 8, 1), (None, None), 0), "{member}");
        let evidence = super::hold::evidence(facts);
        let stated = (
            evidence["serial"].as_str(),
            evidence["capacity"].as_u64(),
            evidence["sector_size"].as_u64(),
            evidence["block_write"].as_str(),
        );
        let identity = &facts.identity;
        let held_as = (
            Some(identity.serial.as_str()),
            Some(identity.capacity),
            Some(512),
            Some("atomic"),
        );
        assert_eq!(
            stated, held_as,
            "{member}: the identity the attach verified"
        );
        for structure in ["controller", "namespace"] {
            let text = evidence[structure]
                .as_str()
                .expect("a structure in hexadecimal");
            assert_eq!(text.len(), 8192, "{member}: {structure}, whole");
        }
        let read_back = super::hold::attested(&evidence);
        assert_eq!(
            read_back.as_ref(),
            Some(facts),
            "{member}: as a reader takes them"
        );
        let attach = json!({
            "attach": 0,
            "facts": evidence,
            "profile": {
                "sector": 512, "unit": 8, "granularity": 1, "boundary": null,
                "vendor_boundary": null, "stripe": 0,
            },
        });
        let expected = vec![
            attach,
            write(0, 9),
            write(1, 10),
            two,
            write(3, 13),
            json!({ "refused": 3, "reason": "QueueFull" }),
            completed(of_writes[0]),
            completed(of_writes[1]),
            json!({ "read": { "start": (ROOT_UNITS - 1) * UNIT, "len": UNIT } }),
            completed(of_writes[2]),
        ];
        assert_eq!(kept.durable(), expected, "{member}");
    }
}

#[test]
fn a_recorded_attach_of_twelve_members_reads_as_ebs_and_one_of_thirteen_by_its_kind() {
    use crate::bind::DeviceKind;
    use crate::storage::device::identify_fixture;
    const MEMBERS: [&str; 13] = [
        "block_write",
        "boundary",
        "capacity",
        "command",
        "controller",
        "identified",
        "kind",
        "namespace",
        "namespace_max",
        "nsid",
        "read_share",
        "sector_size",
        "serial",
    ];
    let stated = |kind| {
        let mut facts = identify_fixture::facts(identify_fixture::EBS);
        facts.kind = kind;
        facts
    };
    for (kind, name) in [
        (DeviceKind::Ebs, "ebs"),
        (DeviceKind::Nvme, "nvme"),
        (DeviceKind::Hdd, "hdd"),
    ] {
        let mut evidence = super::hold::evidence(&stated(kind));
        let mut members: Vec<&String> = evidence.as_object().unwrap().keys().collect();
        members.sort_unstable();
        assert_eq!(members, MEMBERS, "{name}");
        assert_eq!(evidence["kind"], name);
        assert_eq!(super::hold::attested(&evidence), Some(stated(kind)));
        evidence.as_object_mut().unwrap().remove("kind");
        assert_eq!(
            super::hold::attested(&evidence),
            Some(stated(DeviceKind::Ebs)),
            "{name}: twelve members"
        );
    }
    let changed = |change: &dyn Fn(&mut serde_json::Map<String, Value>)| {
        let mut evidence = super::hold::evidence(&stated(DeviceKind::Nvme));
        change(evidence.as_object_mut().unwrap());
        super::hold::attested(&evidence)
    };
    for kind in [json!("NVME"), json!("ssd"), json!(null), json!(1)] {
        let read = changed(&|facts| drop(facts.insert("kind".to_owned(), kind.clone())));
        assert_eq!(read, None, "a kind of {kind}");
    }
    let renamed = changed(&|facts| {
        let kind = facts.remove("kind").unwrap();
        facts.insert("device_kind".to_owned(), kind);
    });
    assert_eq!(renamed, None, "a thirteenth member of another name");
    let more = changed(&|facts| drop(facts.insert("kept".to_owned(), json!(1))));
    assert_eq!(more, None, "a fourteenth member");
}

/// The `(start, length)` of each write the devices accepted, in their order.
fn taken(devices: &[SimControl]) -> Vec<(u64, u64)> {
    let mut taken = Vec::new();
    for device in devices {
        let capture = device.capture();
        assert!(!capture.overflow, "the capture holds each command");
        taken.extend(capture.events.iter().filter_map(|event| match event {
            Captured::Submitted {
                operation: Operation::Write,
                device,
                ..
            } => Some((device.start(), u64::from(device.byte_len()))),
            _ => None,
        }));
    }
    taken
}

/// The `(start, length)` of each write line the device did not refuse, in the record's order.
fn passed(lines: &[Value]) -> Vec<(u64, u64)> {
    let refused = stated(lines, "refused");
    (lines.iter())
        .filter(|line| {
            line.get("write")
                .is_some_and(|number| !refused.contains(&number))
        })
        .map(|line| {
            (
                line["start"].as_u64().unwrap(),
                line["len"].as_u64().unwrap(),
            )
        })
        .collect()
}

/// `watched` has `kept` judge RECORD-AHEAD at each sync's entry, where the newest line is not yet durable: the
/// writes `devices` took by then are a prefix of the writes the durable record states. It returns the breaches.
fn watched(kept: &Kept, devices: Rc<RefCell<Vec<SimControl>>>) -> Rc<RefCell<Vec<String>>> {
    let breaches = Rc::new(RefCell::new(Vec::new()));
    let found = Rc::clone(&breaches);
    *kept.ahead.borrow_mut() = Some(Box::new(move |durable| {
        let (taken, stated) = (taken(&devices.borrow()), passed(durable));
        if !stated.starts_with(&taken) {
            let breach =
                format!("the medium took {taken:?} and the durable record states {stated:?}");
            found.borrow_mut().push(breach);
        }
    }));
    breaches
}

/// Three writes through a wrapped device, picked through sinks with room for one, none and all. It returns the
/// breaches of RECORD-AHEAD in two lists: those [`watched`] found at a sync's entry, and those found behind a
/// pick, where a write the device took or a completion the sink took was not in the durable record.
fn three_writes(idle: bool) -> (Vec<String>, Vec<String>) {
    let Wrapped {
        mut held,
        control,
        kept,
        ..
    } = wrapped(config_for(13));
    kept.idle.set(idle);
    let at_entry = watched(&kept, Rc::new(RefCell::new(vec![control.clone()])));
    let mut behind = Vec::new();
    let arena = arena();
    let buffers: Vec<_> = (0..3)
        .map(|_| arena.acquire(PoolKind::ReceiveWrite).unwrap())
        .collect();
    for (at, buffer) in (0_u64..).zip(&buffers) {
        let memory = buffer.range(UNIT as u32).unwrap();
        // SAFETY: the simulated device reaches the buffer only on this thread inside driver and control calls, and the buffers outlive the last pick.
        unsafe { held.submit_write(token(at + 1), units(9 + at, 1), memory) }.unwrap();
    }
    control.tick(64);
    let mut out = Vec::with_capacity(8);
    for room in [1, 0, 8] {
        held.pick_completions(&mut CompletionSink::new(&mut out, room));
        let durable = kept.durable();
        let lined: Vec<u64> = (stated(&durable, "completed").iter())
            .map(|number| number.as_u64().unwrap())
            .collect();
        let handed: Vec<u64> = out.iter().map(|done| done.token.raw() - 1).collect();
        if handed != lined || !passed(&durable).starts_with(&taken(std::slice::from_ref(&control)))
        {
            let breach =
                format!("the sink holds {handed:?} and the durable record states {durable:?}");
            behind.push(breach);
        }
    }
    assert_eq!(out.len(), 3, "each completion once");
    (at_entry.take(), behind)
}

/// RECORD-AHEAD at the wrapper: a write reaches the device only behind its durable line, and a completion the
/// sink only behind its durable line, one at a time where the sink has room for one. The control is a journal
/// whose sync makes nothing durable, which the judgment at a sync's entry and the one behind a pick each refuse.
#[test]
fn a_write_reaches_the_device_and_a_completion_the_sink_only_behind_its_durable_line() {
    assert_eq!(three_writes(false), (Vec::new(), Vec::new()));
    let (at_entry, behind) = three_writes(true);
    assert!(!at_entry.is_empty(), "a sync that makes nothing durable");
    assert!(!behind.is_empty(), "a sync that makes nothing durable");
}

#[test]
fn a_write_list_takes_the_line_of_its_bytes_sent_as_one_write_and_a_list_the_hold_takes_is_refused_for_the_copy()
 {
    let Wrapped {
        mut held,
        control,
        kept,
        ..
    } = wrapped(config_for(13));
    let at_entry = watched(&kept, Rc::new(RefCell::new(vec![control.clone()])));
    let arena = arena();
    let filled = |bytes: [u8; 2]| {
        let mut buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
        for (unit, byte) in buffer.bytes_mut().chunks_mut(IO_UNIT).zip(bytes) {
            unit.fill(byte);
        }
        buffer
    };
    let (first, second) = (filled([0xA1, 0xA1]), filled([0xB2, 0xB2]));
    let whole = filled([0xA1, 0xB2]);
    let pieces = [
        first.range(UNIT as u32).unwrap(),
        second.range(UNIT as u32).unwrap(),
    ];
    let whole = whole.range(2 * UNIT as u32).unwrap();
    // SAFETY: The simulated device accesses the three buffers only during driver and control calls on this thread. The buffers remain live and unchanged during those calls.
    unsafe {
        held.submit_write_list(token(1), units(9, 2), &pieces)
            .unwrap();
        held.submit_write(token(2), units(11, 2), whole).unwrap();
    }
    control.tick(64);
    let mut out = Vec::with_capacity(8);
    held.pick_completions(&mut CompletionSink::new(&mut out, 8));
    let durable = kept.durable();
    let digests: Vec<&Value> = (durable.iter())
        .filter(|line| line.get("write").is_some())
        .map(|line| &line["sha256"])
        .collect();
    let both = [sha256_of(&[0xA1; IO_UNIT]), sha256_of(&[0xB2; IO_UNIT])];
    assert_eq!(
        digests,
        [&json!(both), &json!(both)],
        "the list's line states its bytes as the line of the same bytes sent as one write does"
    );
    let ranges = [(9 * UNIT, 2 * UNIT), (11 * UNIT, 2 * UNIT)];
    assert_eq!(passed(&durable), ranges);
    assert_eq!(taken(std::slice::from_ref(&control)), ranges);
    assert!(completed_once(&durable, true) && out.len() == 2);
    assert_eq!(
        at_entry.take(),
        Vec::<String>::new(),
        "the device took the list behind its durable line"
    );
    let expected = [[0xA1; IO_UNIT], [0xB2; IO_UNIT]].concat();
    assert!(
        control.device(9 * IO_UNIT, 2 * IO_UNIT) == expected,
        "the device holds the first piece, then the second"
    );
    let mut case = holding(Instant::SegmentWrite);
    let payload = LAYOUT.units;
    // SAFETY: The simulated device in `case` reads `first` and `second` only during driver and control calls on this thread. Both buffers remain live and unchanged until `case` stops.
    let listed = unsafe {
        case.held
            .submit_write_list(token(1), units(payload, 2), &pieces)
    };
    let unsupported = SubmitRefusal {
        reason: RefusalReason::Unsupported,
        code: None,
    };
    assert_eq!(listed, Err(unsupported));
    assert_eq!(
        (stated(&case.lines(), "write").len(), case.stands()),
        (0, (false, false, 0)),
        "a list the hold takes leaves no line and the hold armed"
    );
    // SAFETY: The simulated device in `case` accesses the buffer backing `whole` only during driver and control calls on this thread. The buffer remains live until `case` stops.
    let copied = unsafe { case.held.submit_write(token(1), units(payload, 2), whole) };
    assert_eq!(
        copied,
        Err(GONE),
        "the hold keeps the same bytes sent as one write"
    );
    let lines = case.lines();
    let last = &lines.last().expect("the hold's line")["held"];
    assert_eq!(
        (
            last["start"].as_u64(),
            last["kept"].as_bool(),
            case.stands()
        ),
        (Some(payload * UNIT), Some(true), (true, true, 1))
    );
    case.stopped();
}

const GONE: SubmitRefusal = SubmitRefusal {
    reason: RefusalReason::DeviceGone,
    code: None,
};

/// LATCH behind a sync that fails with its line appended. The completions of two writes stay with the wrapper and
/// the wrapper reports the device lost. A read the device took ahead of the latch still completes; a write, a
/// read and a reservation command submitted behind it are refused ahead of the device. Behind a proven stop a
/// pick with room reports nothing more.
#[test]
fn a_line_that_does_not_sync_latches_the_wrapper_ahead_of_the_device_and_of_the_cache() {
    let Wrapped {
        mut held,
        control,
        kept,
        writes,
    } = wrapped(config_for(17));
    let arena = arena();
    let buffers: Vec<_> = (0..3)
        .map(|_| arena.acquire(PoolKind::ReceiveWrite).unwrap())
        .collect();
    for (at, buffer) in (0_u64..2).zip(&buffers) {
        let memory = buffer.range(UNIT as u32).unwrap();
        // SAFETY: the simulated device reaches the buffer only on this thread inside driver and control calls, and the buffers outlive the last pick.
        unsafe { held.submit_write(token(at + 1), units(9 + at, 1), memory) }.unwrap();
    }
    let read = arena.acquire(PoolKind::ReadResponse).unwrap();
    let memory = read.range(UNIT as u32).unwrap();
    // SAFETY: as for the first writes.
    unsafe { held.submit_read(token(4), units(0, 1), memory) }.unwrap();
    control.tick(64);
    assert!(!held.lost());
    kept.unsynced.set(true);
    let mut out = Vec::with_capacity(8);
    held.pick_completions(&mut CompletionSink::new(&mut out, 8));
    let tokens: Vec<_> = out.iter().map(|completion| completion.token).collect();
    assert_eq!(
        tokens,
        [token(4)],
        "no write's completion without its durable line"
    );
    assert!(writes.borrow().latched() && held.lost());
    let appended = kept.bytes.borrow().len();
    assert!(
        appended > kept.durable.get(),
        "the line that did not sync stands, undurable"
    );
    kept.unsynced.set(false);
    let memory = buffers[2].range(UNIT as u32).unwrap();
    // SAFETY: as for the first writes; a refusal ends the obligation at once.
    let refused = unsafe { held.submit_write(token(3), units(11, 1), memory) };
    assert_eq!(refused, Err(GONE), "the latch outlives the failure");
    // SAFETY: as for the refused write.
    let refused = unsafe { held.submit_read(token(5), units(0, 1), memory) };
    assert_eq!(refused, Err(GONE), "a read behind the latch");
    let report = ReservationCommand::Report { not_before: 0 };
    // SAFETY: as for the refused write.
    let refused = unsafe { held.submit_reservation(token(6), report, memory) };
    assert_eq!(refused, Err(GONE), "a reservation command behind the latch");
    let taken = [Operation::Write, Operation::Read].map(|operation| control.accepted(operation));
    assert_eq!(taken, [2, 1], "refused ahead of the device");
    held.pick_completions(&mut CompletionSink::new(&mut out, 8));
    assert_eq!(out.len(), 1, "the writes' completions stay withheld");
    assert_eq!(
        kept.bytes.borrow().len(),
        appended,
        "a latched record takes no line"
    );
    assert_eq!(stated(&kept.durable(), "write").len(), 2);
    control.set_quiesce(QuiesceMode::Reset);
    assert_eq!(held.quiesce(), QuiesceStatus::Stopped);
    held.pick_completions(&mut CompletionSink::new(&mut out, 8));
    assert_eq!(out.len(), 1, "nothing is reported behind a proven stop");
}

/// LATCH behind a read's own line: a read of the root area whose line tears or does not sync still reaches the
/// device and completes. The record latches with nothing appended behind the failed line, and the next write is
/// refused ahead of the device.
#[test]
fn a_read_whose_own_line_fails_passes_on_and_latches() {
    for torn in [false, true] {
        let Wrapped {
            mut held,
            control,
            kept,
            writes,
        } = wrapped(config_for(43));
        let attach = kept.durable.get();
        assert!(attach > 0, "the attach's line is durable");
        let arena = arena();
        let read = arena.acquire(PoolKind::ReadResponse).unwrap();
        let write = arena.acquire(PoolKind::ReceiveWrite).unwrap();
        kept.unsynced.set(!torn);
        kept.torn.set(torn.then_some(5));
        let memory = read.range(UNIT as u32).unwrap();
        // SAFETY: the simulated device reaches the buffer only on this thread inside driver and control calls, and the buffer outlives the pick.
        unsafe { held.submit_read(token(1), units(0, 1), memory) }.unwrap();
        assert!(writes.borrow().latched() && held.lost(), "torn {torn}");
        kept.unsynced.set(false);
        let appended = kept.bytes.borrow().len();
        control.tick(64);
        let mut out = Vec::with_capacity(2);
        held.pick_completions(&mut CompletionSink::new(&mut out, 2));
        assert_eq!(out.len(), 1, "the read completes: torn {torn}");
        let memory = write.range(UNIT as u32).unwrap();
        // SAFETY: as for the read; a refusal ends the obligation at once.
        let refused = unsafe { held.submit_write(token(2), units(9, 1), memory) };
        assert_eq!(refused, Err(GONE), "torn {torn}");
        assert_eq!(control.accepted(Operation::Write), 0, "torn {torn}");
        let stands = (kept.bytes.borrow().len(), kept.durable.get());
        assert_eq!(stands, (appended, attach), "nothing behind the failed line");
    }
}

/// RECORD-AHEAD inside one pick: of two write completions the device gives together, the first is handed on
/// behind its durable line, and the second, whose line does not sync, stays with the wrapper.
#[test]
fn a_completion_whose_line_does_not_sync_stays_behind_one_the_same_pick_handed_on() {
    let Wrapped {
        mut held,
        control,
        kept,
        writes,
    } = wrapped(config_for(47));
    let arena = arena();
    let buffers: Vec<_> = (0..2)
        .map(|_| arena.acquire(PoolKind::ReceiveWrite).unwrap())
        .collect();
    for (at, buffer) in (0_u64..).zip(&buffers) {
        let memory = buffer.range(UNIT as u32).unwrap();
        // SAFETY: the simulated device reaches the buffer only on this thread inside driver and control calls, and the buffers outlive the proven stop.
        unsafe { held.submit_write(token(at + 1), units(9 + at, 1), memory) }.unwrap();
    }
    control.tick(64);
    let failing = Rc::downgrade(&kept);
    *kept.ahead.borrow_mut() = Some(Box::new(move |durable| {
        let kept = failing.upgrade().expect("the journal double");
        kept.unsynced.set(!stated(durable, "completed").is_empty());
    }));
    let mut out = Vec::with_capacity(4);
    for _ in 0..2 {
        held.pick_completions(&mut CompletionSink::new(&mut out, 4));
        let handed: Vec<Value> = (out.iter())
            .map(|completion| json!(completion.token.raw() - 1))
            .collect();
        assert_eq!(handed.len(), 1, "{out:?}");
        let durable = kept.durable();
        assert_eq!(stated(&durable, "completed"), [&handed[0]], "{durable:?}");
    }
    assert_eq!(control.accepted(Operation::Write), 2);
    assert!(writes.borrow().latched() && held.lost());
    control.set_quiesce(QuiesceMode::Reset);
    assert_eq!(held.quiesce(), QuiesceStatus::Stopped);
}

/// LATCH behind an append that tears: the write is refused ahead of the device, and the record ends in the torn
/// line with nothing more durable.
#[test]
fn a_write_whose_line_tears_never_reaches_the_device() {
    let Wrapped {
        mut held,
        control,
        kept,
        writes,
    } = wrapped(config_for(19));
    let attach = kept.durable.get();
    assert_eq!(kept.bytes.borrow().len(), attach, "the attach's line alone");
    let arena = arena();
    let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    kept.torn.set(Some(5));
    let memory = buffer.range(UNIT as u32).unwrap();
    // SAFETY: the simulated device reaches the buffer only on this thread inside driver and control calls; a refusal ends the obligation at once.
    let refused = unsafe { held.submit_write(token(1), units(9, 1), memory) };
    assert_eq!(refused, Err(GONE));
    assert_eq!(control.accepted(Operation::Write), 0);
    assert!(writes.borrow().latched());
    let stands = (kept.bytes.borrow().len(), kept.durable.get());
    assert_eq!(stands, (attach + 5, attach));
}

/// LATCH at the attach: an attach whose line does not sync latches the record, the wrapper reports the device
/// lost, and no write of that driver reaches the device behind an attach the record does not state.
#[test]
fn an_attach_whose_line_does_not_sync_latches_ahead_of_every_write() {
    let (disk, control) = attached(config_for(29));
    let kept = Rc::new(Kept::default());
    kept.unsynced.set(true);
    let writes = Writes::over(Box::new(Journaled(Rc::clone(&kept))));
    let writes = Rc::new(RefCell::new(writes));
    let mut held = HoldAt::new(disk, Rc::clone(&writes));
    assert!(writes.borrow().latched() && held.lost());
    kept.unsynced.set(false);
    let arena = arena();
    let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let memory = buffer.range(UNIT as u32).unwrap();
    // SAFETY: the simulated device reaches the buffer only on this thread inside driver and control calls; a refusal ends the obligation at once.
    let refused = unsafe { held.submit_write(token(1), units(9, 1), memory) };
    assert_eq!(refused, Err(GONE));
    assert_eq!(control.accepted(Operation::Write), 0);
    assert_eq!(kept.durable.get(), 0, "no line is durable");
}

/// LATCH at a line past the record's bound. The record's reader holds each whole line to one bound and refuses
/// a record from a longer line on, and the wrapper appends no line past it: a write whose line would pass it
/// latches the record ahead of the device, which takes no command of it, and the record stays readable up to
/// its last line. The bound is the reader's; the case reaches it with a record held to a shorter one, under
/// which the line of a write of one unit fits and the line of a write of two does not.
#[test]
fn a_write_whose_line_would_pass_the_reader_s_bound_latches_ahead_of_the_device() {
    let (disk, control) = attached(config_for(29));
    let kept = Rc::new(Kept::default());
    let writes = Writes::over(Box::new(Journaled(Rc::clone(&kept))));
    let writes = Rc::new(RefCell::new(writes));
    let mut held = HoldAt::new(disk, Rc::clone(&writes));
    // The bound holds the lines behind the attach's, which states the attach's facts whole and is longer.
    writes.borrow_mut().within(160);
    assert!(!writes.borrow().latched(), "the attach's line fits");
    let arena = arena();
    let buffers: Vec<_> = (0..2)
        .map(|_| arena.acquire(PoolKind::ReceiveWrite).unwrap())
        .collect();
    let one = buffers[0].range(UNIT as u32).unwrap();
    // SAFETY: the simulated device reaches the buffers only on this thread inside driver and control calls, and
    // the buffers outlive the case's last pick.
    let passed = unsafe { held.submit_write(token(1), units(9, 1), one) };
    assert_eq!(passed, Ok(()), "a line inside the bound");
    let two = buffers[1].range(2 * UNIT as u32).unwrap();
    // SAFETY: as above; a refusal ends the obligation at once.
    let refused = unsafe { held.submit_write(token(2), units(10, 2), two) };
    assert_eq!(refused, Err(GONE), "a line past the bound");
    assert!(writes.borrow().latched() && held.lost());
    assert_eq!(
        control.accepted(Operation::Write),
        1,
        "the device took no command of the longer write"
    );
    let lines = kept.durable();
    let behind = lines.iter().skip(1);
    let longest = behind.map(|line| line.to_string().len()).max();
    assert!(
        longest <= Some(160),
        "no line past the bound behind the attach's"
    );
    assert_eq!(stated(&lines, "write").len(), 1, "{lines:?}");
    let mut record = header().line().into_bytes();
    record.extend_from_slice(&kept.bytes.borrow());
    let replayed = super::reading::replay(&record).map(|replay| replay.profiles.len());
    assert_eq!(replayed, Ok(1), "the record reads to its last line");
    control.tick(64);
    let mut picked = Vec::with_capacity(4);
    held.pick_completions(&mut CompletionSink::new(&mut picked, 4));
    assert!(picked.is_empty(), "a latched record hands no completion on");
    control.set_quiesce(QuiesceMode::Reset);
    assert_eq!(held.quiesce(), QuiesceStatus::Stopped);
}

/// LATCH at a line past the record's bound, for a write the device itself would refuse. The wrapper tests the
/// line's length ahead of the device, so a write whose line would pass the bound latches the record and reads
/// to its caller as a lost device, also where the driver's own word for the write is a refusal of its range.
/// Inside the bound the same range's refusal passes on unchanged, behind the write's line and with its own.
#[test]
fn a_line_past_the_bound_latches_also_where_the_driver_would_refuse_the_write() {
    let (disk, control) = attached(config_for(29));
    let past = disk.geometry().capacity / UNIT;
    let kept = Rc::new(Kept::default());
    let writes = Writes::over(Box::new(Journaled(Rc::clone(&kept))));
    let writes = Rc::new(RefCell::new(writes));
    let mut held = HoldAt::new(disk, Rc::clone(&writes));
    // The bound holds the lines behind the attach's, which states the attach's facts whole and is longer.
    writes.borrow_mut().within(160);
    let arena = arena();
    let buffers: Vec<_> = (0..2)
        .map(|_| arena.acquire(PoolKind::ReceiveWrite).unwrap())
        .collect();
    let one = buffers[0].range(UNIT as u32).unwrap();
    // SAFETY: the simulated device reaches the buffers only on this thread inside driver and control calls; a
    // refusal ends the obligation at once.
    let refused = unsafe { held.submit_write(token(1), units(past, 1), one) };
    assert_eq!(
        refused.map_err(|refusal| refusal.reason),
        Err(RefusalReason::InvalidRange),
        "the driver's own refusal, behind a line inside the bound"
    );
    assert!(!writes.borrow().latched() && !held.lost());
    let two = buffers[1].range(2 * UNIT as u32).unwrap();
    // SAFETY: as above.
    let latched = unsafe { held.submit_write(token(2), units(past, 2), two) };
    assert_eq!(
        latched,
        Err(GONE),
        "a lost device, ahead of the driver's word"
    );
    assert!(writes.borrow().latched() && held.lost());
    assert_eq!(control.accepted(Operation::Write), 0);
    let lines = kept.durable();
    let stated = (
        stated(&lines, "write").len(),
        stated(&lines, "refused").len(),
    );
    assert_eq!(stated, (1, 1), "no line of the second write: {lines:?}");
}

/// LATCH behind a refusal's line that does not sync: the device's own refusal passes on unchanged, and the
/// wrapper reports the device lost.
#[test]
fn a_refusal_whose_line_does_not_sync_passes_on_and_latches() {
    let Wrapped {
        mut held,
        control,
        kept,
        writes,
    } = wrapped(config_for(23));
    let arena = arena();
    let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let full = SubmitRefusal {
        reason: RefusalReason::QueueFull,
        code: Some(7),
    };
    control.refuse_next(full);
    let (failing, syncs) = (Rc::downgrade(&kept), Cell::new(0));
    *kept.ahead.borrow_mut() = Some(Box::new(move |_| {
        syncs.set(syncs.get() + 1);
        let kept = failing.upgrade().expect("the journal double");
        kept.unsynced.set(syncs.get() > 1);
    }));
    let memory = buffer.range(UNIT as u32).unwrap();
    // SAFETY: the simulated device reaches the buffer only on this thread inside driver and control calls; a refusal ends the obligation at once.
    let refused = unsafe { held.submit_write(token(1), units(9, 1), memory) };
    assert_eq!(refused, Err(full), "the device's refusal, not the latch's");
    assert!(writes.borrow().latched() && held.lost());
    let durable = kept.durable();
    assert_eq!(stated(&durable, "write").len(), 1, "{durable:?}");
    assert!(stated(&durable, "refused").is_empty(), "{durable:?}");
}

/// After a submit unwinds in the inner driver, its write line remains in the record, and the wrapper still
/// passes later writes and hands on their completions. When a later write reuses the token of a completed
/// or refused write, the wrapper records the later write under a new number. A write under the token of the
/// write that unwound latches the record, since the driver may hold that write: the wrapper refuses it ahead
/// of the device, and the record's bytes stay unchanged.
#[test]
fn a_submit_that_unwinds_leaves_the_wrapper_usable_until_its_token_is_submitted_again() {
    let Wrapped {
        mut held,
        control,
        kept,
        writes,
    } = wrapped(config_for(29));
    let arena = arena();
    let buffers: Vec<_> = (0..2)
        .map(|_| arena.acquire(PoolKind::ReceiveWrite).unwrap())
        .collect();
    control.unwind_next(Some(Unwind::Submit));
    let memory = buffers[0].range(UNIT as u32).unwrap();
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: the simulated device unwinds ahead of queueing the command, so it never reaches the buffer.
        unsafe { held.submit_write(token(1), units(9, 1), memory) }
    }));
    assert!(unwound.is_err());
    let memory = buffers[1].range(UNIT as u32).unwrap();
    let mut out = Vec::with_capacity(4);
    let full = SubmitRefusal {
        reason: RefusalReason::QueueFull,
        code: Some(7),
    };
    for (at, refused) in (10..).zip([false, true, false]) {
        if refused {
            control.refuse_next(full);
        }
        // SAFETY: the simulated device reaches the buffer only on this thread inside driver and control calls, and each accepted write is picked ahead of the next submit.
        let submitted = unsafe { held.submit_write(token(2), units(at, 1), memory) };
        assert_eq!(submitted.is_err(), refused, "{submitted:?}");
        control.tick(64);
        held.pick_completions(&mut CompletionSink::new(&mut out, 4));
    }
    let tokens: Vec<_> = out.iter().map(|completion| completion.token).collect();
    assert_eq!(tokens, [token(2); 2]);
    let durable = kept.durable();
    assert_eq!(stated(&durable, "write").len(), 4, "{durable:?}");
    assert_eq!(stated(&durable, "completed"), [&json!(1), &json!(3)]);
    assert_eq!(stated(&durable, "refused"), [&json!(2)]);
    assert!(!writes.borrow().latched() && !held.lost());
    let appended = kept.bytes.borrow().len();
    let taken = control.accepted(Operation::Write);
    // SAFETY: the simulated device reaches the buffer only on this thread inside driver and control calls, and a refused submit leaves the buffer with the caller.
    let again = unsafe { held.submit_write(token(1), units(13, 1), memory) };
    assert_eq!(again, Err(GONE), "the token of the write that unwound");
    assert!(writes.borrow().latched() && held.lost());
    assert_eq!(kept.bytes.borrow().len(), appended, "no line");
    assert_eq!(control.accepted(Operation::Write), taken, "no write");
    control.set_quiesce(QuiesceMode::Reset);
    assert_eq!(held.quiesce(), QuiesceStatus::Stopped);
}

/// A line that unwinds loses no completion and leaves no record open. A pick that unwinds ahead of the journal,
/// on a record borrowed elsewhere, keeps the completion it took for the next pick, which states it and hands it
/// on. A sync that unwinds behind its append latches the record: the wrapper reports the device lost, hands on
/// no completion behind the line, appends nothing more and refuses the next write ahead of the device.
#[test]
fn a_line_that_unwinds_latches_the_record_and_loses_no_completion() {
    let Wrapped {
        mut held,
        control,
        kept,
        writes,
    } = wrapped(config_for(37));
    let arena = arena();
    let buffers: Vec<_> = (0..3)
        .map(|_| arena.acquire(PoolKind::ReceiveWrite).unwrap())
        .collect();
    let mut out = Vec::with_capacity(4);
    let unwinds = |held: &mut HoldAt<SimDisk>, out: &mut Vec<Completion>| {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            held.pick_completions(&mut CompletionSink::new(out, 4));
        }))
        .is_err()
    };
    let memory = buffers[0].range(UNIT as u32).unwrap();
    // SAFETY: the simulated device reaches the buffer only on this thread inside driver and control calls, and the buffers outlive the proven stop.
    unsafe { held.submit_write(token(1), units(9, 1), memory) }.unwrap();
    control.tick(64);
    let elsewhere = writes.borrow_mut();
    assert!(unwinds(&mut held, &mut out) && out.is_empty());
    drop(elsewhere);
    assert!(!held.lost(), "no line was attempted");
    held.pick_completions(&mut CompletionSink::new(&mut out, 4));
    let tokens: Vec<_> = out.iter().map(|completion| completion.token).collect();
    assert_eq!(tokens, [token(1)], "the completion the unwound pick took");
    assert_eq!(stated(&kept.durable(), "completed"), [&json!(0)]);
    let memory = buffers[1].range(UNIT as u32).unwrap();
    // SAFETY: as for the first write.
    unsafe { held.submit_write(token(2), units(10, 1), memory) }.unwrap();
    control.tick(64);
    *kept.ahead.borrow_mut() = Some(Box::new(|_| panic!("a sync that unwinds")));
    assert!(unwinds(&mut held, &mut out));
    *kept.ahead.borrow_mut() = None;
    assert!(writes.borrow().latched() && held.lost());
    let appended = kept.bytes.borrow().len();
    held.pick_completions(&mut CompletionSink::new(&mut out, 4));
    assert_eq!(out.len(), 1, "no completion behind the line that unwound");
    let memory = buffers[2].range(UNIT as u32).unwrap();
    // SAFETY: as for the first write; a refusal ends the obligation at once.
    let refused = unsafe { held.submit_write(token(3), units(11, 1), memory) };
    assert_eq!(refused, Err(GONE));
    assert_eq!(control.accepted(Operation::Write), 2);
    assert_eq!(
        kept.bytes.borrow().len(),
        appended,
        "a latched record takes no line"
    );
    control.set_quiesce(QuiesceMode::Reset);
    assert_eq!(held.quiesce(), QuiesceStatus::Stopped);
}

/// The payload of the unwind an armed [`Unwinding`] raises.
const UNWOUND: &str = "a pick that unwinds behind its pushes";

/// The payload of the unwind an [`Unwinding`] armed at its submit raises.
const ACCEPTED: &str = "a submit that unwinds behind the device's acceptance";

/// A driver that forwards to the simulated device inside it and, once armed, unwinds behind one pick the device
/// answered, with that pick's pushes standing in the sink. Armed at its submit, it unwinds behind one write's
/// submit that the device accepted, with the command queued.
struct Unwinding {
    disk: SimDisk,
    armed: Rc<Cell<bool>>,
    submits: Rc<Cell<bool>>,
}

// SAFETY: every call reaches the simulated device unchanged, whose contract covers it, and an armed pick unwinds
// behind the device's pushes, which changes nothing the device reported. A submit armed to unwind does so behind
// the device's acceptance, which the contract lets a submit that unwinds have had (I10): the device holds the
// command and reports its completion as it would behind a return.
unsafe impl Disk for Unwinding {
    fn geometry(&self) -> DeviceGeometry {
        self.disk.geometry()
    }

    unsafe fn submit_read(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        // SAFETY: the caller holds the simulated device's `submit_read` preconditions for the unchanged arguments.
        unsafe { self.disk.submit_read(token, device, memory) }
    }

    unsafe fn submit_write(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        // SAFETY: the caller holds the simulated device's `submit_write` preconditions for the unchanged arguments.
        let submitted = unsafe { self.disk.submit_write(token, device, memory) };
        if submitted.is_ok() && self.submits.take() {
            std::panic::panic_any(ACCEPTED);
        }
        submitted
    }

    fn pick_completions(&mut self, sink: &mut CompletionSink<'_>) {
        self.disk.pick_completions(sink);
        if self.armed.take() {
            std::panic::panic_any(UNWOUND);
        }
    }

    fn quiesce(&mut self) -> QuiesceStatus {
        self.disk.quiesce()
    }

    fn ring(&mut self) -> u32 {
        Disk::ring(&mut self.disk)
    }
}

/// `Unwinding` keeps the trait's defaults: `lost` answers false and `loss_word` answers `None`.
#[test]
fn the_unwinding_double_keeps_the_default_loss_answers() {
    let (disk, _control) = attached(config_for(7));
    let armed = Rc::new(Cell::new(false));
    unlatched::<Unwinding>(&Unwinding {
        disk,
        armed,
        submits: Rc::default(),
    });
}

/// One script over `disk`, whose inner driver is an [`Unwinding`] that `armed` arms: a write and a read the
/// device completes, a pick that unwinds behind both pushes, and a second pick. The unwind the caller catches
/// is the inner driver's own. It calls `caught` at the unwind and returns what the sink held there and what it
/// held behind the second pick.
fn unwound<D: Disk>(
    disk: &mut D,
    control: &SimControl,
    armed: &Cell<bool>,
    caught: &dyn Fn(),
) -> [Vec<Completion>; 2] {
    let arena = arena();
    let write = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let read = arena.acquire(PoolKind::ReadResponse).unwrap();
    let memory = write.range(UNIT as u32).unwrap();
    // SAFETY: the simulated device reaches the buffers only on this thread inside driver and control calls, and both commands complete ahead of the buffers' drop.
    unsafe { disk.submit_write(token(1), units(9, 1), memory) }.unwrap();
    let memory = read.range(UNIT as u32).unwrap();
    // SAFETY: as for the write.
    unsafe { disk.submit_read(token(2), units(ROOT_UNITS, 1), memory) }.unwrap();
    control.tick(64);
    armed.set(true);
    let mut out = Vec::with_capacity(4);
    let picked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        disk.pick_completions(&mut CompletionSink::new(&mut out, 4));
    }));
    let payload = picked.expect_err("the pick's unwind reaches the caller");
    let own = payload.downcast_ref::<&str>();
    assert_eq!(own, Some(&UNWOUND), "the inner driver's own unwind");
    caught();
    let at_unwind = out.clone();
    disk.pick_completions(&mut CompletionSink::new(&mut out, 4));
    [at_unwind, out]
}

/// The terminals a command table over `disk` delivers from a poll whose pick unwinds behind its pushes: whether
/// each is a write's, and its status.
fn polled<D: Disk>(disk: D, control: &SimControl, armed: &Cell<bool>) -> Vec<(bool, DeviceStatus)> {
    let arena = arena();
    let mut table = CommandTable::new(disk, &arena, 4, &mut EngineBudget::new(usize::MAX))
        .unwrap_or_else(|(error, _)| panic!("{error:?}"));
    let write = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let read = arena.acquire(PoolKind::ReadResponse).unwrap();
    assert!(table.submit_write(write, units(9, 1)).is_ok());
    assert!(table.submit_read(read, units(ROOT_UNITS, 1)).is_ok());
    control.tick(64);
    armed.set(true);
    let mut out = Vec::with_capacity(4);
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        table.poll(&mut out);
    }));
    assert!(
        unwound.is_err(),
        "the pick's unwind reaches the table's caller"
    );
    (out.iter())
        .filter_map(|terminal| match terminal {
            Terminal::Written { status, .. } => Some((true, *status)),
            Terminal::Read { status, .. } => Some((false, *status)),
            _ => None,
        })
        .collect()
}

/// PASS-THROUGH across an inner pick that unwinds behind its pushes. The caller that catches the unwind finds in
/// its sink what the bare driver left there, the write's completion and the read's, in the device's order. The
/// write's completion stands there behind its durable line, and the next pick hands neither on a second time. A
/// command table's poll delivers the same two terminals ahead of the unwind over the wrapper as over the bare
/// driver.
#[test]
fn a_pick_that_unwinds_behind_its_pushes_hands_them_on_ahead_of_the_unwind() {
    let driver = || {
        let (disk, control) = attached(config_for(53));
        let armed = Rc::new(Cell::new(false));
        let unwinding = Unwinding {
            disk,
            armed: Rc::clone(&armed),
            submits: Rc::default(),
        };
        (unwinding, control, armed)
    };
    let (mut bare, control, armed) = driver();
    let plain = unwound(&mut bare, &control, &armed, &|| {});
    let (inner, control, armed) = driver();
    let kept = Rc::new(Kept::default());
    let writes = Writes::over(Box::new(Journaled(Rc::clone(&kept))));
    let mut held = HoldAt::new(inner, Rc::new(RefCell::new(writes)));
    // A driver that states no attach facts has no profile: its attach's line states null, and no write of
    // its is qualified.
    assert_eq!(
        kept.durable(),
        [json!({ "attach": 0, "facts": null, "profile": null })]
    );
    let lined = || {
        let durable = kept.durable();
        assert_eq!(stated(&durable, "completed"), [&json!(0)], "{durable:?}");
    };
    let recorded = unwound(&mut held, &control, &armed, &lined);
    assert_eq!(recorded, plain, "the sink at the unwind and behind it");
    let [at_unwind, behind] = plain;
    let tokens: Vec<_> = at_unwind.iter().map(|done| done.token).collect();
    assert_eq!(tokens.len(), 2, "{at_unwind:?}");
    assert!(tokens.contains(&token(1)) && tokens.contains(&token(2)));
    assert_eq!(behind, at_unwind, "nothing is handed on twice");
    assert!(!held.lost());
    let (bare, control, armed) = driver();
    let plain = polled(bare, &control, &armed);
    let (inner, control, armed) = driver();
    let writes = Writes::over(Box::new(Journaled(Rc::new(Kept::default()))));
    let held = HoldAt::new(inner, Rc::new(RefCell::new(writes)));
    let recorded = polled(held, &control, &armed);
    assert_eq!(recorded, plain, "the table's terminals ahead of the unwind");
    assert_eq!(plain.len(), 2, "{plain:?}");
}

/// An inner pick's unwind stays the one its caller is handed where a line of that pick's pushes unwinds behind
/// it. The record latches, the write's completion stays with the wrapper, and the next pick hands on the read's
/// alone.
#[test]
fn an_inner_pick_s_unwind_reaches_the_caller_where_a_line_of_its_pushes_unwinds_too() {
    let (disk, control) = attached(config_for(61));
    let armed = Rc::new(Cell::new(false));
    let inner = Unwinding {
        disk,
        armed: Rc::clone(&armed),
        submits: Rc::default(),
    };
    let kept = Rc::new(Kept::default());
    let writes = Writes::over(Box::new(Journaled(Rc::clone(&kept))));
    let writes = Rc::new(RefCell::new(writes));
    let mut held = HoldAt::new(inner, Rc::clone(&writes));
    // The write's own line syncs; the sync of its completion's line, which finds that line durable, unwinds.
    *kept.ahead.borrow_mut() = Some(Box::new(|durable| {
        assert!(stated(durable, "write").is_empty(), "a sync that unwinds");
    }));
    let latched = || {
        *kept.ahead.borrow_mut() = None;
        assert!(writes.borrow().latched(), "the line that unwound");
    };
    let [at_unwind, behind] = unwound(&mut held, &control, &armed, &latched);
    let read: Vec<_> = behind.iter().map(|done| done.token).collect();
    assert_eq!(read, [token(2)], "the write's completion stays withheld");
    assert!(behind.starts_with(&at_unwind), "{at_unwind:?}");
    assert!(stated(&kept.durable(), "completed").is_empty());
    assert!(held.lost());
    control.set_quiesce(QuiesceMode::Reset);
    assert_eq!(held.quiesce(), QuiesceStatus::Stopped);
}

/// What a wrapper holds when its driver is asked of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Owed {
    /// A write the device has not completed.
    Queued,
    /// A write's completion that a pick kept when its line unwound.
    Kept,
    /// A write's completion withheld behind a latch.
    Withheld,
    /// As `Kept`, behind a proven stop.
    Stopped,
    /// Nothing: the sink took the write's completion.
    Nothing,
}

/// The wrapper gives its driver up only where it owes nothing. With a write still with the device, with a
/// completion a pick kept when its line unwound, or with one a latch withholds, the extraction is refused: the
/// driver's next wrapper would hand that write's completion on with no line. Behind a proven stop the kept
/// completion is gone, so a pick hands nothing on and the record gains no line, and the driver comes out, as it
/// does from a wrapper whose every completion the sink took.
#[test]
fn the_wrapper_gives_up_its_driver_only_where_it_owes_no_line_and_no_completion() {
    let rows = [
        Owed::Queued,
        Owed::Kept,
        Owed::Withheld,
        Owed::Stopped,
        Owed::Nothing,
    ];
    for owed in rows {
        let Wrapped {
            mut held,
            control,
            kept,
            writes,
        } = wrapped(config_for(59));
        let arena = arena();
        let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
        let memory = buffer.range(UNIT as u32).unwrap();
        // SAFETY: the simulated device reaches the buffer only on this thread inside driver and control calls, and no such call follows the extraction; the buffer outlives the wrapper.
        unsafe { held.submit_write(token(1), units(9, 1), memory) }.unwrap();
        let mut out = Vec::with_capacity(4);
        if owed != Owed::Queued {
            control.tick(64);
        }
        match owed {
            Owed::Queued => {}
            Owed::Kept | Owed::Stopped => {
                let elsewhere = writes.borrow_mut();
                let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    held.pick_completions(&mut CompletionSink::new(&mut out, 4));
                }));
                drop(elsewhere);
                assert!(unwound.is_err() && !held.lost(), "{owed:?}");
            }
            Owed::Withheld | Owed::Nothing => {
                kept.unsynced.set(owed == Owed::Withheld);
                held.pick_completions(&mut CompletionSink::new(&mut out, 4));
                assert_eq!(held.lost(), owed == Owed::Withheld, "{owed:?}");
            }
        }
        if owed == Owed::Stopped {
            control.set_quiesce(QuiesceMode::Reset);
            assert_eq!(held.quiesce(), QuiesceStatus::Stopped);
            held.pick_completions(&mut CompletionSink::new(&mut out, 4));
        }
        let handed = usize::from(owed == Owed::Nothing);
        assert_eq!(out.len(), handed, "{owed:?}: {out:?}");
        let durable = kept.durable();
        assert_eq!(stated(&durable, "completed").len(), handed, "{owed:?}");
        let extracted = std::panic::AssertUnwindSafe(move || drop(held.into_inner()));
        let given = std::panic::catch_unwind(extracted).is_ok();
        let owes_nothing = matches!(owed, Owed::Stopped | Owed::Nothing);
        assert_eq!(given, owes_nothing, "{owed:?}");
    }
}

/// LATCH where the record leaves its name. A creation whose entry moved ahead of the header's line feed is
/// refused, and the moved file ends without the line feed. A record unlinked or cut short behind a line takes
/// no further line: the next write is refused ahead of the device.
#[test]
fn a_record_that_left_its_name_or_its_length_takes_no_further_line() {
    let moved = Scratch::new();
    let (from, to) = (moved.path().join(WRITES), moved.path().join("moved"));
    SCRIPT.set(Some(Script {
        outcomes: Vec::new(),
        reached: Vec::new(),
        observe: Box::new(move |step| {
            if step == RecordStep::DirectorySync {
                std::fs::rename(&from, &to).unwrap();
            }
        }),
    }));
    let begun = Writes::begin(moved.path(), &header()).map(|_| ());
    SCRIPT.take();
    assert!(begun.is_err(), "the name no longer holds the created file");
    let left = std::fs::read_to_string(moved.path().join("moved")).unwrap();
    assert_eq!(left, header().line().trim_end_matches('\n'));
    for cut in [false, true] {
        let scratch = Scratch::new();
        let (disk, control) = attached(config_for(31));
        let writes = Writes::begin(scratch.path(), &header()).unwrap();
        let writes = Rc::new(RefCell::new(writes));
        let mut held = HoldAt::new(disk, Rc::clone(&writes));
        let arena = arena();
        let buffers: Vec<_> = (0..2)
            .map(|_| arena.acquire(PoolKind::ReceiveWrite).unwrap())
            .collect();
        let memory = buffers[0].range(UNIT as u32).unwrap();
        // SAFETY: the simulated device reaches the buffer only on this thread inside driver and control calls, and the buffers outlive the proven stop.
        unsafe { held.submit_write(token(1), units(9, 1), memory) }.unwrap();
        let path = scratch.path().join(WRITES);
        match cut {
            true => (std::fs::OpenOptions::new().write(true).open(&path))
                .and_then(|file| file.set_len(1))
                .unwrap(),
            false => std::fs::remove_file(&path).unwrap(),
        }
        let memory = buffers[1].range(UNIT as u32).unwrap();
        // SAFETY: as for the first write; a refusal ends the obligation at once.
        let refused = unsafe { held.submit_write(token(2), units(10, 1), memory) };
        assert_eq!(refused, Err(GONE), "cut {cut}");
        assert_eq!(control.accepted(Operation::Write), 1, "cut {cut}");
        assert!(writes.borrow().latched() && held.lost(), "cut {cut}");
        let bytes = held.geometry().capacity;
        let mut relayed =
            Relayed::over(Capped::new(held, bytes).unwrap_or_else(|_| panic!("a cap")));
        let word = relayed.loss_word().expect("the relay's word");
        assert_eq!(
            (relayed.lost(), word.is_lost(), control.gone()),
            (true, false, false),
            "cut {cut}: the relay's loss query reads the record's latch, and its word reads the inner driver's alone"
        );
        control.set_quiesce(QuiesceMode::Reset);
        assert_eq!(relayed.quiesce(), QuiesceStatus::Stopped);
    }
}

/// PASS-THROUGH of the methods the trait defaults: the wrapper forwards a service, a medium admission and the
/// reach statement, and reports the inner driver's loss beside its own latch.
#[test]
fn the_wrapper_forwards_the_defaulted_methods_and_the_inner_driver_s_loss() {
    let Wrapped {
        mut held,
        control,
        writes,
        ..
    } = wrapped(config_for(41));
    let calls = control.driver_calls();
    held.service();
    assert_eq!(control.driver_calls(), calls + 1, "the service");
    held.admit_medium(&Fenced::assumed());
    assert_eq!(control.admissions(), 1);
    assert!(held.single_reach().is_none());
    let pair = Run::of(1).pair;
    control.state_single_reach(pair, crate::failover::records::Reach::Instance);
    assert!(held.single_reach().is_some(), "the reach statement");
    assert!(!held.lost());
    control.set_gone();
    assert!(held.lost() && !writes.borrow().latched());
}

/// PASS-THROUGH of the loss word: the wrapper hands on the inner driver's own word, so a holder that took it
/// ahead of a device loss reads the loss with no further call through the wrapper. The relay over the adapter's
/// driver therefore holds a word under a recorded tenure, as it does over the plain adapter's driver.
#[test]
fn the_wrapper_hands_on_the_inner_driver_s_loss_word() {
    let Wrapped { held, control, .. } = wrapped(config_for(43));
    let word = held.loss_word().expect("the inner driver's word");
    assert!(!word.is_lost());
    control.set_gone();
    assert!(word.is_lost(), "a word taken ahead of the loss reads it");

    let (disk, control) = attached(config_for(44));
    let cap = disk.geometry().capacity;
    let capped = Capped::new(disk, cap).unwrap_or_else(|_| panic!("a cap"));
    let writes = Writes::over(Box::new(Journaled(Rc::default())));
    let mut recording = Recording::new(Doubled::new(), writes);
    let pair = Run::of(1).pair;
    let handed =
        <Recording<Doubled> as Inside<'_, Simulated<'_>>>::wrap(&mut recording, capped, pair);
    let relayed = Relayed::over(handed);
    let word = relayed.loss_word().expect("the relay's word");
    assert!(!word.is_lost());
    control.set_gone();
    assert!(word.is_lost(), "the relay's word reads the driver's loss");
}

type Simulated<'a> = super::super::cell::sim::Sim<'a>;

/// The adapter puts the wrapper inside the cap: the driver it hands out reports the cap, refuses a range past it
/// ahead of the record, and comes back as the rig's own capped driver.
#[test]
fn the_adapter_wraps_inside_the_cap_and_gives_the_rig_its_capped_driver_back() {
    let (disk, control) = attached(config_for(23));
    let cap = disk.geometry().capacity - UNIT;
    let capped = Capped::new(disk, cap).unwrap_or_else(|_| panic!("a cap"));
    let kept = Rc::new(Kept::default());
    let writes = Writes::over(Box::new(Journaled(Rc::clone(&kept))));
    let mut recording = Recording::new(Doubled::new(), writes);
    let pair = Run::of(1).pair;
    let mut handed =
        <Recording<Doubled> as Inside<'_, Simulated<'_>>>::wrap(&mut recording, capped, pair);
    assert_eq!(handed.geometry().capacity, cap);
    let arena = arena();
    let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let memory = buffer.range(UNIT as u32).unwrap();
    let past = DeviceRange::new(cap, UNIT as u32).unwrap();
    // SAFETY: the simulated device reaches the buffer only on this thread inside driver and control calls; a refusal ends the obligation at once.
    let refused = unsafe { handed.submit_write(token(1), past, memory) };
    assert_eq!(
        refused.map_err(|refusal| refusal.reason),
        Err(RefusalReason::InvalidRange)
    );
    let lines = kept.durable();
    assert!(
        lines.len() == 1 && lines[0].get("profile").is_some(),
        "the cap refuses ahead of the record, which holds the attach's line alone: {lines:?}"
    );
    assert_eq!(kept.bytes.borrow().len(), kept.durable.get());
    assert_eq!(control.accepted(Operation::Write), 0);
    let back = <Recording<Doubled> as Inside<'_, Simulated<'_>>>::unwrap(&mut recording, handed);
    assert_eq!(back.geometry().capacity, cap);
    assert!(!recording.latched());
}

/// The record's creation ends its header with the line feed only behind the sync of the file and of the
/// directory. A creation whose directory sync fails leaves a first line the header's reading refuses, and the
/// name then admits no second creation; a whole creation leaves the header a later tenure reads.
#[test]
fn a_creation_cut_ahead_of_its_directory_sync_leaves_no_header_that_reads() {
    let scratch = Scratch::new();
    SCRIPT.set(Some(Script {
        outcomes: vec![(RecordStep::DirectorySync, Scripted::Errno(libc::EIO))],
        reached: Vec::new(),
        observe: Box::new(|_| {}),
    }));
    let begun = Writes::begin(scratch.path(), &header());
    let reached = SCRIPT.take().expect("the script this case set").reached;
    let failed = (RecordStep::DirectorySync, Some(Scripted::Errno(libc::EIO)));
    assert_eq!(
        reached.last(),
        Some(&failed),
        "premise: the directory sync fails"
    );
    assert!(begun.is_err());
    let line = header().line();
    let left = std::fs::read_to_string(scratch.path().join(WRITES)).unwrap();
    assert_eq!(
        left,
        line.trim_end_matches('\n'),
        "the header without its line feed"
    );
    assert!(standing(scratch.path()).unwrap_err().contains("no header"));
    let again = Writes::begin(scratch.path(), &header()).map(|_| ());
    assert_eq!(
        again.map_err(|error| error.kind()),
        Err(io::ErrorKind::AlreadyExists)
    );
    let whole = Scratch::new();
    assert_eq!(standing(whole.path()), Ok(None));
    drop(Writes::begin(whole.path(), &header()).unwrap());
    assert_eq!(standing(whole.path()), Ok(Some(header())));
    assert_eq!(
        std::fs::read_to_string(whole.path().join(WRITES)).unwrap(),
        line
    );
}

/// The record's file holds its name ahead of each append and syncs each line with a data sync, and its creation
/// syncs the file and then the directory ahead of the header's line feed. No case can see a sync call, so this
/// one holds the source to the order.
#[test]
fn the_record_s_file_syncs_each_line_and_its_creation_syncs_the_file_then_the_directory() {
    let source = include_str!("hold.rs");
    let body = |from: &str| {
        let body = &source[source.find(from).expect(from)..];
        &body[..body.find("\n}\n").unwrap()]
    };
    let file = body("\nimpl Journal for Filed {");
    let at = |body: &str, text: &str| {
        assert_eq!(body.matches(text).count(), 1, "{text}");
        body.find(text).unwrap()
    };
    let held = at(file, "state::installed(&self.path, &self.file)?;");
    let appended = at(file, "self.file.write_all(bytes)?;");
    assert!(
        held < appended && appended < at(file, "self.file.sync_data()"),
        "{file}"
    );
    let line = body("\n    fn line(&mut self, value: &Value) -> bool {");
    let synced = "(self.journal.append(line.as_bytes())).and_then(|()| self.journal.sync())";
    at(line, synced);
    let begin =
        body("\n    pub(crate) fn begin(dir: &Path, header: &Header) -> io::Result<Self> {");
    let steps = [
        "filed.append(stated.as_bytes())?;",
        "filed.file.sync_all()?;",
        "state::sync_directory(dir)?;",
        "filed.append(feed.as_bytes())?;",
        "filed.sync()?;",
    ];
    let order: Vec<usize> = steps.iter().map(|step| at(begin, step)).collect();
    assert!(order.is_sorted(), "{begin}");
}

/// A gated tenure through the recording adapter over the journal double, filled and cut by a kill. It returns the
/// breaches of RECORD-AHEAD in two lists: those [`watched`] found at the tenure's syncs, and the one at its end.
fn cut_tenure(idle: bool) -> (Vec<String>, Vec<String>) {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let devices = Rc::new(RefCell::new(Vec::new()));
    let attached = Rc::clone(&devices);
    rig.watch = Some(Box::new(move |control| {
        attached.borrow_mut().extend(control.cloned());
    }));
    let kept = Rc::new(Kept::default());
    kept.idle.set(idle);
    let at_entry = watched(&kept, Rc::clone(&devices));
    let mut behind = Vec::new();
    let writes = Writes::over(Box::new(Journaled(Rc::clone(&kept))));
    let mut recording = Recording::new(Doubled::new(), writes);
    let first = killed(&setup, &mut rig, &mut recording, false);
    assert_eq!(first.tenured.open, Opened::Cold, "{:?}", first.tenured);
    assert!(first.filled.is_err(), "the kill cut the fill");
    assert!(!recording.latched());
    let (taken, durable) = (taken(&devices.borrow()), kept.durable());
    if taken != passed(&durable) {
        let breach = format!("the medium took {taken:?} and the whole record states {durable:?}");
        behind.push(breach);
    }
    if !idle {
        let (writes, completed) = (stated(&durable, "write"), stated(&durable, "completed"));
        assert!(writes.len() > 100, "the fill's segments: {}", writes.len());
        assert!(
            completed.len() < writes.len(),
            "the kill left writes in flight"
        );
        assert!(completed_once(&durable, false) && !completed.is_empty());
    }
    (at_entry.take(), behind)
}

/// RECORD-AHEAD over a tenure: at each sync's entry, where the newest line is not yet durable, the writes the
/// medium took are a prefix of those the durable record states, and at the kill they are all of them. The
/// control is a journal whose sync makes nothing durable, which each of the two judgments refuses.
#[test]
fn a_tenure_cut_at_any_sync_leaves_a_durable_record_that_lacks_no_write_the_medium_took() {
    assert_eq!(cut_tenure(false), (Vec::new(), Vec::new()));
    let (at_entry, behind) = cut_tenure(true);
    assert!(!at_entry.is_empty(), "a sync that makes nothing durable");
    assert!(!behind.is_empty(), "a sync that makes nothing durable");
}

/// LATCH over a tenure: the journal's syncs fail once the durable record states a write. The tenure ends
/// unopened, the record reads latched, and the one write the medium took is the one the durable record states.
/// The write is the fresh sequence's activation write: its completion stays with the wrapper, so the fencer's
/// table keeps the command and the rig contains its driver with no stop and an unproven end.
#[test]
fn a_tenure_whose_record_latches_ends_with_no_write_the_durable_record_lacks() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let devices = Rc::new(RefCell::new(Vec::new()));
    let attached = Rc::clone(&devices);
    rig.watch = Some(Box::new(move |control| {
        attached.borrow_mut().extend(control.cloned());
    }));
    let kept = Rc::new(Kept::default());
    let failing = Rc::downgrade(&kept);
    *kept.ahead.borrow_mut() = Some(Box::new(move |durable| {
        let kept = failing.upgrade().expect("the journal double");
        kept.unsynced.set(!stated(durable, "write").is_empty());
    }));
    let writes = Writes::over(Box::new(Journaled(Rc::clone(&kept))));
    let mut recording = Recording::new(Doubled::new(), writes);
    let tenured = tenured_by(&mut rig, &mut recording, &setup, Run::of(1));
    assert!(recording.latched());
    assert_eq!(tenured.open, Opened::Refused, "{tenured:?}");
    let unproven = Stopped::Unproven("fencer-table".to_owned());
    assert_eq!(tenured.stopped, unproven, "{tenured:?}");
    assert_eq!(
        (devices.borrow().len(), rig.stops, rig.contained),
        (1, 0, 1)
    );
    let (taken, durable) = (taken(&devices.borrow()), kept.durable());
    assert_eq!(
        taken.len(),
        1,
        "the write behind the one durable write line"
    );
    assert_eq!(passed(&durable), taken, "{durable:?}");
}

/// A tenure through the recording adapter over the record's own file opens cold and stops clean: the rig
/// gets each driver back and stops it. The file states the fresh sequence's activation write and root-area
/// commands, each write completed once under its own number (the control: one completion line dropped, one
/// renumbered), and the digests of each write no later write covers are the medium's.
#[test]
fn a_recorded_tenure_opens_and_stops_clean_and_its_file_states_what_the_medium_holds() {
    use crate::failover::records::ACTIVATION_UNIT;
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    let writes = Writes::begin(&setup.state, &header()).unwrap();
    let mut recording = Recording::new(Doubled::new(), writes);
    let tenured = tenured_by(&mut rig, &mut recording, &setup, Run::of(1));
    assert_eq!(
        (tenured.open, &tenured.stopped),
        (Opened::Cold, &Stopped::Clean),
        "{tenured:?}"
    );
    assert_eq!(
        rig.stops,
        drivers.get(),
        "each driver came back to the rig's stop"
    );
    assert!(!recording.latched());
    let lines = filed(&setup.state);
    let ranges: Vec<(u64, u64)> = (lines.iter())
        .filter(|line| line.get("write").is_some())
        .map(|line| {
            (
                line["start"].as_u64().unwrap(),
                line["len"].as_u64().unwrap(),
            )
        })
        .collect();
    let starts: Vec<u64> = ranges.iter().map(|(start, _)| *start).collect();
    assert!(starts.contains(&(ACTIVATION_UNIT * UNIT)), "{starts:?}");
    assert!(
        starts.iter().any(|start| *start < ROOT_UNITS * UNIT),
        "{starts:?}"
    );
    assert!(
        !stated(&lines, "read").is_empty(),
        "a read of the root area"
    );
    let oks: Vec<bool> = (lines.iter())
        .filter(|line| line.get("completed").is_some())
        .map(|line| line["ok"].as_bool().unwrap())
        .collect();
    assert_eq!(oks, vec![true; ranges.len()], "each write completed");
    assert!(
        completed_once(&lines, true),
        "each write's completion, once"
    );
    let completed = |line: &Value| line.get("completed").is_some();
    let last = lines.iter().rposition(completed).unwrap();
    let (mut dropped, mut renumbered) = (lines.clone(), lines.clone());
    dropped.remove(last);
    renumbered[last]["completed"] = stated(&lines, "completed")[0].clone();
    assert!(!completed_once(&dropped, true) && !completed_once(&renumbered, false));
    let media = rig.media.borrow();
    let written = lines.iter().filter(|line| line.get("write").is_some());
    let mut held = 0;
    for (at, line) in written.enumerate() {
        let (start, len) = ranges[at];
        let covered = |(later, span): &(u64, u64)| *later < start + len && start < later + span;
        if ranges[at + 1..].iter().any(covered) {
            continue;
        }
        let bytes = &media[start as usize..(start + len) as usize];
        let digests: Vec<Value> = bytes
            .chunks(PIECE)
            .map(|piece| json!(sha256_of(piece)))
            .collect();
        assert_eq!(line["sha256"], Value::Array(digests), "{line}");
        held += 1;
    }
    assert!(held > 0, "a write no later write covers");
}

/// A record that arms a hold states, in one line behind its header and ahead of its first attach's
/// line, the regions the hold was armed by: the first byte of the delta region and of the payload under
/// the arming's layout, with the record's instant. A record that arms no hold states nothing.
#[test]
fn a_record_that_arms_a_hold_states_the_hold_s_regions_behind_its_header() {
    let scratch = Scratch::new();
    let mut plain = Writes::begin(scratch.path(), &header()).unwrap();
    assert!(!plain.regioned(), "no hold armed");
    assert!(
        !plain.latched() && filed(scratch.path()).is_empty(),
        "and no line"
    );
    let holding = holding(Instant::SuffixLanded);
    let lines = holding.lines();
    let regions = json!({ "armed": {
        "instant": "suffix-landed", "delta": 21 * UNIT, "payload": 32 * UNIT,
    } });
    assert_eq!(
        lines.first(),
        Some(&regions),
        "the regions of the cases' layout"
    );
    let (armed, attaches) = (stated(&lines, "armed"), stated(&lines, "attach"));
    assert_eq!((armed.len(), attaches.len()), (1, 1), "{lines:?}");
    assert!(
        lines[1].get("attach").is_some(),
        "ahead of the attach's line"
    );
}

/// The gated tenure composes the record once: it begins the record through `recorded`, runs the recorded tenure
/// through `takeover::tenured`, which is `hold::tenured` where no takeover arms it, and counts a latched record as a tenure that did not serve.
#[test]
fn the_gated_tenure_runs_recorded_where_it_begins_a_record_and_fails_where_the_record_latched() {
    let source = include_str!("commands.rs");
    let body = &source[source.find("\nfn tenure(").unwrap()..];
    let body = &body[..body.find("\n}\n").unwrap()];
    let at = |text: &str| {
        assert_eq!(body.matches(text).count(), 1, "{text}");
        body.find(text).unwrap()
    };
    let parked = at("let held = |arming| holding(arming, shape, pattern, instants::parked());");
    let begun = at("recorded(base, ordinal, armed).map(held)");
    assert!(parked < begun, "{body}");
    let arms = "writes.arm(&sized.layout, park)";
    assert_eq!(source.matches(arms).count(), 1, "the hold's one arming");
    let ran = at("takeover::tenured(&mut rig, direct, arming, gated, taking);");
    assert!(begun < ran, "{body}");
    assert!(ran < at("parted && served && !latched"), "{body}");
}

/// The layout of the cases of a hold: the delta region begins at unit 21 and the payload at unit 32.
const LAYOUT: crate::failover::records::Layout = crate::failover::records::Layout {
    units: 32,
    slots: 3,
    slot_units: 4,
    entries: 1,
};

/// The lines of the writes record of `dir` behind its header, whatever instant the header states: each
/// ends with its line feed and parses.
fn lines_behind(dir: &Path) -> Vec<Value> {
    let text = std::fs::read_to_string(dir.join(WRITES)).unwrap();
    let whole = |line: &str| -> Value {
        serde_json::from_str(line.strip_suffix('\n').expect("a whole line")).unwrap()
    };
    text.split_inclusive('\n').skip(1).map(whole).collect()
}

/// A record begun under an instant in a scratch directory of its own and armed over [`LAYOUT`], with the
/// wrapper of one driver over it, the simulated one or a driver around it. The hold's park counts its
/// calls. A case declares its arena and its buffers ahead of this value, so they outlive the driver, and
/// ends each row that may owe a command with [`Holding::stopped`].
struct Holding<D = SimDisk> {
    scratch: Scratch,
    writes: Rc<RefCell<Writes>>,
    held: HoldAt<D>,
    control: SimControl,
    parks: Rc<Cell<u32>>,
}

/// A [`Holding`] over the simulated driver, whose hold's turn ticks the device.
fn holding(instant: Instant) -> Holding {
    holding_over(instant, |disk| disk, |device| device.tick(64))
}

/// A [`Holding`] over the driver `inner` makes of the simulated one. `turn` runs between two looks for the
/// completion of the read at the hold, with the device's control.
fn holding_over<D: Disk>(
    instant: Instant,
    inner: impl FnOnce(SimDisk) -> D,
    turn: impl Fn(&SimControl) + 'static,
) -> Holding<D> {
    let scratch = Scratch::new();
    let begun = Header {
        instant,
        ..header()
    };
    let mut writes = Writes::begin(scratch.path(), &begun).unwrap();
    let (disk, control) = attached(config_for(29));
    let parks = Rc::new(Cell::new(0_u32));
    let (parked, device) = (Rc::clone(&parks), control.clone());
    let park = Box::new(move || parked.set(parked.get() + 1));
    let hold = writes.arm(&LAYOUT, park).expect("a record's hold");
    hold.turn = Box::new(move || turn(&device));
    // The command that arms a record's hold has the record state that hold's regions.
    assert!(writes.regioned(), "the line of the hold's regions");
    let writes = Rc::new(RefCell::new(writes));
    let held = HoldAt::new(inner(disk), Rc::clone(&writes));
    Holding {
        scratch,
        writes,
        held,
        control,
        parks,
    }
}

impl<D: Disk> Holding<D> {
    /// The record's lines behind its header, each a whole line of the record.
    fn lines(&self) -> Vec<Value> {
        lines_behind(self.scratch.path())
    }

    /// The trip record that stands in the case's directory.
    fn trip(&self) -> Option<super::hold::Trip> {
        super::hold::Trip::standing(self.scratch.path()).expect("the trip record's name reads")
    }

    /// Ticks the device and picks, and returns the completions handed on.
    fn completions(&mut self) -> Vec<Completion> {
        let mut out = Vec::with_capacity(16);
        self.control.tick(64);
        self.held
            .pick_completions(&mut CompletionSink::new(&mut out, 16));
        out
    }

    /// Ticks the device and picks, and returns the tokens of the completions handed on.
    fn picked(&mut self) -> Vec<u64> {
        let done = self.completions();
        done.iter().map(|done| done.token.raw()).collect()
    }

    /// Proves the driver's stop, behind which no command holds a buffer of the case.
    fn stopped(&mut self) {
        self.control.set_quiesce(QuiesceMode::Reset);
        assert_eq!(self.held.quiesce(), QuiesceStatus::Stopped);
    }

    /// Whether the record is latched, whether a hold stands, and the count of the park's calls.
    fn stands(&self) -> (bool, bool, u32) {
        let record = self.writes.borrow();
        (record.latched(), record.parked(), self.parks.get())
    }
}

/// Each state holds its own write among a tenure's writes, by the layout's regions and the writes ahead of
/// it, and once that hold's line stands the record takes no line. The tenure writes the units 0, 8, 1, 21,
/// 32, 44, 36, 12, 20 and 21 in that order, a write on each side of each region's edge: the first root
/// slot, the activation record just past the root area, the other root slot, one block behind the first,
/// the delta region's first
/// unit behind no fill, the payload's first unit, a later payload unit, one below it, a checkpoint slot's
/// unit, the last unit below the delta region, and the delta region's first unit behind the fill. The
/// table states which of them each state holds and whether it keeps it. A kept write has no line of its
/// own, and a landed one has the record's last. The caller's sink holds the completions of the writes
/// ahead of the held one and no other, also behind a further pick. Where the trip record does not
/// publish, here over a directory at its name, the hold's line stands, the record is latched and no park
/// is called.
///
/// Each write lends bytes of its own, and each unit holds other bytes of its own ahead of the tenure. The
/// trip record that publishes states, unaltered, the held write's bytes as `new` and as `old` what the
/// range held at the hold: the unit's bytes from ahead of the tenure, and for the delta region's first
/// unit behind the fill the bytes of the tenure's earlier write of that unit. The medium holds the old
/// image behind a kept write and the new one behind a landed one, and behind the stop each write's
/// buffer holds what it lent.
#[test]
fn each_state_holds_its_own_write_among_a_tenure_s_writes() {
    let order = [0_u64, 8, 1, 21, 32, 44, 36, 12, 20, 21];
    let held_at = [
        (Instant::ActivationWrite, 1, true),
        (Instant::RootSlotWrite, 0, true),
        (Instant::RootSlotLanded, 2, false),
        (Instant::SegmentWrite, 4, true),
        (Instant::SegmentLanded, 4, false),
        (Instant::HeaderWrite, 6, true),
        (Instant::HeaderLanded, 6, false),
        (Instant::SuffixWrite, 9, true),
        (Instant::SuffixLanded, 9, false),
    ];
    let states = held_at.map(|(instant, ..)| instant);
    assert_eq!(states, Instant::ALL, "each of the nine states");
    let arena = arena_with(4, order.len() as u32);
    let patterned = |modulus: usize, with: u8| -> Vec<u8> {
        (0..IO_UNIT).map(|at| (at % modulus) as u8 ^ with).collect()
    };
    let lent = |number: usize| patterned(251, number as u8 + 1);
    let stood = |unit: u64| patterned(241, 0x80 | unit as u8);
    let buffers: Vec<_> = (0..order.len())
        .map(|number| {
            let mut buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
            buffer.bytes_mut()[..IO_UNIT].copy_from_slice(&lent(number));
            buffer
        })
        .collect();
    let rows = held_at.into_iter();
    for ((instant, at, kept), published) in rows.flat_map(|row| [(row, true), (row, false)]) {
        let name = instant.name();
        assert_eq!(instant.keeps(), kept, "{name}");
        let mut case = holding(instant);
        let media = case.control.shared_media();
        for unit in order {
            let place = unit as usize * IO_UNIT;
            media.borrow_mut()[place..place + IO_UNIT].copy_from_slice(&stood(unit));
        }
        if !published {
            std::fs::create_dir(case.scratch.path().join(TRIP)).unwrap();
        }
        let mut handed = Vec::new();
        for (number, (unit, buffer)) in order.into_iter().zip(&buffers).enumerate() {
            let memory = buffer.range(UNIT as u32).unwrap();
            // SAFETY: the simulated device reaches a buffer only on this thread inside driver and control calls, each write has a buffer of its own, and the buffers, declared ahead of the driver, stand until the stop the row proves.
            let _ = unsafe {
                case.held
                    .submit_write(token(number as u64 + 1), units(unit, 1), memory)
            };
            handed.extend(case.picked());
        }
        handed.extend(case.picked());
        let ahead: Vec<u64> = (1..=at as u64).collect();
        assert_eq!(handed, ahead, "{name}: the writes ahead of the held one");
        let lines = case.lines();
        let last = &lines.last().expect("the hold's line")["held"];
        let named = (last["start"].as_u64(), last["kept"].as_bool());
        assert_eq!(named, (Some(order[at] * UNIT), Some(kept)), "{name}");
        let passed = stated(&lines, "write").len();
        assert_eq!(passed, at + usize::from(!kept), "{name}: {lines:?}");
        let stands = (true, published, u32::from(published));
        assert_eq!(case.stands(), stands, "{name}");
        let trip = Trip::standing(case.scratch.path());
        assert_eq!(
            trip.as_ref().is_ok_and(|trip| trip.is_some()),
            published,
            "{name}"
        );
        let earlier = order[..at].iter().rposition(|unit| *unit == order[at]);
        let old = earlier.map_or_else(|| stood(order[at]), lent);
        if let Ok(Some(trip)) = trip {
            assert_eq!(
                trip.new,
                [sha256_of(&lent(at))],
                "{name}: the write's bytes"
            );
            assert_eq!(trip.old, [sha256_of(&old)], "{name}: what the range held");
        }
        let range = order[at] as usize * IO_UNIT;
        let behind = if kept { old } else { lent(at) };
        let holds = media.borrow()[range..range + IO_UNIT] == behind[..];
        assert!(holds, "{name}: the medium behind the hold");
        case.stopped();
        for (number, buffer) in buffers.iter().enumerate() {
            let whole = buffer.bytes()[..IO_UNIT] == lent(number)[..];
            assert!(whole, "{name}: the buffer of write {number}");
        }
    }
}

/// A landed write's arming ends as well where its completion cannot come: at a stop of the driver ahead of
/// it, and at a later submit under its token behind a submit that unwound. Each leaves its `unheld` line
/// and no trip record and calls no park. The read submitted under the token latches the record behind that
/// line: the wrapper returns `Err(GONE)` before the read reaches the device, because the driver may hold
/// the write that unwound. A pick that unwinds while the read at the hold is outstanding leaves the
/// record latched, with no line of a hold.
#[test]
fn a_landed_write_s_arming_ends_at_a_stop_and_at_its_token_s_reuse_and_an_unwound_read_latches() {
    let rows = [
        (
            None,
            "the driver stopped ahead of the held write's completion",
        ),
        (Some((1, Unwind::Submit)), "its token is submitted again"),
        (Some((0, Unwind::Pick)), ""),
    ];
    let arena = arena();
    let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let memory = buffer.range(UNIT as u32).unwrap();
    for (unwinds, why) in rows {
        let mut case = holding(Instant::SegmentLanded);
        // The read at the hold is the wrapper's first submit and the held write its second.
        if let Some((skips, at)) = unwinds {
            case.control.unwind_after(skips, Some(at));
        }
        let submitted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            // SAFETY: the simulated device reaches the buffer only on this thread inside driver and control calls, and the buffer, declared ahead of the driver, stands until the stop the row proves.
            unsafe { case.held.submit_write(token(1), units(40, 1), memory) }
        }));
        assert_eq!(submitted.is_err(), unwinds.is_some(), "{why}");
        let unwound = unwinds.is_some_and(|(_, at)| at == Unwind::Pick);
        assert_eq!(case.writes.borrow().latched(), unwound, "{why}");
        match unwinds {
            None => case.stopped(),
            Some((1, _)) => {
                // SAFETY: as above; the device queued no command of the write that unwound.
                let again = unsafe { case.held.submit_read(token(1), units(44, 1), memory) };
                assert_eq!(again, Err(GONE), "{why}: the read under the token");
                assert!(case.writes.borrow().latched(), "{why}");
                assert_eq!(case.picked(), [0_u64; 0], "{why}");
            }
            Some(_) => {}
        }
        let lines = case.lines();
        let told: Vec<&str> = (stated(&lines, "unheld").iter())
            .filter_map(|line| line["why"].as_str())
            .collect();
        assert_eq!(told.len(), usize::from(!unwound), "{why}: {lines:?}");
        assert!(told.iter().all(|told| told.contains(why)), "{why}");
        assert!(stated(&lines, "held").is_empty(), "{why}: {lines:?}");
        assert_eq!((case.trip(), case.parks.get()), (None, 0), "{why}");
        if unwinds.is_some() {
            case.stopped();
        }
    }
}

/// An arming that ends with no hold leaves its line in the record and no trip record, calls no park, and
/// the tenure runs on as one that holds nothing: the write passes on with the bytes its caller lent, and
/// a later write that the instant would name is not held. The rows: a read at the hold that the driver
/// refuses, one the device fails behind a part of its transfer, a landed write that the driver refuses,
/// and a landed write whose completion states no whole transfer, which is handed on behind its own line
/// with the status the device gave. The first two rows hold the write at the activation record's unit,
/// which a later write takes again: an arming that stood on would hold that one.
#[test]
fn an_arming_that_ends_with_no_hold_leaves_its_line_and_no_trip_record() {
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Ended {
        ReadRefused,
        ReadFailed,
        WriteRefused,
        Unlanded,
    }
    let failed = DeviceStatus::Kernel(-5);
    let full = SubmitRefusal {
        reason: RefusalReason::QueueFull,
        code: Some(7),
    };
    let rows = [
        (
            Ended::ReadRefused,
            Instant::ActivationWrite,
            "the driver refused the read: QueueFull",
        ),
        (
            Ended::ReadFailed,
            Instant::ActivationWrite,
            "the device failed the read: ",
        ),
        (
            Ended::WriteRefused,
            Instant::SegmentLanded,
            "the driver refused the held write: QueueFull",
        ),
        (
            Ended::Unlanded,
            Instant::SegmentLanded,
            "states no whole transfer: Kernel(-5)",
        ),
    ];
    let arena = arena();
    let mut buffers: Vec<_> = (0..2)
        .map(|_| arena.acquire(PoolKind::ReceiveWrite).unwrap())
        .collect();
    // Each write's bytes are its own, and none are the bytes its range holds.
    let (lent, stood) = ([0xa5_u8, 0x5a], 0x11_u8);
    for (ended, instant, why) in rows {
        let (first, next) = if instant.keeps() { (8, 8) } else { (40, 36) };
        for (buffer, byte) in buffers.iter_mut().zip(lent) {
            buffer.bytes_mut()[..IO_UNIT].fill(byte);
        }
        let memory = |at: usize| buffers[at].range(UNIT as u32).unwrap();
        let turned = Cell::new(false);
        let turn = move |device: &SimControl| {
            // The read at the hold is with the device: the row's fault meets it, or the write behind it.
            if !turned.replace(true) {
                match ended {
                    Ended::ReadFailed => {
                        device.fault(token(1), Fault::PartialReadFailure { sectors: 1 });
                    }
                    Ended::WriteRefused => device.refuse_next(full),
                    Ended::ReadRefused | Ended::Unlanded => {}
                }
            }
            device.tick(64);
        };
        let mut case = holding_over(instant, |disk| disk, turn);
        let media = case.control.shared_media();
        for unit in [first, next] {
            let at = (unit * UNIT) as usize;
            media.borrow_mut()[at..at + IO_UNIT].fill(stood);
        }
        if ended == Ended::ReadRefused {
            case.control.refuse_next(full);
        }
        // SAFETY: the simulated device reaches a buffer only on this thread inside driver and control calls, each write has a buffer of its own, and the buffers, declared ahead of the driver, stand until the stop the row proves.
        let submitted = unsafe { case.held.submit_write(token(1), units(first, 1), memory(0)) };
        let refused = (ended == Ended::WriteRefused).then_some(full);
        assert_eq!(submitted.err(), refused, "{ended:?}");
        if ended == Ended::Unlanded {
            case.control.fault(token(1), Fault::Status(failed));
        }
        let mut done = case.completions();
        // The later write is one the first two rows' state names again, and one the landed rows' state
        // names no more: with the arming ended it passes on.
        // SAFETY: as above.
        unsafe { case.held.submit_write(token(2), units(next, 1), memory(1)) }.unwrap();
        done.extend(case.completions());
        let whole = |done: &Completion| {
            done.status.classify(UNIT as u32) == crate::storage::Classification::Success
        };
        let handed: Vec<(u64, bool)> = (done.iter())
            .map(|done| (done.token.raw(), whole(done)))
            .collect();
        let passed = match ended {
            Ended::WriteRefused => vec![(2, true)],
            Ended::Unlanded => vec![(1, false), (2, true)],
            Ended::ReadRefused | Ended::ReadFailed => vec![(1, true), (2, true)],
        };
        assert_eq!(handed, passed, "{ended:?}: each passed write's completion");
        if ended == Ended::Unlanded {
            assert_eq!(done[0].status, failed, "the status the device gave");
        }
        let lines = case.lines();
        let unheld = stated(&lines, "unheld");
        assert_eq!(unheld.len(), 1, "{ended:?}: {lines:?}");
        let line = unheld[0];
        let named = (
            line["instant"].as_str(),
            line["start"].as_u64(),
            line["len"].as_u64(),
        );
        let ranged = (Some(instant.name()), Some(first * UNIT), Some(UNIT));
        assert_eq!(named, ranged, "{ended:?}");
        let told = line["why"].as_str().unwrap();
        assert!(told.contains(why), "{ended:?}: {line}");
        assert!(stated(&lines, "held").is_empty(), "{ended:?}");
        // Each write passed on with the bytes its caller lent, whatever the read at the hold left in
        // its buffer: its line states them, and the range of the later write holds them.
        let digests: Vec<Value> = (lines.iter())
            .filter(|line| line.get("write").is_some())
            .map(|line| line["sha256"][0].clone())
            .collect();
        let own = lent.map(|byte| json!(sha256_of(&[byte; IO_UNIT])));
        assert_eq!(digests, own, "{ended:?}: both writes passed on");
        let at = (next * UNIT) as usize;
        let landed = media.borrow()[at..at + IO_UNIT]
            .iter()
            .all(|byte| *byte == lent[1]);
        assert!(
            landed,
            "{ended:?}: the later write's bytes stand in its range"
        );
        assert_eq!((case.trip(), case.stands()), (None, (false, false, 0)));
        // The record of an arming that ended replays: each line is one of the record's table.
        let text = std::fs::read(case.scratch.path().join(WRITES)).unwrap();
        assert!(super::reading::replay(&text).is_ok(), "{ended:?}");
        case.stopped();
    }
}

/// The read at the hold waits with the driver's other commands outstanding, and the completions its looks
/// pick ahead of its own are the caller's: they wait in the driver's order and are handed on at the
/// caller's next pick, each behind its line, once and no more. Two writes are with the driver when the
/// named one is submitted, and the device answers the later of them first. Behind a landed hold and behind
/// a read at the hold that failed, the caller's sink takes them in that order; behind a kept hold the
/// latch withholds them and they have no line. A second payload write submitted while the landed write's
/// completion is outstanding passes on and takes no hold: the trip record states the first.
#[test]
fn the_completions_picked_ahead_of_the_read_at_the_hold_reach_the_caller_in_the_driver_s_order() {
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Row {
        Kept,
        Landed,
        ReadFailed,
    }
    let arena = arena();
    let buffers: Vec<_> = (0..4)
        .map(|_| arena.acquire(PoolKind::ReceiveWrite).unwrap())
        .collect();
    let memory = |at: usize| buffers[at].range(UNIT as u32).unwrap();
    for row in [Row::Kept, Row::Landed, Row::ReadFailed] {
        let instant = match row {
            Row::Kept => Instant::SegmentWrite,
            Row::Landed | Row::ReadFailed => Instant::SegmentLanded,
        };
        let turned = Cell::new(false);
        let turn = move |device: &SimControl| {
            // The device answers the second of the earlier writes, then the first, then the read.
            if !turned.replace(true) {
                if row == Row::ReadFailed {
                    device.fault(token(3), Fault::Status(DeviceStatus::Kernel(-5)));
                }
                device.post(token(2));
                device.post(token(1));
            }
            device.tick(64);
        };
        let mut case = holding_over(instant, |disk| disk, turn);
        // SAFETY: the simulated device reaches a buffer only on this thread inside driver and control calls, each write has a buffer of its own, and the buffers, declared ahead of the driver, stand until the stop the row proves.
        unsafe { case.held.submit_write(token(1), units(12, 1), memory(0)) }.unwrap();
        // SAFETY: as above.
        unsafe { case.held.submit_write(token(2), units(16, 1), memory(1)) }.unwrap();
        // SAFETY: as above.
        let named = unsafe { case.held.submit_write(token(3), units(40, 1), memory(2)) };
        assert_eq!(named.is_err(), row == Row::Kept, "{row:?}");
        if row == Row::Landed {
            // SAFETY: as above.
            let second = unsafe { case.held.submit_write(token(4), units(44, 1), memory(3)) };
            assert_eq!(second, Ok(()), "a second payload write passes on");
        }
        let handed = [case.picked(), case.picked()].concat();
        let (taken, completed, held) = match row {
            Row::Kept => (vec![], vec![], Some(40 * UNIT)),
            Row::Landed => (vec![2, 1], vec![json!(1), json!(0)], Some(40 * UNIT)),
            Row::ReadFailed => (vec![2, 1, 3], vec![json!(1), json!(0), json!(2)], None),
        };
        assert_eq!(handed, taken, "{row:?}: the caller's sink");
        let lines = case.lines();
        let lined: Vec<Value> = (stated(&lines, "completed").into_iter().cloned()).collect();
        assert_eq!(lined, completed, "{row:?}: {lines:?}");
        assert_eq!(case.trip().map(|trip| trip.start), held, "{row:?}");
        case.stopped();
    }
}

/// A landed write's hold is its driver's. A second driver of the tenure that submits a write under the
/// same token, picks that write's completion and stops neither ends the hold nor trips it: its write
/// passes on behind its own lines, and the first driver's completion then leaves the trip record of the
/// first driver's write.
#[test]
fn a_second_driver_of_the_tenure_neither_ends_nor_trips_a_landed_write_s_hold() {
    let arena = arena();
    let buffers: Vec<_> = (0..2)
        .map(|_| arena.acquire(PoolKind::ReceiveWrite).unwrap())
        .collect();
    let memory = |at: usize| buffers[at].range(UNIT as u32).unwrap();
    let mut case = holding(Instant::SegmentLanded);
    let (disk, other) = attached(config_for(31));
    let mut second = HoldAt::new(disk, Rc::clone(&case.writes));
    // SAFETY: each simulated device reaches a buffer only on this thread inside driver and control calls, each write has a buffer of its own, and the buffers, declared ahead of both drivers, stand until the stops the case proves.
    unsafe { case.held.submit_write(token(1), units(40, 1), memory(0)) }.unwrap();
    // SAFETY: as above; the token is free on the second driver.
    unsafe { second.submit_write(token(1), units(44, 1), memory(1)) }.unwrap();
    other.tick(64);
    let mut out = Vec::with_capacity(4);
    second.pick_completions(&mut CompletionSink::new(&mut out, 4));
    let handed: Vec<u64> = out.iter().map(|done| done.token.raw()).collect();
    assert_eq!(handed, [1], "the second driver's own write");
    other.set_quiesce(QuiesceMode::Reset);
    assert_eq!(second.quiesce(), QuiesceStatus::Stopped);
    let lines = case.lines();
    assert!(stated(&lines, "unheld").is_empty(), "{lines:?}");
    assert_eq!((case.trip(), case.stands()), (None, (false, false, 0)));
    assert_eq!(case.picked(), [0_u64; 0], "the held write's completion");
    let held = case.trip().map(|trip| trip.start);
    assert_eq!((held, case.stands()), (Some(40 * UNIT), (true, true, 1)));
    case.stopped();
}

/// The trip record is published behind the mark of a pending publish and ahead of the park. Over a
/// record that was begun, the wrapper reaches in this order, each passing, each behind the hold's line
/// and each ahead of the park: the sync of the directory behind the mark's install, the trip record's
/// file sync, its rename and its directory's sync, and the unlink and the directory's sync of the mark's
/// removal. The mark stands at the rename, and at the park no entry stands at its name. A step that
/// fails ahead of the mark's removal leaves no park. Where the mark is not proven durable, no rename is
/// reached and no trip record is installed. Where a step of the trip record's own publish fails, no
/// trip record stands and the mark does. Where a step of the mark's removal fails behind a publish that
/// returned, the mark has left its name and the owner has parked behind the trip record: behind the
/// sync that failed a reader takes the record, and behind the unlink that failed the mark stands
/// aside and a reader refuses the record beside it. A hold's line that does not append, here over a
/// record that left its name, leaves no line of a hold, no mark and no trip record.
#[test]
fn the_trip_record_is_synced_and_installed_ahead_of_the_park_which_stands_only_beside_no_mark() {
    let arena = arena();
    let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let memory = buffer.range(UNIT as u32).unwrap();
    let eio = Scripted::Errno(libc::EIO);
    let sync = RecordStep::DirectorySync;
    let steps = [
        sync,
        RecordStep::FileSync,
        RecordStep::Rename,
        sync,
        RecordStep::Unlink,
        sync,
    ];
    for failing in [None, Some(0), Some(1), Some(2), Some(3), Some(4), Some(5)] {
        let mut case = holding(Instant::ActivationWrite);
        let dir = case.scratch.path().to_path_buf();
        let (parks, record) = (Rc::clone(&case.parks), dir.join(WRITES));
        let seen: Rc<RefCell<Vec<(u32, bool)>>> = Rc::default();
        let marked: Rc<Cell<Option<bool>>> = Rc::default();
        let (noted, at_rename, mark) = (Rc::clone(&seen), Rc::clone(&marked), dir.join(PENDING));
        // The script fails the step numbered `failing` at its own occurrence: the occurrences of its
        // kind ahead of it pass.
        let outcomes = failing.map_or_else(Vec::new, |at| {
            let ahead = steps[..at].iter().filter(|step| **step == steps[at]);
            let passes = ahead.map(|step| (*step, Scripted::Pass));
            passes.chain([(steps[at], eio)]).collect()
        });
        // The script stands only behind the record's creation, so its steps are the hold's publish.
        // At each step it notes the count of the park's calls and whether the hold's line stands, and
        // at the rename whether the mark stands.
        SCRIPT.set(Some(Script {
            outcomes,
            reached: Vec::new(),
            observe: Box::new(move |step| {
                let held = std::fs::read_to_string(&record)
                    .unwrap()
                    .contains("\"held\"");
                noted.borrow_mut().push((parks.get(), held));
                if step == RecordStep::Rename {
                    at_rename.set(Some(mark.exists()));
                }
            }),
        }));
        // SAFETY: the simulated device reaches the buffer only on this thread inside driver and control calls, and the buffer, declared ahead of the driver, stands until the stop the row proves.
        let kept = unsafe { case.held.submit_write(token(1), units(8, 1), memory) };
        let reached = SCRIPT.take().expect("the script this case set").reached;
        assert!(kept.is_err(), "{failing:?}: the write is kept");
        let behind = seen.borrow().iter().all(|at| *at == (0, true));
        assert!(behind && !seen.borrow().is_empty(), "{failing:?}: {seen:?}");
        let met: Vec<_> = (reached.iter())
            .filter(|(step, _)| steps.contains(step))
            .collect();
        let renamed = reached.iter().any(|(step, _)| *step == RecordStep::Rename);
        let at_rename = marked.get();
        assert_eq!(
            at_rename,
            renamed.then_some(true),
            "{failing:?}: {reached:?}"
        );
        let stands = (case.stands(), pending(&dir));
        match failing {
            None => {
                let passed = steps.map(|step| (step, None));
                assert_eq!(met, passed.iter().collect::<Vec<_>>(), "{reached:?}");
                assert_eq!(stands, ((true, true, 1), Ok(false)));
                assert!(case.trip().is_some());
            }
            Some(at) => {
                let failed = (steps[at], Some(eio));
                assert!(met.contains(&&failed), "premise: {reached:?}");
                // A step of the mark's removal fails behind the mark's leaving its name.
                let parked = at > 3;
                let stood = (true, parked, u32::from(parked));
                assert_eq!(stands.0, stood, "{failing:?}");
                // The trip record's rename is reached only behind a mark that is proven durable.
                assert_eq!(renamed, at > 1, "{failing:?}: {reached:?}");
                match at {
                    0 => assert!(!dir.join(TRIP).exists(), "no trip record is installed"),
                    1..=3 => {
                        assert_eq!(stands.1, Ok(true), "{failing:?}: the mark stays");
                        let refused = Trip::standing(&dir);
                        assert!(!matches!(refused, Ok(Some(_))), "{failing:?}: {refused:?}");
                        let entry = std::fs::read(dir.join(TRIP)).ok();
                        assert_eq!(entry, None, "{failing:?}: no trip record stands");
                    }
                    _ => {
                        // The cell's removal moved the mark from its name ahead of the step that
                        // failed, so the owner has parked. Behind the sync that failed the mark
                        // is unlinked and a reader takes the trip record; behind the unlink that
                        // failed the mark stands aside and a reader refuses the record.
                        assert_eq!(stands.1, Ok(false), "{failing:?}: the mark left its name");
                        let taken = Trip::standing(&dir);
                        let aside = format!("beside {PENDING}.{}.aside,", std::process::id());
                        match taken {
                            Ok(taken) => assert!(at == 5 && taken.is_some(), "{failing:?}"),
                            Err(why) => assert!(at == 4 && why.contains(&aside), "{why}"),
                        }
                    }
                }
            }
        }
        let lines = case.lines();
        let last = lines.last().and_then(|line| line.get("held"));
        assert!(last.is_some(), "{failing:?}: {lines:?}");
        case.stopped();
    }
    let mut case = holding(Instant::ActivationWrite);
    let dir = case.scratch.path().to_path_buf();
    std::fs::rename(dir.join(WRITES), dir.join("moved")).unwrap();
    // SAFETY: as above.
    let kept = unsafe { case.held.submit_write(token(1), units(8, 1), memory) };
    assert_eq!(kept, Err(GONE), "the hold's line did not append");
    assert_eq!((case.trip(), case.stands()), (None, (true, false, 0)));
    assert_eq!(pending(&dir), Ok(false), "no mark behind no hold's line");
    let left = std::fs::read_to_string(dir.join("moved")).unwrap();
    assert!(!left.contains("\"held\""), "{left}");
    case.stopped();
}

/// A trip record that a reader takes has a park behind it, whatever the mark's removal and the
/// withdrawal give. Behind a publish that returned, the mark's removal is failed behind the step that
/// takes the mark from its name: at the unlink of the entry it moved aside, and at the directory's sync
/// behind that unlink. The withdrawal of the trip record is kept from both of its steps: another name
/// holds the record's file, as where an operator kept it by a hard link, so the cut refuses it, and the
/// unlink of the record's name fails. No entry then stands at the mark's name and the whole trip record
/// stands: the owner has parked. Behind the sync that failed, the mark is unlinked and a reader takes
/// the record. Behind the unlink that failed, the mark stands at the name the removal moved it to, and
/// a reader refuses the record beside it, with a reason that names that entry; the park stands behind
/// the record all the same. Where another writer's entry stands at the
/// mark's name when the removal is reached, the removal leaves it and the owner does not park. The
/// withdrawal there moved the trip record's file from its name ahead of the unlink that failed, so no
/// record stands at that name and a reader takes none; the file is whole under its other names.
#[test]
fn a_trip_record_that_a_reader_takes_has_a_park_behind_it_whatever_the_mark_s_removal_gives() {
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Row {
        Unlink,
        Sync,
        Replaced,
    }
    let arena = arena();
    let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let memory = buffer.range(UNIT as u32).unwrap();
    let eio = Scripted::Errno(libc::EIO);
    let (unlink, sync) = (RecordStep::Unlink, RecordStep::DirectorySync);
    let other = b"another writer's\n";
    for row in [Row::Unlink, Row::Sync, Row::Replaced] {
        let mut case = holding(Instant::ActivationWrite);
        let dir = case.scratch.path().to_path_buf();
        let (trip, kept_at, mark) = (dir.join(TRIP), dir.join("kept"), dir.join(PENDING));
        // The directory syncs ahead of the removal's are the mark's install and the trip record's
        // publish. An unlink is the removal's own of the entry it moved aside, or the withdrawal's of
        // the trip record's name.
        let outcomes = match row {
            Row::Unlink => vec![(unlink, eio), (unlink, eio)],
            Row::Sync => {
                let passed = Scripted::Pass;
                let syncs = [(sync, passed), (sync, passed), (sync, eio)];
                let unlinks = [(unlink, passed), (unlink, eio)];
                [&syncs[..], &unlinks[..]].concat()
            }
            Row::Replaced => vec![(unlink, eio)],
        };
        let linked = Cell::new(false);
        SCRIPT.set(Some(Script {
            outcomes,
            reached: Vec::new(),
            observe: Box::new(move |step| {
                // Behind the trip record's own publish: another name takes the record's file, and in
                // the last row another writer's file takes the mark's name.
                if step == sync && trip.exists() && !linked.replace(true) {
                    std::fs::hard_link(&trip, &kept_at).unwrap();
                    if row == Row::Replaced {
                        std::fs::remove_file(&mark).unwrap();
                        std::fs::write(&mark, other).unwrap();
                    }
                }
            }),
        }));
        // SAFETY: the simulated device reaches the buffer only on this thread inside driver and control calls, and the buffer, declared ahead of the driver, stands until the stop the row proves.
        let kept = unsafe { case.held.submit_write(token(1), units(8, 1), memory) };
        let reached = SCRIPT.take().expect("the script this case set").reached;
        assert!(kept.is_err(), "{row:?}: the write is kept");
        let failed = reached.iter().filter(|(_, outcome)| *outcome == Some(eio));
        let failed: Vec<_> = failed.map(|(step, _)| *step).collect();
        let whole = Trip::parse(&std::fs::read_to_string(dir.join("kept")).unwrap());
        assert!(
            whole.is_some(),
            "{row:?}: premise: the trip record's file stands whole"
        );
        let (taken, parks) = (Trip::standing(&dir), case.stands().2);
        match row {
            Row::Unlink | Row::Sync => {
                assert_eq!(pending(&dir), Ok(false), "{row:?}: premise: {reached:?}");
                let step = if row == Row::Unlink { unlink } else { sync };
                assert_eq!(failed.first(), Some(&step), "{row:?}: premise: {reached:?}");
                if row == Row::Sync {
                    assert_eq!(taken, Ok(whole), "{row:?}: a reader takes the record");
                } else {
                    let aside = format!("{PENDING}.{}.aside", std::process::id());
                    assert!(dir.join(&aside).exists(), "premise: the mark stays aside");
                    let refused = taken.expect_err("a reader refuses beside the mark moved aside");
                    assert!(refused.contains(&format!("beside {aside},")), "{refused}");
                }
                assert_eq!(
                    parks, 1,
                    "{row:?}: the record a reader takes has a park behind it"
                );
                assert_eq!(case.stands(), (true, true, 1), "{row:?}");
            }
            Row::Replaced => {
                assert_eq!(
                    failed,
                    [unlink],
                    "premise: the withdrawal's unlink: {reached:?}"
                );
                assert_eq!(std::fs::read(dir.join(PENDING)).unwrap(), other);
                assert_eq!(case.stands(), (true, false, 0), "no park beside that entry");
                assert_eq!(taken, Ok(None), "no record stands at its name");
            }
        }
        case.stopped();
    }
}

/// No reader takes a trip record while a removal of its mark can still return the mark. The cell's
/// removal moves the mark aside ahead of its comparison, and returns an entry to the mark's name where
/// that comparison fails: between the two the mark's name is empty. A reader asked there refuses the
/// whole record, with a reason that names the mark moved aside, which also holds the name a reader
/// looks for to the name the cell's removal makes. Behind a removal that returned, a reader takes the
/// record and the owner has parked, once. In the second row another writer's file takes the name the
/// mark was moved to, so the removal returns that file to the mark's name and fails: the owner sees
/// the entry, does not park and withdraws the record, which no reader took. A reader that looked at
/// the record's name in the span, and looks for the mark behind it, refuses beside the entry at the
/// mark's name, and a reader behind the withdrawal finds no record.
#[test]
fn no_reader_takes_a_trip_record_while_the_mark_s_removal_holds_the_mark_aside() {
    use super::super::cell::state::COMPARING;
    let arena = arena();
    let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let memory = buffer.range(UNIT as u32).unwrap();
    for returned in [false, true] {
        let mut case = holding(Instant::ActivationWrite);
        let dir = case.scratch.path().to_path_buf();
        let name = format!("{PENDING}.{}.aside", std::process::id());
        type Asked = (
            Result<Option<(String, Option<Trip>)>, String>,
            Result<Option<Trip>, String>,
        );
        let asked: Rc<RefCell<Option<Asked>>> = Rc::default();
        let (answer, at, aside) = (Rc::clone(&asked), dir.clone(), dir.join(&name));
        COMPARING.set(Some(Box::new(move || {
            assert_eq!(pending(&at), Ok(false), "premise: the mark's name is empty");
            *answer.borrow_mut() = Some((Trip::found(&at), Trip::standing(&at)));
            if returned {
                std::fs::remove_file(&aside).unwrap();
                std::fs::write(&aside, b"another writer's\n").unwrap();
            }
        })));
        // SAFETY: the simulated device reaches the buffer only on this thread inside driver and control calls, and the buffer, declared ahead of the driver, stands until the stop the row proves.
        let kept = unsafe { case.held.submit_write(token(1), units(8, 1), memory) };
        assert!(kept.is_err(), "returned {returned}: the write is kept");
        assert!(COMPARING.take().is_none(), "premise: the comparison");
        let (found, inside) = asked.borrow_mut().take().expect("a reader was asked");
        let whole = Trip::stated(found.clone()).expect("the record's name reads");
        assert!(
            whole.is_some(),
            "premise: the whole record stood in the span"
        );
        let refused = inside.expect_err("a reader in the span refuses the record");
        assert!(refused.contains(&format!("beside {name},")), "{refused}");
        let behind = Trip::standing(&dir);
        if returned {
            assert_eq!(pending(&dir), Ok(true), "an entry is returned to the name");
            assert_eq!(case.stands(), (true, false, 0), "no park beside that entry");
            let late = Trip::confirmed(&dir, found).expect_err("beside the returned entry");
            assert!(late.contains(&format!("beside {PENDING}:")), "{late}");
            assert_eq!(behind, Ok(None), "the record is withdrawn");
        } else {
            assert_eq!(behind, Ok(whole), "a reader takes the record");
            assert_eq!(case.stands(), (true, true, 1), "a park behind it");
        }
        case.stopped();
    }
}

/// The look for a mark moved aside reads no more of the state directory than a scan of the cell does,
/// and counts as the cell counts: the directory's two lock files are left out, and the first other
/// entry past the cell's bound refuses the trip record with the quota's error. Behind a hold whose
/// publish returned, the whole trip record stands beside no mark. With the cell's bound of other
/// entries a reader takes it, and takes it still once the two lock files stand beside them, which
/// holds the filter. One entry more, and a reader refuses: a listing that was cut shows no mark's
/// absence.
#[test]
fn the_look_for_a_mark_moved_aside_is_counted_and_bounded_as_a_scan_of_the_cell_is() {
    use super::super::cell::commands::LIFECYCLE;
    use super::super::cell::exercise::{OWNER_LOCK, SCAN_ENTRIES};
    let arena = arena();
    let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let memory = buffer.range(UNIT as u32).unwrap();
    let mut case = holding(Instant::ActivationWrite);
    let dir = case.scratch.path().to_path_buf();
    // SAFETY: the simulated device reaches the buffer only on this thread inside driver and control calls, and the buffer, declared ahead of the driver, stands until the stop the case proves.
    let kept = unsafe { case.held.submit_write(token(1), units(8, 1), memory) };
    assert!(kept.is_err(), "the write is kept");
    assert_eq!(case.stands(), (true, true, 1), "premise: the hold parked");
    let locks = [LIFECYCLE, OWNER_LOCK];
    let lock = |entry: &std::fs::DirEntry| locks.iter().any(|lock| entry.file_name() == *lock);
    let others = || {
        let entries = std::fs::read_dir(&dir).unwrap().map(Result::unwrap);
        entries.filter(|entry| !lock(entry)).count()
    };
    assert_eq!(pending(&dir), Ok(false), "premise: no mark");
    let stood = others();
    for filler in stood..SCAN_ENTRIES {
        std::fs::File::create(dir.join(format!("other.{filler}"))).unwrap();
    }
    assert_eq!(
        others(),
        SCAN_ENTRIES,
        "premise: the cell's bound of other entries"
    );
    let whole = Trip::standing(&dir).expect("at the bound a reader takes the record");
    assert!(whole.is_some(), "the whole record");
    for lock in locks {
        std::fs::write(dir.join(lock), b"").unwrap();
    }
    let all = std::fs::read_dir(&dir).unwrap().count();
    assert_eq!(
        all,
        SCAN_ENTRIES + 2,
        "premise: both lock files beside the bound"
    );
    let beside = Trip::standing(&dir);
    assert_eq!(beside, Ok(whole), "the two lock files are not counted");
    std::fs::File::create(dir.join("one-more")).unwrap();
    let refused = Trip::standing(&dir).expect_err("one entry past the bound refuses");
    assert!(refused.contains("(QuotaExceeded)"), "{refused}");
    assert!(
        refused.starts_with(&format!("{TRIP} stands and")),
        "{refused}"
    );
    case.stopped();
}

/// The withdrawal of a trip record acts on the file its hold published, and on no other. Behind a
/// publish that returned, the removal's unlink of the mark it moved aside fails, and another writer's
/// file has taken the mark's name: the owner does not park, and withdraws. Where another writer's file
/// has taken the trip record's name as well, that file stays as it was, and no step of a removal is
/// reached for it. Where the name still holds the published file, the withdrawal cuts it to no byte
/// ahead of the removal: with the removal's unlink failed behind the step that moved the file from its
/// name, the file stands at the name it was moved to with no byte, and no entry stands at the record's
/// name.
#[test]
fn a_withdrawal_acts_on_the_file_its_hold_published_and_on_no_other_writer_s() {
    let arena = arena();
    let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let memory = buffer.range(UNIT as u32).unwrap();
    let (eio, unlink) = (Scripted::Errno(libc::EIO), RecordStep::Unlink);
    let other = b"another writer's\n";
    for foreign in [true, false] {
        let mut case = holding(Instant::ActivationWrite);
        let dir = case.scratch.path().to_path_buf();
        let (trip, mark) = (dir.join(TRIP), dir.join(PENDING));
        let placed = Cell::new(false);
        // The unlinks are the removal's of the mark it moved aside and the withdrawal's of the trip
        // record's file it moved aside.
        SCRIPT.set(Some(Script {
            outcomes: vec![(unlink, eio), (unlink, eio)],
            reached: Vec::new(),
            observe: Box::new(move |step| {
                // At the removal's unlink the mark has left its name, which another writer's file
                // takes; in the first row another writer's file takes the trip record's name too.
                if step == unlink && !placed.replace(true) {
                    std::fs::write(&mark, other).unwrap();
                    if foreign {
                        std::fs::remove_file(&trip).unwrap();
                        std::fs::write(&trip, other).unwrap();
                    }
                }
            }),
        }));
        // SAFETY: the simulated device reaches the buffer only on this thread inside driver and control calls, and the buffer, declared ahead of the driver, stands until the stop the row proves.
        let kept = unsafe { case.held.submit_write(token(1), units(8, 1), memory) };
        let reached = SCRIPT.take().expect("the script this case set").reached;
        assert!(kept.is_err(), "foreign {foreign}: the write is kept");
        assert_eq!(
            case.stands(),
            (true, false, 0),
            "foreign {foreign}: no park"
        );
        assert_eq!(std::fs::read(dir.join(PENDING)).unwrap(), other);
        let unlinks = reached.iter().filter(|(step, _)| *step == unlink);
        let entry = std::fs::symlink_metadata(dir.join(TRIP)).map_err(|error| error.kind());
        if foreign {
            let stays = std::fs::read(dir.join(TRIP)).unwrap();
            assert_eq!(stays, other, "the other writer's file stays as it was");
            assert_eq!(unlinks.count(), 1, "no removal of that file: {reached:?}");
        } else {
            assert_eq!(unlinks.count(), 2, "premise: {reached:?}");
            assert_eq!(
                entry.err(),
                Some(io::ErrorKind::NotFound),
                "no entry at the name"
            );
            let moved = dir.join(format!("{TRIP}.{}.aside", std::process::id()));
            let left = std::fs::metadata(&moved).map(|file| file.len());
            assert_eq!(left.ok(), Some(0), "the published file, cut to no byte");
        }
        case.stopped();
    }
}

/// An entry that another writer left at the name of the pending mark is none the wrapper takes for its
/// own mark or takes away, and no hold parks beside it. Where a link to nothing, or a regular file,
/// stands there ahead of the hold, the hold's line is written and the record latches; no step of a trip
/// record's publish is reached, no trip record stands and no park is called; the entry stands as it
/// was, and a look for the mark finds one. Where the wrapper's own mark is replaced by another file
/// between its install and the publish's return, the removal leaves that file: no park is called, and
/// no trip record stands. Beside a published trip record, a reader takes the record only where the
/// mark's name reads and holds no entry: it refuses it beside a link to nothing there and beside a
/// name that does not read.
#[test]
fn an_entry_of_another_writer_at_the_mark_s_name_stays_and_no_hold_parks_beside_it() {
    let arena = arena();
    let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let memory = buffer.range(UNIT as u32).unwrap();
    let other = b"another writer's\n";
    let no_entry = |path: &Path| {
        let entry = std::fs::symlink_metadata(path).map_err(|error| error.kind());
        entry.err() == Some(io::ErrorKind::NotFound)
    };
    let scripted = |observe: Box<dyn FnMut(RecordStep)>| {
        SCRIPT.set(Some(Script {
            outcomes: Vec::new(),
            reached: Vec::new(),
            observe,
        }));
    };
    for linked in [true, false] {
        let mut case = holding(Instant::ActivationWrite);
        let dir = case.scratch.path().to_path_buf();
        let (mark, nothing) = (dir.join(PENDING), dir.join("nothing"));
        if linked {
            std::os::unix::fs::symlink(&nothing, &mark).unwrap();
        } else {
            std::fs::write(&mark, other).unwrap();
        }
        scripted(Box::new(|_| {}));
        // SAFETY: the simulated device reaches the buffer only on this thread inside driver and control calls, and the buffer, declared ahead of the driver, stands until the stop the row proves.
        let kept = unsafe { case.held.submit_write(token(1), units(8, 1), memory) };
        let reached = SCRIPT.take().expect("the script this case set").reached;
        assert!(kept.is_err(), "linked {linked}: the write is kept");
        assert_eq!(reached, [], "linked {linked}: no step of a publish");
        assert_eq!(case.stands(), (true, false, 0), "linked {linked}");
        let lines = case.lines();
        let last = lines.last().and_then(|line| line.get("held"));
        assert!(last.is_some(), "linked {linked}: {lines:?}");
        assert!(no_entry(&dir.join(TRIP)), "linked {linked}: no trip record");
        assert_eq!(pending(&dir), Ok(true), "linked {linked}: a mark is found");
        if linked {
            assert_eq!(std::fs::read_link(&mark).unwrap(), nothing);
        } else {
            assert_eq!(std::fs::read(&mark).unwrap(), other);
        }
        case.stopped();
    }
    // The wrapper's own mark gives way to another writer's file once the trip record's rename is reached.
    let mut case = holding(Instant::ActivationWrite);
    let dir = case.scratch.path().to_path_buf();
    let mark = dir.join(PENDING);
    let replaced = mark.clone();
    scripted(Box::new(move |step| {
        if step == RecordStep::Rename {
            std::fs::remove_file(&replaced).unwrap();
            std::fs::write(&replaced, other).unwrap();
        }
    }));
    // SAFETY: as above.
    let kept = unsafe { case.held.submit_write(token(1), units(8, 1), memory) };
    let reached = SCRIPT.take().expect("the script this case set").reached;
    let renamed = reached.iter().any(|(step, _)| *step == RecordStep::Rename);
    assert!(kept.is_err() && renamed, "premise: {reached:?}");
    assert_eq!(case.stands(), (true, false, 0), "no park beside that file");
    assert_eq!(std::fs::read(&mark).unwrap(), other, "the other file stays");
    assert!(no_entry(&dir.join(TRIP)), "no trip record stands");
    case.stopped();
    // A published trip record, beside no mark, and what a reader takes of it.
    let mut case = holding(Instant::ActivationWrite);
    let dir = case.scratch.path().to_path_buf();
    // SAFETY: as above.
    let kept = unsafe { case.held.submit_write(token(1), units(8, 1), memory) };
    assert!(kept.is_err(), "the write is kept");
    assert_eq!((case.stands(), pending(&dir)), ((true, true, 1), Ok(false)));
    assert!(case.trip().is_some(), "beside no mark");
    // A name under a regular file does not read: the look fails otherwise than for no entry.
    let unread = Trip::confirmed(&dir.join(WRITES), Trip::found(&dir));
    let why = unread.expect_err("beside a name that does not read");
    assert!(why.contains("does not read"), "{why}");
    std::os::unix::fs::symlink(dir.join("nothing"), dir.join(PENDING)).unwrap();
    let beside = Trip::standing(&dir).expect_err("beside a link to nothing");
    assert!(beside.contains("is not confirmed"), "{beside}");
    case.stopped();
}

/// A record arms once. A second arming while a landed write waits for its completion arms nothing and
/// leaves that hold as it stands: the completion is withheld and the trip record states the first payload
/// write. A second arming behind an arming that ended revives nothing: a later write that the instant
/// names passes on, and no trip record stands.
#[test]
fn a_record_arms_once_and_a_second_arming_leaves_the_hold_as_it_stands() {
    let unparked = || -> Box<dyn FnMut()> { Box::new(|| panic!("a second arming's park")) };
    let arena = arena();
    let first = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let second = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let (first, second) = (
        first.range(UNIT as u32).unwrap(),
        second.range(UNIT as u32).unwrap(),
    );
    {
        let mut case = holding(Instant::SegmentLanded);
        // SAFETY: the simulated device reaches the buffer only on this thread inside driver and control calls, and the buffer, declared ahead of the driver, stands until the stop the row proves.
        unsafe { case.held.submit_write(token(1), units(40, 1), first) }.unwrap();
        let again = case.writes.borrow_mut().arm(&LAYOUT, unparked()).is_some();
        let handed = case.picked();
        let held = case.trip().map(|trip| trip.start);
        assert_eq!(held, Some(40 * UNIT), "the first payload write's hold");
        assert_eq!(handed, [0_u64; 0], "the held write's completion");
        assert_eq!(case.parks.get(), 1, "the first arming's park");
        assert!(!again, "a second arming arms nothing");
        case.stopped();
    }
    let mut case = holding(Instant::ActivationWrite);
    let full = SubmitRefusal {
        reason: RefusalReason::QueueFull,
        code: Some(7),
    };
    // The driver refuses the read at the hold: the arming ends behind its line and the write passes on.
    case.control.refuse_next(full);
    // SAFETY: as above.
    unsafe { case.held.submit_write(token(1), units(8, 1), first) }.unwrap();
    assert_eq!(case.picked(), [1]);
    let again = case.writes.borrow_mut().arm(&LAYOUT, unparked()).is_some();
    // SAFETY: as above; the first write's completion was picked, and this write has a buffer of its own.
    let later = unsafe { case.held.submit_write(token(2), units(8, 1), second) };
    assert_eq!(
        later,
        Ok(()),
        "a later write at the instant's unit passes on"
    );
    assert_eq!(case.picked(), [2]);
    let lines = case.lines();
    let ended = (stated(&lines, "unheld").len(), stated(&lines, "held").len());
    assert_eq!(ended, (1, 0), "{lines:?}");
    assert_eq!((case.trip(), case.parks.get()), (None, 0));
    assert!(!again, "a second arming behind an ended one arms nothing");
    case.stopped();
}

/// A record arms only ahead of its first attach. The hold names its write by the writes a driver took
/// ahead of it, counted from its arming on, so an arming behind a wrapped driver that passed a write on
/// would count from the middle of the tenure. Under `segment-write` a begun record's driver is wrapped
/// and passes the tenure's first payload write on, unarmed. An arming behind that write arms nothing:
/// the tenure's second payload write passes on too, where a hold armed there would keep it as the
/// tenure's first, and no line of a hold, no trip record and no park follow. The control: the same
/// record armed ahead of the driver's wrap holds the first payload write.
#[test]
fn a_record_arms_only_ahead_of_its_first_attach() {
    let arena = arena();
    let buffers: Vec<_> = (0..2)
        .map(|_| arena.acquire(PoolKind::ReceiveWrite).unwrap())
        .collect();
    let memory = |at: usize| buffers[at].range(UNIT as u32).unwrap();
    for ahead in [false, true] {
        let scratch = Scratch::new();
        let begun = Header {
            instant: Instant::SegmentWrite,
            ..header()
        };
        let mut writes = Writes::begin(scratch.path(), &begun).unwrap();
        let parks = Rc::new(Cell::new(0_u32));
        let park = |parks: &Rc<Cell<u32>>| -> Box<dyn FnMut()> {
            let parked = Rc::clone(parks);
            Box::new(move || parked.set(parked.get() + 1))
        };
        let (disk, control) = attached(config_for(29));
        let turning = control.clone();
        if ahead {
            let hold = writes.arm(&LAYOUT, park(&parks)).expect("a hold");
            hold.turn = Box::new(move || turning.tick(64));
        }
        let writes = Rc::new(RefCell::new(writes));
        let mut held = HoldAt::new(disk, Rc::clone(&writes));
        // SAFETY: the simulated device reaches a buffer only on this thread inside driver and control calls, each write has a buffer of its own, and the buffers, declared ahead of the driver, stand until the stop the row proves.
        let first = unsafe { held.submit_write(token(1), units(40, 1), memory(0)) };
        assert_eq!(first.is_err(), ahead, "the tenure's first payload write");
        let behind = writes.borrow_mut().arm(&LAYOUT, park(&parks)).is_some();
        assert!(!behind, "an arming behind the driver's attach arms nothing");
        if !ahead {
            // SAFETY: as above.
            let second = unsafe { held.submit_write(token(2), units(44, 1), memory(1)) };
            assert_eq!(second, Ok(()), "the tenure's second payload write");
        }
        let lines = lines_behind(scratch.path());
        let stated = (stated(&lines, "held").len(), stated(&lines, "unheld").len());
        assert_eq!(stated, (usize::from(ahead), 0), "{lines:?}");
        let trip = Trip::standing(scratch.path()).expect("the trip record's name reads");
        assert_eq!(trip.map(|trip| trip.start), ahead.then_some(40 * UNIT));
        assert_eq!(parks.get(), u32::from(ahead));
        control.set_quiesce(QuiesceMode::Reset);
        assert_eq!(held.quiesce(), QuiesceStatus::Stopped);
    }
}

/// A write counts among the writes ahead of the hold's only once the driver took it, and the second root
/// slot is told by its start beside the first slot's width. Under `root-slot-landed` a first slot's write that the driver refused, or
/// that the device failed, and that is submitted again at its start is not held: the hold stands at the
/// other slot's write, which the trip record names. Under `suffix-write` a payload write that the driver
/// refused is no fill: a write into the delta region behind it passes on, and the one behind the payload
/// write the driver took is held.
#[test]
fn a_write_the_driver_did_not_take_counts_for_nothing_and_the_second_slot_is_told_by_its_start() {
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum First {
        Refused,
        Failed,
    }
    let full = SubmitRefusal {
        reason: RefusalReason::QueueFull,
        code: Some(7),
    };
    let arena = arena();
    let buffers: Vec<_> = (0..4)
        .map(|_| arena.acquire(PoolKind::ReceiveWrite).unwrap())
        .collect();
    let memory = |at: usize| buffers[at].range(UNIT as u32).unwrap();
    for first in [First::Refused, First::Failed] {
        let mut case = holding(Instant::RootSlotLanded);
        if first == First::Refused {
            case.control.refuse_next(full);
        }
        // SAFETY: the simulated device reaches a buffer only on this thread inside driver and control calls, each write has a buffer of its own, and the buffers, declared ahead of the driver, stand until the stop the row proves.
        let submitted = unsafe { case.held.submit_write(token(1), units(0, 1), memory(0)) };
        assert_eq!(submitted.is_err(), first == First::Refused, "{first:?}");
        if first == First::Failed {
            let failed = Fault::Status(DeviceStatus::Kernel(-5));
            case.control.fault(token(1), failed);
            assert_eq!(case.picked(), [1], "{first:?}: the failed completion");
        }
        // SAFETY: as above.
        unsafe { case.held.submit_write(token(2), units(0, 1), memory(1)) }.unwrap();
        assert_eq!(
            case.picked(),
            [2],
            "{first:?}: the first slot's write again"
        );
        assert_eq!(case.trip(), None, "{first:?}: no hold at the first slot");
        // SAFETY: as above.
        unsafe { case.held.submit_write(token(3), units(1, 1), memory(2)) }.unwrap();
        assert_eq!(case.picked(), [0_u64; 0], "{first:?}: the second slot's");
        let held = case.trip().map(|trip| (trip.start, trip.kept));
        assert_eq!(held, Some((UNIT, false)), "{first:?}");
        let lines = case.lines();
        let last = &lines.last().expect("the hold's line")["held"];
        assert_eq!(last["start"].as_u64(), Some(UNIT), "{first:?}: {lines:?}");
        assert_eq!(case.parks.get(), 1, "{first:?}");
        case.stopped();
    }
    let mut case = holding(Instant::SuffixWrite);
    case.control.refuse_next(full);
    // SAFETY: as above.
    let refused = unsafe { case.held.submit_write(token(1), units(40, 1), memory(0)) };
    assert_eq!(refused.map_err(|refusal| refusal.reason), Err(full.reason));
    // SAFETY: as above.
    let early = unsafe { case.held.submit_write(token(2), units(22, 1), memory(1)) };
    assert_eq!(early, Ok(()), "a delta write behind no fill passes on");
    assert_eq!(case.picked(), [2]);
    assert_eq!(
        case.trip(),
        None,
        "no hold behind a payload write the driver refused"
    );
    // SAFETY: as above.
    unsafe { case.held.submit_write(token(3), units(40, 1), memory(2)) }.unwrap();
    assert_eq!(case.picked(), [3]);
    // SAFETY: as above.
    let kept = unsafe { case.held.submit_write(token(4), units(22, 1), memory(3)) };
    assert!(kept.is_err(), "the suffix write behind the fill is kept");
    let held = case.trip().map(|trip| (trip.start, trip.kept));
    assert_eq!(held, Some((22 * UNIT, true)));
    assert_eq!(case.parks.get(), 1);
    case.stopped();
}

/// The hold owns its write's range. While a landed write's completion is outstanding, a later write over
/// its range is refused as behind a full queue, ahead of the driver and of any line, and a write apart
/// from the range passes on: the hold stands at the first write, whose bytes the medium holds. Where an
/// earlier write over the range is still with the driver at the hold, the arming ends behind its line and
/// the write passes on, with no trip record.
#[test]
fn the_hold_owns_its_range_against_a_later_write_and_ends_under_an_earlier_one() {
    let arena = arena();
    let mut buffers: Vec<_> = (0..3)
        .map(|_| arena.acquire(PoolKind::ReceiveWrite).unwrap())
        .collect();
    for (at, buffer) in (1_u8..).zip(buffers.iter_mut()) {
        buffer.bytes_mut()[..2 * IO_UNIT].fill(at);
    }
    let memory = |at: usize, count: u32| buffers[at].range(count * UNIT as u32).unwrap();
    {
        let mut case = holding(Instant::SegmentLanded);
        // SAFETY: the simulated device reaches a buffer only on this thread inside driver and control calls, each write has a buffer of its own, and the buffers, declared ahead of the driver, stand until the stop the row proves.
        unsafe { case.held.submit_write(token(1), units(40, 1), memory(0, 1)) }.unwrap();
        // No pick stands between the submits: the first write's completion is outstanding.
        // SAFETY: as above.
        let over = unsafe { case.held.submit_write(token(2), units(40, 1), memory(1, 1)) };
        let full = Err(RefusalReason::QueueFull);
        assert_eq!(
            over.map_err(|refusal| refusal.reason),
            full,
            "over the range"
        );
        // SAFETY: as above.
        let apart = unsafe { case.held.submit_write(token(3), units(44, 1), memory(2, 1)) };
        assert_eq!(apart, Ok(()), "a write apart from the held range");
        assert_eq!(case.picked(), [0_u64; 0], "the held write's completion");
        assert_eq!(case.trip().map(|trip| trip.start), Some(40 * UNIT));
        let (media, at) = (case.control.shared_media(), 40 * IO_UNIT);
        let stands = media.borrow()[at..at + IO_UNIT]
            .iter()
            .all(|byte| *byte == 1);
        assert!(stands, "the held write's bytes stand in its range");
        let lines = case.lines();
        let stated = (
            stated(&lines, "write").len(),
            stated(&lines, "refused").len(),
        );
        assert_eq!(stated, (2, 0), "the refused write has no line: {lines:?}");
        case.stopped();
    }
    let mut case = holding(Instant::ActivationWrite);
    // A write of the root area's last unit and of the activation record's unit is with the driver, unpicked.
    // SAFETY: as above.
    unsafe { case.held.submit_write(token(1), units(7, 2), memory(0, 2)) }.unwrap();
    // SAFETY: as above.
    let passed = unsafe { case.held.submit_write(token(2), units(8, 1), memory(1, 1)) };
    assert_eq!(passed, Ok(()), "the write passes on with the arming ended");
    assert_eq!(case.picked(), [1, 2]);
    let lines = case.lines();
    let unheld = stated(&lines, "unheld");
    let why = unheld.first().and_then(|line| line["why"].as_str());
    let earlier = "an earlier write over the range is still with a driver";
    assert_eq!(why, Some(earlier), "{lines:?}");
    assert_eq!((case.trip(), case.parks.get()), (None, 0));
    case.stopped();
}

/// A write whose submit unwinds in the driver may be with the driver: the driver's contract lets a submit
/// that unwinds have been accepted. The hold names its write by the writes a driver took ahead of it, so
/// behind such a submit it can no longer name it, and the arming is void. Under `suffix-write` the
/// tenure's first payload write goes through a driver whose submit queues the command and unwinds. The
/// caller gets that driver's own unwind, and the write's completion is stated and handed on. The delta
/// region's first unit, written next, passes on, as it would with no payload write ahead of it; behind
/// a second payload write, which the driver takes, the region's next unit is the write the hold would
/// take, and passes on behind an `unheld` line that states the unwound submit. No trip record stands, no
/// park is called and the record does not latch: held there, the hold would stand at the second suffix
/// block behind a fill, which its state does not name. The control: with the first payload write's
/// submit returned, the write of the delta region's first unit is held.
#[test]
fn a_write_s_submit_that_unwinds_behind_the_driver_s_acceptance_voids_the_arming() {
    let arena = arena();
    let buffers: Vec<_> = (0..4)
        .map(|_| arena.acquire(PoolKind::ReceiveWrite).unwrap())
        .collect();
    let memory = |at: usize| buffers[at].range(UNIT as u32).unwrap();
    for unwinds in [true, false] {
        let submits = Rc::new(Cell::new(unwinds));
        let arms = Rc::clone(&submits);
        let inner = |disk: SimDisk| Unwinding {
            disk,
            armed: Rc::default(),
            submits: arms,
        };
        let mut case = holding_over(Instant::SuffixWrite, inner, |device| device.tick(64));
        let fill = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            // SAFETY: the simulated device reaches a buffer only on this thread inside driver and control calls, each write has a buffer of its own, and the buffers, declared ahead of the driver, stand until the stop the row proves.
            unsafe { case.held.submit_write(token(1), units(32, 1), memory(0)) }
        }));
        let handed = fill
            .as_ref()
            .map_err(|unwound| unwound.downcast_ref::<&str>());
        let expected = if unwinds {
            Err(Some(&ACCEPTED))
        } else {
            Ok(&Ok(()))
        };
        assert_eq!(handed, expected, "the driver's own unwind, or its answer");
        assert!(!submits.get(), "the driver's submit ran");
        assert_eq!(
            case.picked(),
            [1],
            "the device took the first payload write"
        );
        // SAFETY: as above.
        let first = unsafe { case.held.submit_write(token(2), units(21, 1), memory(1)) };
        if !unwinds {
            assert!(
                first.is_err(),
                "the first suffix block behind the fill is held"
            );
            assert_eq!(case.trip().map(|trip| trip.start), Some(21 * UNIT));
            assert_eq!(case.stands(), (true, true, 1));
            case.stopped();
            continue;
        }
        assert_eq!(
            first,
            Ok(()),
            "the hold's count lacks the write that unwound"
        );
        // SAFETY: as above.
        let second = unsafe { case.held.submit_write(token(3), units(44, 1), memory(2)) };
        assert_eq!(second, Ok(()), "a payload write the driver takes");
        // SAFETY: as above.
        let named = unsafe { case.held.submit_write(token(4), units(22, 1), memory(3)) };
        assert_eq!(
            named,
            Ok(()),
            "the write the void arming would take passes on"
        );
        let mut picked = case.picked();
        picked.sort_unstable();
        assert_eq!(picked, [2, 3, 4], "each later write completes");
        let lines = case.lines();
        let unheld = stated(&lines, "unheld");
        let why = unheld.first().and_then(|line| line["why"].as_str());
        let unwound = "the submit of an earlier write unwound, and the driver may hold that write";
        assert_eq!(why, Some(unwound), "{lines:?}");
        let completed = stated(&lines, "completed").len();
        assert_eq!(completed, 4, "each write's completion is stated: {lines:?}");
        assert_eq!((case.trip(), case.stands()), (None, (false, false, 0)));
        case.stopped();
    }
}

/// The read at the hold goes out under the held write's token. Where the write's submit unwinds with that
/// read outstanding, at a pick ahead of the read's completion, at a pick behind that completion's push or
/// in the turn between two looks, the completion stays the wrapper's own: a later pick hands nothing on
/// under the token, the device took no write and the record states none. A proven stop ends the read as
/// well, and behind either the wrapper gives its driver up.
#[test]
fn the_read_at_the_hold_that_an_unwind_left_is_never_handed_on_as_the_write_s() {
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum At {
        Pick,
        Pushed,
        Turn,
        Stop,
    }
    let arena = arena();
    let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let memory = buffer.range(UNIT as u32).unwrap();
    for at in [At::Pick, At::Pushed, At::Turn, At::Stop] {
        let armed = Rc::new(Cell::new(false));
        let (arms, turned) = (Rc::clone(&armed), Cell::new(false));
        let inner = |disk: SimDisk| Unwinding {
            disk,
            armed,
            submits: Rc::default(),
        };
        let turn = move |device: &SimControl| {
            device.tick(64);
            match at {
                // The device answered the read: the next pick pushes its completion and unwinds.
                At::Pushed => arms.set(true),
                At::Turn if !turned.replace(true) => panic!("a turn that unwinds"),
                _ => {}
            }
        };
        let mut case = holding_over(Instant::SegmentLanded, inner, turn);
        if matches!(at, At::Pick | At::Stop) {
            case.control.unwind_after(0, Some(Unwind::Pick));
        }
        let submitted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            // SAFETY: the simulated device reaches the buffer only on this thread inside driver and control calls, and the buffer, declared ahead of the driver, stands until the stop the row proves.
            unsafe { case.held.submit_write(token(1), units(40, 1), memory) }
        }));
        assert!(submitted.is_err(), "{at:?}: the submit unwinds");
        assert!(case.writes.borrow().latched(), "{at:?}");
        if at != At::Stop {
            // The device completes the read, and the caller picks, twice.
            let handed = [case.picked(), case.picked()].concat();
            assert_eq!(handed, [0_u64; 0], "{at:?}: the read's completion");
        }
        let took = case.control.accepted(Operation::Write);
        assert_eq!(took, 0, "{at:?}: the device took no write");
        let lines = case.lines();
        let lined = ["write", "completed", "held"].map(|member| stated(&lines, member).len());
        assert_eq!(lined, [0, 0, 0], "{at:?}: {lines:?}");
        case.stopped();
        // Behind the read's picked completion and the stop the wrapper owes nothing.
        let _driver = case.held.into_inner();
    }
}

/// The read at the hold fills the held write's own buffer, and the wrapper keeps the write's bytes until
/// that read has ended. Where the write's submit unwinds behind the read's transfer, the buffer holds what
/// the range held. The write's bytes stand in it again once a later pick has taken the read's completion,
/// and once the driver's stop is proven with that completion unpicked.
#[test]
fn the_write_s_bytes_stand_in_its_buffer_again_once_an_unwound_read_at_the_hold_has_ended() {
    let arena = arena();
    let mut buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    for picks in [true, false] {
        buffer.bytes_mut()[..IO_UNIT].fill(0xa5);
        let memory = buffer.range(UNIT as u32).unwrap();
        let turned = Cell::new(false);
        // The first turn lets the device run the read, which fills the buffer, and unwinds.
        let turn = move |device: &SimControl| {
            device.tick(64);
            if !turned.replace(true) {
                panic!("a turn that unwinds");
            }
        };
        let mut case = holding_over(Instant::SegmentLanded, |disk| disk, turn);
        let at = 40 * IO_UNIT;
        case.control.shared_media().borrow_mut()[at..at + IO_UNIT].fill(0x11);
        let submitted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            // SAFETY: the simulated device reaches the buffer only on this thread inside driver and control calls, and the buffer, declared ahead of the driver, stands until the stop the row proves; its bytes are read again only behind the read's picked completion or that stop.
            unsafe { case.held.submit_write(token(1), units(40, 1), memory) }
        }));
        assert!(submitted.is_err(), "picks {picks}: the submit unwinds");
        match picks {
            true => assert_eq!(case.picked(), [0_u64; 0], "the read's completion"),
            false => case.stopped(),
        }
        let lent = buffer.bytes()[..IO_UNIT].iter().all(|byte| *byte == 0xa5);
        assert!(lent, "picks {picks}: the write's bytes stand in its buffer");
        let media = case.control.shared_media();
        let old = media.borrow()[at..at + IO_UNIT]
            .iter()
            .all(|byte| *byte == 0x11);
        assert!(old, "picks {picks}: the range holds what it held");
        if picks {
            case.stopped();
        }
    }
}

const LOST_CASE: &str = "storage::device::spdk::hardware_tests::gated::hold_tests::\
                         a_device_lost_under_the_read_at_the_hold_ends_the_wait_and_leaves_the_driver_to_its_stop";

#[test]
fn a_device_lost_under_the_read_at_the_hold_ends_the_wait_and_leaves_the_driver_to_its_stop() {
    let lost = "the driver lost its device with the read at the hold outstanding";
    if !crate::exact_child::is_child(LOST_CASE) {
        let child = crate::exact_child::ExactChild::spawn(LOST_CASE, &[]).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(120);
        let (outcome, stderr) = child.finish_observed(deadline);
        let completed = matches!(outcome, crate::exact_child::Outcome::Completed { .. });
        assert!(completed, "{outcome:?}: {stderr:?}");
        let said: Vec<&String> = stderr.iter().filter(|line| line.contains(lost)).collect();
        let line = format!("cell: {WRITES}: {lost}; the record stays latched");
        assert_eq!(said, [&line], "the owner's line, once: {stderr:?}");
        return;
    }
    let arena = arena();
    let mut buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    buffer.bytes_mut()[..IO_UNIT].fill(0xa5);
    let memory = buffer.range(UNIT as u32).unwrap();
    let turns = Cell::new(0_u32);
    let turn = move |device: &SimControl| {
        assert!(!device.gone(), "the wait went on behind the loss");
        turns.set(turns.get() + 1);
        if turns.get() == 3 {
            device.set_gone();
        }
    };
    let mut case = holding_over(Instant::SegmentLanded, |disk| disk, turn);
    let at = 40 * IO_UNIT;
    case.control.shared_media().borrow_mut()[at..at + IO_UNIT].fill(0x11);
    let submitted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: the simulated device reaches the buffer only on this thread inside driver and control calls, and the buffer, declared ahead of the driver, stands until the stop the case proves; its bytes are read again only behind that stop.
        unsafe { case.held.submit_write(token(1), units(40, 1), memory) }
    }));
    let payload = submitted.expect_err("the submit unwinds");
    assert_eq!(payload.downcast_ref::<&str>(), Some(&lost));
    assert!(case.control.gone(), "the wait ended ahead of the loss");
    assert!(case.held.lost() && case.writes.borrow().latched());
    case.control.execute_tick(64);
    assert_eq!(
        case.control.executed_unposted(),
        1,
        "the read moved its bytes and has no completion"
    );
    assert_eq!(
        case.control.accepted(Operation::Write),
        0,
        "the device took no write"
    );
    let lines = case.lines();
    let lined = ["write", "completed", "held"].map(|member| stated(&lines, member).len());
    assert_eq!(lined, [0, 0, 0], "{lines:?}");
    case.stopped();
    let lent = buffer.bytes()[..IO_UNIT].iter().all(|byte| *byte == 0xa5);
    assert!(
        lent,
        "the write's bytes stand in its buffer behind the stop"
    );
    let _driver = case.held.into_inner();
}

#[test]
fn a_device_lost_by_a_picked_completion_ends_the_arming_with_no_hold_and_no_park() {
    let arena = arena();
    let mut buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let rows = [
        (
            Instant::ActivationWrite,
            8,
            "the driver lost its device by the read's completion",
        ),
        (
            Instant::SegmentLanded,
            40,
            "the driver lost its device by the held write's completion",
        ),
    ];
    for (instant, unit, why) in rows {
        let kept = instant.keeps();
        buffer.bytes_mut()[..IO_UNIT].fill(0xa5);
        let memory = buffer.range(UNIT as u32).unwrap();
        let turn = move |device: &SimControl| {
            if kept {
                device.latch_gone_at_pick();
            }
            device.tick(64);
        };
        let mut case = holding_over(instant, |disk| disk, turn);
        // SAFETY: the simulated device reaches the buffer only on this thread inside driver and control calls, and the buffer, declared ahead of the driver, stands until the stop the row proves; its bytes are read again only behind that stop.
        let submitted = unsafe { case.held.submit_write(token(1), units(unit, 1), memory) };
        let refused = kept.then_some(GONE);
        assert_eq!(submitted.err(), refused, "{why}");
        if !kept {
            case.control.latch_gone_at_pick();
        }
        let handed: &[u64] = if kept { &[] } else { &[1] };
        assert_eq!(case.picked(), handed, "{why}");
        assert!(case.control.gone(), "premise: {why}");
        let took = case.control.accepted(Operation::Write);
        assert_eq!(took, handed.len(), "{why}: the writes the device took");
        let lines = case.lines();
        let lined =
            ["held", "write", "refused", "completed"].map(|member| stated(&lines, member).len());
        let ended = [0, 1, usize::from(kept), usize::from(!kept)];
        assert_eq!(lined, ended, "{why}: {lines:?}");
        let unheld: Vec<_> = (stated(&lines, "unheld").iter())
            .map(|line| line["why"].as_str())
            .collect();
        assert_eq!(unheld, [Some(why)], "{lines:?}");
        assert_eq!((case.trip(), case.stands()), (None, (false, false, 0)));
        let text = std::fs::read(case.scratch.path().join(WRITES)).unwrap();
        assert!(super::reading::replay(&text).is_ok(), "{why}");
        case.stopped();
        let lent = buffer.bytes()[..IO_UNIT].iter().all(|byte| *byte == 0xa5);
        assert!(lent, "{why}: the write's bytes stand in its buffer");
    }
}

/// A trip record whose publish fails has no park behind it, and none is left at its name. The cell's
/// publish renames ahead of its directory sync: where that sync fails the record stands whole behind the
/// rename, and the wrapper cuts it to no byte and removes its name. Where the removal's own directory
/// sync fails as well, what stands at the name, if anything stands, is no trip record. In both rows the
/// hold's line stands, the record is latched, no park is called, and the mark of the pending publish
/// stays, since only a publish that returned takes it away.
#[test]
fn a_trip_record_whose_publish_failed_behind_its_rename_does_not_stand() {
    let arena = arena();
    let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let memory = buffer.range(UNIT as u32).unwrap();
    let eio = Scripted::Errno(libc::EIO);
    for removal_fails in [false, true] {
        let mut case = holding(Instant::ActivationWrite);
        let syncs = 1 + usize::from(removal_fails);
        // The script stands only behind the record's creation, so its steps are the hold's publish:
        // the sync behind the mark's install passes, and the trip record's own directory sync fails.
        let mut outcomes = vec![(RecordStep::DirectorySync, Scripted::Pass)];
        outcomes.extend(vec![(RecordStep::DirectorySync, eio); syncs]);
        SCRIPT.set(Some(Script {
            outcomes,
            reached: Vec::new(),
            observe: Box::new(|_| {}),
        }));
        // SAFETY: the simulated device reaches the buffer only on this thread inside driver and control calls, and the buffer, declared ahead of the driver, stands until the stop the row proves.
        let kept = unsafe { case.held.submit_write(token(1), units(8, 1), memory) };
        let reached = SCRIPT.take().expect("the script this case set").reached;
        assert!(kept.is_err(), "the write is kept behind the hold's line");
        let at = |step: (RecordStep, Option<Scripted>)| reached.iter().position(|met| *met == step);
        let (renamed, failed) = (
            at((RecordStep::Rename, None)),
            at((RecordStep::DirectorySync, Some(eio))),
        );
        assert!(
            renamed.is_some() && renamed < failed,
            "premise: the directory sync fails behind the rename: {reached:?}"
        );
        let stands = super::hold::Trip::standing(case.scratch.path());
        assert!(!matches!(stands, Ok(Some(_))), "{stands:?}");
        if !removal_fails {
            assert_eq!(stands, Ok(None), "the record's name is removed");
        }
        let stood = {
            let record = case.writes.borrow();
            (record.latched(), record.parked(), case.parks.get())
        };
        assert_eq!(stood, (true, false, 0), "removal fails {removal_fails}");
        let marked = pending(case.scratch.path());
        assert_eq!(marked, Ok(true), "the mark of the pending publish stays");
        let lines = case.lines();
        let last = lines.last().and_then(|line| line.get("held"));
        assert!(last.is_some(), "the hold's line stands: {lines:?}");
        case.stopped();
    }
}

/// The name of the case that runs a hold in a child of its own, whose error stream holds the owner's
/// lines.
const STRANDED_CASE: &str = "storage::device::spdk::hardware_tests::gated::hold_tests::\
                             a_trip_record_not_proven_gone_behind_a_failed_publish_is_named_for_removal";

/// Behind a publish of the trip record that failed behind its rename, the wrapper cuts the entry at the
/// record's name to no byte and removes the name, and either step can fail. The publish of each row
/// fails at its directory's sync, with the record renamed into place, and the cleanup answers whether
/// the entry is proven gone. Where the entry gained a second name behind the rename, so that the cut
/// refuses it, and the removal fails at its unlink, the answer is no and the whole record stands at its
/// name. Where the cut succeeds and the removal fails, the answer is no and the entry stands with no
/// byte, which is no trip record: without the cut the whole record would stand there too. Where both
/// succeed the answer is yes and the name is gone.
///
/// A hold of the wrapper then meets the first row in a child of the case, whose error stream holds the
/// owner's lines: the hold's line stands, the record is latched, no park is called, the whole trip
/// record stands at its name beside the mark of the pending publish, which no reader takes, and the
/// owner says once, by the record's name, that it must be removed ahead of the next start. The child
/// holds the cell's deferral of an owner's lines open around the hold, as the cell's owner does around
/// its tenure, and writes a line of its own ahead of that deferral's end: the owner's notice stands
/// ahead of that line, written while the deferral was open, and the line that tells the cleanup's
/// steps, which is queued, stands behind it. An owner that is ended inside its tenure has so printed
/// the notice and no queued line.
#[test]
fn a_trip_record_not_proven_gone_behind_a_failed_publish_is_named_for_removal() {
    use super::super::cell::{said, state};
    let eio = Scripted::Errno(libc::EIO);
    // What the child writes while its deferral is still open.
    let open = "the deferral of the owner's lines is still open";
    // The script of one row: the publish fails at its directory's sync, where the entry gains a second
    // name in a linked row, and the removal fails at its unlink in a row that leaves the entry. Behind a
    // mark's install, whose directory sync comes first, that sync passes.
    let scripted = |dir: &Path, marked: bool, linked: bool, left: bool| {
        let (entry, other) = (dir.join(TRIP), dir.join("kept-by-another-name"));
        let mut outcomes = Vec::new();
        outcomes.extend(marked.then_some((RecordStep::DirectorySync, Scripted::Pass)));
        outcomes.push((RecordStep::DirectorySync, eio));
        outcomes.extend(left.then_some((RecordStep::Unlink, eio)));
        let (mut link, mut renamed) = (linked, false);
        SCRIPT.set(Some(Script {
            outcomes,
            reached: Vec::new(),
            observe: Box::new(move |step| {
                renamed |= step == RecordStep::Rename;
                if step == RecordStep::DirectorySync && renamed && std::mem::take(&mut link) {
                    std::fs::hard_link(&entry, &other).unwrap();
                }
            }),
        }));
    };
    let behind_rename = |reached: &[(RecordStep, Option<Scripted>)]| {
        let at = |step: (RecordStep, Option<Scripted>)| reached.iter().position(|met| *met == step);
        let renamed = at((RecordStep::Rename, None));
        renamed.is_some() && renamed < at((RecordStep::DirectorySync, Some(eio)))
    };
    if crate::exact_child::is_child(STRANDED_CASE) {
        // The cell's owner queues its lines from ahead of its tenure until that tenure returns.
        let deferred = said::Deferred::begin();
        let arena = arena();
        let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
        let memory = buffer.range(UNIT as u32).unwrap();
        let mut case = holding(Instant::ActivationWrite);
        scripted(case.scratch.path(), true, true, true);
        // SAFETY: the simulated device reaches the buffer only on this thread inside driver and control calls, and the buffer, declared ahead of the driver, stands until the stop the case proves.
        let kept = unsafe { case.held.submit_write(token(1), units(8, 1), memory) };
        let reached = SCRIPT.take().expect("the script this case set").reached;
        assert!(kept.is_err(), "the write is kept behind the hold's line");
        assert!(behind_rename(&reached), "premise: {reached:?}");
        let dir = case.scratch.path();
        let whole = std::fs::read_to_string(dir.join(TRIP)).unwrap();
        assert!(Trip::parse(&whole).is_some(), "the whole record: {whole}");
        assert_eq!(pending(dir), Ok(true), "the mark of the pending publish");
        let refused = Trip::standing(dir).expect_err("a trip record beside the mark");
        assert!(refused.contains(PENDING), "{refused}");
        assert_eq!(case.stands(), (true, false, 0), "latched, and no park");
        let lines = case.lines();
        let last = lines.last().and_then(|line| line.get("held"));
        assert!(last.is_some(), "the hold's line stands: {lines:?}");
        said::written(&open);
        drop(deferred);
        case.stopped();
        return;
    }
    let line = b"the line of a trip record\n";
    let rows = [
        ("neither cut nor removed", true, true, Some(&line[..])),
        ("cut and not removed", false, true, Some(&b""[..])),
        ("cut and removed", false, false, None),
    ];
    for (what, linked, left, stands) in rows {
        let scratch = Scratch::new();
        let dir = scratch.path();
        scripted(dir, false, linked, left);
        let failed = state::publish(dir, TRIP, line).expect_err("the publish fails");
        let gone = super::hold::unpublished(dir, &failed);
        let reached = SCRIPT.take().expect("the script this row set").reached;
        assert!(behind_rename(&reached), "premise, {what}: {reached:?}");
        assert_eq!(gone, !left, "{what}: whether the entry is proven gone");
        let entry = std::fs::read(dir.join(TRIP)).ok();
        assert_eq!(entry.as_deref(), stands, "{what}: what stands at the name");
    }
    let child = crate::exact_child::ExactChild::spawn(STRANDED_CASE, &[]).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(120);
    let (outcome, stderr) = child.finish_observed(deadline);
    let completed = matches!(outcome, crate::exact_child::Outcome::Completed { .. });
    assert!(completed, "{outcome:?}: {stderr:?}");
    let named: Vec<&String> = (stderr.iter())
        .filter(|line| line.contains(STRANDED))
        .collect();
    let [said] = named.as_slice() else {
        panic!("the owner names the record for removal once: {stderr:?}");
    };
    assert!(
        said.starts_with("cell: cell-trip did not publish: "),
        "{said}"
    );
    let remove = "remove cell-trip from the state directory ahead of the next start";
    assert!(said.ends_with(remove), "{said}");
    let steps = "the cut of the entry at the record's name gave Err(InvalidInput) and the removal of \
                 the name Err(";
    assert!(stderr.iter().any(|line| line.contains(steps)), "{stderr:?}");
    // The notice stands ahead of the child's own line, which it wrote with its deferral open, and the
    // queued line of the cleanup's steps behind it.
    let at = |text: &str| stderr.iter().position(|line| line.contains(text));
    let order = [at(STRANDED), at(open), at(steps)];
    let ordered = order.iter().all(Option::is_some) && order.is_sorted();
    assert!(ordered, "{order:?}: {stderr:?}");
}

/// The hold's regions are the tenure's. The gated owner tells its adapter the layout of the volume record
/// its sizing read, ahead of the tenure's first driver. A tenure whose record was armed by another layout
/// holds nothing: the write its instant names passes on behind an `unheld` line that says so, the tenure
/// opens and stops clean, the record does not latch and no trip record stands. Armed by the layout the
/// sizing read, the same tenure is held at that write.
#[test]
fn a_tenure_whose_hold_was_armed_by_another_layout_than_its_own_holds_nothing() {
    use crate::failover::records::{ACTIVATION_UNIT, Layout};
    let sized = super::sizing::sized(
        &widened(&shape()),
        Run::of(1).pattern,
        &super::owner::BOUNDS,
    );
    let sized = sized.expect("the cases' shape sizes").layout;
    let longer = Layout {
        units: sized.units + 8,
        ..sized
    };
    for (armed_by, void) in [(longer, true), (sized, false)] {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let devices: Rc<RefCell<Vec<SimControl>>> = Rc::default();
        let attached = Rc::clone(&devices);
        rig.watch = Some(Box::new(move |control| {
            attached.borrow_mut().extend(control.cloned());
        }));
        let begun = Header {
            instant: Instant::ActivationWrite,
            ..header()
        };
        let mut writes = Writes::begin(&setup.state, &begun).unwrap();
        let parks = Rc::new(Cell::new(0_u32));
        let parked = Rc::clone(&parks);
        let park = Box::new(move || parked.set(parked.get() + 1));
        let hold = writes.arm(&armed_by, park).expect("a record's hold");
        hold.turn = Box::new(move || {
            (devices.borrow().iter()).for_each(|device| device.tick(u32::MAX));
        });
        let mut recording = Recording::new(Doubled::new(), writes);
        let tenured = tenured_by(&mut rig, &mut recording, &setup, Run::of(1));
        let lines = lines_behind(&setup.state);
        let trip = super::hold::Trip::standing(&setup.state).expect("the trip record's name reads");
        let held = trip.map(|trip| trip.start);
        if !void {
            assert_eq!(held, Some(ACTIVATION_UNIT * UNIT), "{tenured:?}");
            assert_eq!(parks.get(), 1, "armed by the tenure's layout: {tenured:?}");
            continue;
        }
        assert_eq!((held, parks.get()), (None, 0), "{lines:?}");
        assert_eq!(
            (tenured.open, &tenured.stopped),
            (Opened::Cold, &Stopped::Clean),
            "{tenured:?}"
        );
        assert!(!recording.latched());
        let unheld = stated(&lines, "unheld");
        let told = unheld.first().map(|line| (&line["start"], &line["why"]));
        let at = json!(ACTIVATION_UNIT * UNIT);
        let why = json!("the volume record's layout is not the layout the hold was armed by");
        assert_eq!(told, Some((&at, &why)), "{lines:?}");
        assert!(stated(&lines, "held").is_empty(), "{lines:?}");
    }
}

/// Why the regions must be the tenure's: over a volume record of a longer prefix, a write into the delta
/// region past the sized prefix reads as a payload write. Under `header-write` the first suffix block
/// behind a fill's payload write starts below that write, and a hold armed by the sized layout would take
/// it as the fill's header. Told the longer layout, the record's hold is void and the block passes on
/// behind an `unheld` line; told the layout it was armed by, it holds the write that starts below the
/// fill's last one.
#[test]
fn a_record_told_another_layout_than_its_hold_s_takes_no_write_into_the_longer_prefix() {
    let longer = crate::failover::records::Layout {
        units: 48,
        ..LAYOUT
    };
    let arena = arena();
    let buffers: Vec<_> = (0..2)
        .map(|_| arena.acquire(PoolKind::ReceiveWrite).unwrap())
        .collect();
    let memory = |at: usize| buffers[at].range(UNIT as u32).unwrap();
    for (told, void) in [(longer, true), (LAYOUT, false)] {
        let mut case = holding(Instant::HeaderWrite);
        case.writes.borrow_mut().laid(&told);
        // A payload write under either layout, then a write at unit 36: the payload by the sized layout,
        // the delta region by the longer one.
        // SAFETY: the simulated device reaches a buffer only on this thread inside driver and control calls, each write has a buffer of its own, and the buffers, declared ahead of the driver, stand until the stop the row proves.
        unsafe { case.held.submit_write(token(1), units(52, 1), memory(0)) }.unwrap();
        assert_eq!(case.picked(), [1], "void {void}");
        // SAFETY: as above.
        let below = unsafe { case.held.submit_write(token(2), units(36, 1), memory(1)) };
        assert_eq!(below.is_ok(), void, "void {void}: the write passes on");
        let held = case.trip().map(|trip| trip.start);
        let lines = case.lines();
        let ended = (stated(&lines, "unheld").len(), case.parks.get());
        match void {
            true => assert_eq!((held, ended), (None, (1, 0)), "{lines:?}"),
            false => assert_eq!((held, ended), (Some(36 * UNIT), (0, 1)), "{lines:?}"),
        }
        case.stopped();
    }
}

/// A volume record's layout is stored text, and the wrapper multiplies it into byte offsets only where
/// each edge is a byte an offset can state. Told a layout of 2^52 units, whose payload would begin at
/// byte 2^64, the record's hold is void and nothing unwinds: the write its instant names passes on
/// behind an `unheld` line that says the layout is not the one the hold was armed by, no trip record
/// stands and no park is called. A record armed by such a layout arms nothing, and the call spends the
/// record's one arming.
#[test]
fn a_stored_layout_whose_regions_are_no_bytes_of_a_device_voids_the_arming_and_arms_nothing() {
    let vast = crate::failover::records::Layout {
        units: 1 << 52,
        ..LAYOUT
    };
    assert_eq!({ vast.units }.checked_mul(UNIT), None, "the premise");
    let arena = arena();
    let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let memory = buffer.range(UNIT as u32).unwrap();
    let mut case = holding(Instant::SegmentWrite);
    case.writes.borrow_mut().laid(&vast);
    // SAFETY: the simulated device reaches the buffer only on this thread inside driver and control calls, and the buffer, declared ahead of the driver, stands until the stop the case proves.
    let passed = unsafe { case.held.submit_write(token(1), units(40, 1), memory) };
    assert_eq!(passed, Ok(()), "the write the hold would take passes on");
    assert_eq!(case.picked(), [1]);
    let lines = case.lines();
    let unheld = stated(&lines, "unheld");
    let why = unheld.first().and_then(|line| line["why"].as_str());
    let other = "the volume record's layout is not the layout the hold was armed by";
    assert_eq!(why, Some(other), "{lines:?}");
    assert_eq!((case.trip(), case.stands()), (None, (false, false, 0)));
    case.stopped();
    let scratch = Scratch::new();
    let mut writes = Writes::begin(scratch.path(), &header()).unwrap();
    let armed = writes.arm(&vast, Box::new(|| {})).is_some();
    assert!(!armed, "a layout of no regions arms no hold");
    let again = writes.arm(&LAYOUT, Box::new(|| {})).is_some();
    assert!(!again, "the record's one arming is spent");
}

/// A trip record's line is taken only where its range is one a device command names, in the shape of its
/// state's write, with one digest for each piece and the `kept` of its instant. Each row states one other
/// thing than a hold's record and is no trip record; beside a writes record of its tenure, the admission
/// of a start and of an owner refuses it.
#[test]
fn a_trip_record_of_no_device_range_or_of_another_shape_than_its_state_s_is_none() {
    let digest = sha256_of(b"a piece");
    let held = |len: u64| vec![0x5a_u8; len as usize];
    let stated = |instant: Instant, start: u64, len: u64| Trip {
        of: Header {
            instant,
            ..header()
        },
        kept: instant.keeps(),
        start,
        len: len as u32,
        old: held(len).chunks(PIECE).map(sha256_of).collect(),
        new: vec![digest.clone(); (len as usize).div_ceil(PIECE)],
        prefixes: match instant.keeps() {
            true => Vec::new(),
            false => Trip::prefixes(&held(len)),
        },
        removed: Vec::new(),
    };
    let whole = stated(Instant::ActivationWrite, 8 * UNIT, UNIT);
    assert_eq!(Trip::parse(&whole.line()), Some(whole.clone()));
    let segment = |start: u64, len: u64| stated(Instant::SegmentWrite, start, len);
    let rows = [
        ("a start off a unit", segment(40 * UNIT + 512, UNIT)),
        ("a length off a sector", segment(40 * UNIT, 100)),
        ("a length of no byte", segment(40 * UNIT, 0)),
        (
            "an end past the last byte",
            segment(u64::MAX - UNIT + 1, 2 * UNIT),
        ),
        (
            "no digest of what the range held",
            Trip {
                old: Vec::new(),
                ..whole.clone()
            },
        ),
        (
            "a digest more of the write's bytes",
            Trip {
                new: vec![digest.clone(); 2],
                ..whole.clone()
            },
        ),
        (
            "a landed write under a state that keeps its write",
            Trip {
                kept: false,
                prefixes: Trip::prefixes(&held(UNIT)),
                ..whole.clone()
            },
        ),
        (
            "an activation record at another unit",
            stated(Instant::ActivationWrite, 9 * UNIT, UNIT),
        ),
        (
            "an activation record of two units",
            stated(Instant::ActivationWrite, 8 * UNIT, 2 * UNIT),
        ),
        (
            "a suffix block of two units",
            stated(Instant::SuffixLanded, 22 * UNIT, 2 * UNIT),
        ),
        (
            "a root slot's write past the root area",
            stated(Instant::RootSlotWrite, 7 * UNIT, 2 * UNIT),
        ),
        (
            "a root slot's block at another byte than 0 or its own length",
            stated(Instant::RootSlotLanded, 4 * UNIT, UNIT),
        ),
        (
            "a root slot's block of more than the widest root unit",
            stated(Instant::RootSlotWrite, 0, 5 * UNIT),
        ),
        (
            "a suffix block inside the root area",
            stated(Instant::SuffixWrite, 2 * UNIT, UNIT),
        ),
        (
            "a landed suffix block inside the root area",
            stated(Instant::SuffixLanded, 7 * UNIT, UNIT),
        ),
        (
            "a landed suffix block at the activation record's unit",
            stated(Instant::SuffixLanded, 8 * UNIT, UNIT),
        ),
        (
            "a segment inside the root area",
            stated(Instant::SegmentWrite, 2 * UNIT, 4 * UNIT),
        ),
        (
            "a landed segment inside the root area",
            stated(Instant::SegmentLanded, 4 * UNIT, UNIT),
        ),
        (
            "a landed segment at the activation record's unit",
            stated(Instant::SegmentLanded, 8 * UNIT, UNIT),
        ),
        (
            "a header inside the root area",
            stated(Instant::HeaderWrite, 0, UNIT),
        ),
        (
            "a landed header that starts in the root area",
            stated(Instant::HeaderLanded, 7 * UNIT, 4 * UNIT),
        ),
    ];
    // The shapes the rows stand beside: each state's write at a place the state's name admits.
    let shaped = [
        stated(Instant::RootSlotWrite, 0, UNIT),
        stated(Instant::RootSlotLanded, UNIT, UNIT),
        stated(Instant::RootSlotLanded, 4 * UNIT, 4 * UNIT),
        stated(Instant::SuffixLanded, 9 * UNIT, UNIT),
        stated(Instant::SegmentLanded, 9 * UNIT, 4 * UNIT),
        stated(Instant::HeaderWrite, 9 * UNIT, UNIT),
    ];
    for trip in shaped {
        assert_eq!(Trip::parse(&trip.line()), Some(trip.clone()), "{trip:?}");
    }
    for (what, trip) in rows {
        let line = trip.line();
        assert_eq!(Trip::parse(&line), None, "{what}");
        let scratch = Scratch::new();
        drop(Writes::begin(scratch.path(), &trip.of).unwrap());
        std::fs::write(scratch.path().join(TRIP), &line).unwrap();
        let (instant, tenure) = (Some(trip.of.instant), (trip.of.run.as_str(), trip.of.cycle));
        let armed = super::hold::armed(instant, scratch.path(), tenure);
        assert!(armed.is_err(), "{what}: {armed:?}");
    }
    // The control of the admission's rows: the hold's own record beside its tenure's writes record.
    let scratch = Scratch::new();
    drop(Writes::begin(scratch.path(), &whole.of).unwrap());
    std::fs::write(scratch.path().join(TRIP), whole.line()).unwrap();
    let tenure = (whole.of.run.as_str(), whole.of.cycle);
    let later = super::hold::armed(Some(whole.of.instant), scratch.path(), tenure);
    let first = super::hold::Armed::Later(whole.of.instant, whole.of.ordinal);
    assert_eq!(later, Ok(first));
}

/// A landed hold's trip record states, for each piece of its range in the device's order, the digest of
/// the piece's first bytes at each multiple of 512 below the piece's length, in rising length, and its
/// reader takes exactly that list: a piece of 4,096 bytes has seven entries, and a last piece of 512
/// bytes has none. Over two whole pieces the list holds fourteen entries, seven at each piece's offset,
/// and the second piece's are digests of that piece's own first bytes. A list with an entry missing,
/// one twice, two swapped, a length of the whole piece
/// or of no whole sector, an offset past the range or a digest of another form is no trip record's,
/// and neither is a kept hold's that states an entry.
#[test]
fn a_trip_record_s_prefixes_are_exactly_the_shorter_lengths_of_a_landed_hold_s_pieces() {
    use super::hold::Prefix;
    let bytes: Vec<u8> = (0..PIECE).map(|at| (at / 512) as u8).collect();
    let landed = Trip {
        of: Header {
            instant: Instant::SuffixLanded,
            ..header()
        },
        kept: false,
        start: 22 * UNIT,
        len: UNIT as u32,
        old: vec![sha256_of(&bytes)],
        new: vec![sha256_of(b"the held write's bytes")],
        prefixes: Trip::prefixes(&bytes),
        removed: Vec::new(),
    };
    let entries = &landed.prefixes;
    let places: Vec<(u64, u32)> = (entries.iter())
        .map(|entry| (entry.offset, entry.len))
        .collect();
    let seven: Vec<(u64, u32)> = (1..8).map(|sectors| (0, sectors * 512)).collect();
    assert_eq!(places, seven);
    let digests: Vec<String> = (1..8).map(|at| sha256_of(&bytes[..at * 512])).collect();
    let stated: Vec<&String> = entries.iter().map(|entry| &entry.sha256).collect();
    assert_eq!(stated, digests.iter().collect::<Vec<_>>());
    assert_eq!(Trip::parse(&landed.line()), Some(landed.clone()));
    let entry = |offset: u64, len: u32| Prefix {
        offset,
        len,
        sha256: sha256_of(&bytes[..len as usize]),
    };
    let and = |entry: Prefix| [&entries[..], &[entry]].concat();
    let first = |entry: Prefix| [&[entry], &entries[1..]].concat();
    let mut swapped = entries.clone();
    swapped.swap(2, 3);
    let unformed = Prefix {
        sha256: "A".repeat(64),
        ..entries[0].clone()
    };
    let rows = [
        ("no entry", Vec::new()),
        ("one entry missing", [&entries[..3], &entries[4..]].concat()),
        ("one entry twice", [&entries[..4], &entries[3..]].concat()),
        ("two entries swapped", swapped),
        ("a length of the whole piece", and(entry(0, 4096))),
        ("a length of 600 bytes", first(entry(0, 600))),
        ("an offset of 4,096 bytes", and(entry(4096, 512))),
        ("a digest of another form", first(unformed)),
    ];
    for (what, prefixes) in rows {
        let trip = Trip {
            prefixes,
            ..landed.clone()
        };
        assert_eq!(Trip::parse(&trip.line()), None, "{what}");
    }
    let line = landed.line();
    let fourth = line.replacen("\"len\":512,", "\"len\":512,\"more\":0,", 1);
    let two = line.replacen("\"len\":512,", "", 1);
    assert!(fourth != line && two != line, "premise: {line}");
    assert_eq!(Trip::parse(&fourth), None, "an entry of four members");
    assert_eq!(Trip::parse(&two), None, "an entry of two members");
    let kept = Trip {
        of: Header {
            instant: Instant::SuffixWrite,
            ..header()
        },
        kept: true,
        prefixes: Vec::new(),
        ..landed.clone()
    };
    assert_eq!(Trip::parse(&kept.line()), Some(kept.clone()));
    let stating = Trip {
        prefixes: vec![entries[0].clone()],
        ..kept.clone()
    };
    assert_eq!(Trip::parse(&stating.line()), None, "a kept hold's entry");
    let long = [&bytes[..], &[0x77; 512][..]].concat();
    let tail = Trip {
        of: Header {
            instant: Instant::SegmentLanded,
            ..header()
        },
        start: 40 * UNIT,
        len: long.len() as u32,
        old: long.chunks(PIECE).map(sha256_of).collect(),
        new: vec![sha256_of(b"the held write's bytes"); 2],
        prefixes: Trip::prefixes(&long),
        ..landed.clone()
    };
    assert_eq!(tail.prefixes, landed.prefixes, "a last piece of 512 bytes");
    assert_eq!(Trip::parse(&tail.line()), Some(tail.clone()));
    let whole = Prefix {
        offset: UNIT,
        len: 512,
        sha256: sha256_of(&long[PIECE..]),
    };
    let stating = Trip {
        prefixes: [&tail.prefixes[..], &[whole]].concat(),
        ..tail.clone()
    };
    assert_eq!(Trip::parse(&stating.line()), None, "the last piece's entry");
    // Two whole pieces, each sector of bytes of its own: the fourteen places by their figures, and
    // the second piece's entries as digests of that piece's bytes from its own first byte.
    let two: Vec<u8> = (0..2 * PIECE).map(|at| (at / 512) as u8 + 1).collect();
    let stated = Trip::prefixes(&two);
    let places: Vec<(u64, u32)> = (stated.iter())
        .map(|entry| (entry.offset, entry.len))
        .collect();
    let fourteen = [
        (0, 512),
        (0, 1024),
        (0, 1536),
        (0, 2048),
        (0, 2560),
        (0, 3072),
        (0, 3584),
        (4096, 512),
        (4096, 1024),
        (4096, 1536),
        (4096, 2048),
        (4096, 2560),
        (4096, 3072),
        (4096, 3584),
    ];
    assert_eq!(places, fourteen, "two whole pieces");
    let (shortest, longest) = (sha256_of(&two[4096..4608]), sha256_of(&two[4096..7680]));
    assert_eq!(stated[7].sha256, shortest, "the second piece at 512 bytes");
    assert_eq!(stated[13].sha256, longest, "the second piece at 3,584");
    assert_ne!(stated[7].sha256, stated[0].sha256, "premise");
}

/// The hold takes a write only in the shape of its state's. Under `activation-write` a write of two units
/// at the activation record's unit and a write of one sector there pass on, and the write of one unit is
/// held. Under `suffix-write` a write of two units inside the delta region behind a fill passes on, and
/// the block of one unit behind it is held.
#[test]
fn a_write_of_another_shape_than_its_state_s_passes_on_ahead_of_the_hold() {
    let arena = arena();
    let buffers: Vec<_> = (0..3)
        .map(|_| arena.acquire(PoolKind::ReceiveWrite).unwrap())
        .collect();
    let memory = |at: usize, len: u64| buffers[at].range(len as u32).unwrap();
    {
        let mut case = holding(Instant::ActivationWrite);
        // SAFETY: the simulated device reaches a buffer only on this thread inside driver and control calls, each write has a buffer of its own, and the buffers, declared ahead of the driver, stand until the stop the row proves.
        let wide = unsafe {
            case.held
                .submit_write(token(1), units(8, 2), memory(0, 2 * UNIT))
        };
        assert_eq!(wide, Ok(()), "two units at the activation record's unit");
        let sector = DeviceRange::new(8 * UNIT, 512).unwrap();
        // SAFETY: as above.
        let narrow = unsafe { case.held.submit_write(token(2), sector, memory(1, 512)) };
        assert_eq!(narrow, Ok(()), "one sector at the activation record's unit");
        assert_eq!(case.picked(), [1, 2]);
        assert_eq!(case.trip(), None, "no hold at a write of another shape");
        // SAFETY: as above.
        let kept = unsafe {
            case.held
                .submit_write(token(3), units(8, 1), memory(2, UNIT))
        };
        assert!(kept.is_err(), "the activation record's write is kept");
        let held = case.trip().map(|trip| (trip.start, trip.len));
        assert_eq!(held, Some((8 * UNIT, UNIT as u32)));
        case.stopped();
    }
    let mut case = holding(Instant::SuffixWrite);
    // SAFETY: as above.
    unsafe {
        case.held
            .submit_write(token(1), units(40, 1), memory(0, UNIT))
    }
    .unwrap();
    // SAFETY: as above.
    let wide = unsafe {
        case.held
            .submit_write(token(2), units(22, 2), memory(1, 2 * UNIT))
    };
    assert_eq!(wide, Ok(()), "two units inside the delta region");
    assert_eq!(case.picked(), [1, 2]);
    assert_eq!(case.trip(), None, "no hold at a write of another shape");
    // SAFETY: as above.
    let kept = unsafe {
        case.held
            .submit_write(token(3), units(24, 1), memory(2, UNIT))
    };
    assert!(kept.is_err(), "the suffix block is kept");
    let held = case.trip().map(|trip| (trip.start, trip.len));
    assert_eq!(held, Some((24 * UNIT, UNIT as u32)));
    case.stopped();
}

/// A write that starts in the root area and crosses its end is no root slot's write, and leaves the
/// first slot's write still to come. Ahead of the slots the tenure writes two units at unit 7, the root
/// area's last unit and the activation record's. Under `root-slot-write` the write of the first slot's
/// block, at byte 0, is then held: counted as the tenure's first root write, the crossing write would
/// leave the state with no write to hold. Under `root-slot-landed` the first slot's block passes on and
/// the other slot's, one block behind it, is held: counted, the crossing write would have the first
/// slot's block held as the other slot's.
#[test]
fn a_write_across_the_root_area_s_end_is_no_slot_s_write_and_leaves_the_first_slot_to_come() {
    let arena = arena();
    let buffers: Vec<_> = (0..3)
        .map(|_| arena.acquire(PoolKind::ReceiveWrite).unwrap())
        .collect();
    let memory = |at: usize, count: u32| buffers[at].range(count * UNIT as u32).unwrap();
    for instant in [Instant::RootSlotWrite, Instant::RootSlotLanded] {
        let name = instant.name();
        let mut case = holding(instant);
        // SAFETY: the simulated device reaches a buffer only on this thread inside driver and control calls, each write has a buffer of its own, and the buffers, declared ahead of the driver, stand until the stop the row proves.
        let across = unsafe { case.held.submit_write(token(1), units(7, 2), memory(0, 2)) };
        assert_eq!(across, Ok(()), "{name}: the write across the area's end");
        assert_eq!(case.picked(), [1], "{name}");
        assert_eq!(case.trip(), None, "{name}: no hold at the crossing write");
        // SAFETY: as above.
        let first = unsafe { case.held.submit_write(token(2), units(0, 1), memory(1, 1)) };
        if instant.keeps() {
            assert!(first.is_err(), "{name}: the first slot's block is kept");
            let held = case.trip().map(|trip| (trip.start, trip.kept));
            assert_eq!(held, Some((0, true)), "{name}");
            case.stopped();
            continue;
        }
        assert_eq!(first, Ok(()), "{name}: the first slot's block passes on");
        assert_eq!(case.picked(), [2], "{name}");
        assert_eq!(case.trip(), None, "{name}: no hold at the first slot");
        // SAFETY: as above.
        let other = unsafe { case.held.submit_write(token(3), units(1, 1), memory(2, 1)) };
        assert_eq!(other, Ok(()), "{name}: the other slot's block passes on");
        assert_eq!(case.picked(), [0_u64; 0], "{name}: its completion");
        let held = case.trip().map(|trip| (trip.start, trip.kept));
        assert_eq!(held, Some((UNIT, false)), "{name}");
        case.stopped();
    }
}

/// A root-shaped write spans at most 16,384 bytes and starts at offset zero or at an offset equal to
/// its length. The driver's first root-shaped write sets the slot width. `root-slot-landed` withholds
/// the completion of the next root-shaped write of that width at another start, in either order of the
/// slots. The wrapper forwards an intervening root-shaped write of another width and hands its
/// completion on. The case picks each completion before the next submit, so the hold is still armed at
/// each write that overlaps an earlier one.
#[test]
fn a_root_write_of_another_width_than_the_first_is_not_held_as_the_other_slot_s() {
    let arena = arena();
    let buffers: Vec<_> = (0..3)
        .map(|_| arena.acquire(PoolKind::ReceiveWrite).unwrap())
        .collect();
    let submit = |case: &mut Holding, number: u64, (at, count): (u64, u64)| {
        let memory = buffers[number as usize - 1].range((count * UNIT) as u32);
        // SAFETY: The simulated device accesses buffers only on this thread during driver and control calls. Each row uses distinct buffers for its writes, the driver stops before buffer reuse, and `buffers` outlives `case`.
        unsafe {
            case.held
                .submit_write(token(number), units(at, count), memory.unwrap())
        }
    };
    let (slot_a, slot_b) = ((0_u64, 4_u64), (4_u64, 4_u64));
    let rows = [
        (slot_a, (1_u64, 1_u64), slot_b),
        (slot_b, (1, 1), slot_a),
        (slot_b, (2, 2), slot_a),
    ];
    for (first, stray, other) in rows {
        let row = format!("the units and counts {first:?}, {stray:?}, {other:?}");
        let mut case = holding(Instant::RootSlotLanded);
        let slot = submit(&mut case, 1, first);
        assert_eq!(slot, Ok(()), "{row}: the first slot's block passes on");
        assert_eq!(case.picked(), [1], "{row}: the first slot's completion");
        let passed = submit(&mut case, 2, stray);
        assert_eq!(passed, Ok(()), "{row}: the stray block passes on");
        assert_eq!(case.picked(), [2], "{row}: the stray block's completion");
        let lines = case.lines();
        assert!(stated(&lines, "held").is_empty(), "{row}: {lines:?}");
        let stands = (case.trip(), case.parks.get());
        assert_eq!(stands, (None, 0), "{row}: no hold at the stray block");
        let landed = submit(&mut case, 3, other);
        assert_eq!(landed, Ok(()), "{row}: the other slot's block passes on");
        assert_eq!(case.picked(), [0_u64; 0], "{row}: its completion");
        let (start, len) = (other.0 * UNIT, other.1 * UNIT);
        let held = case.trip().map(|trip| (trip.start, trip.len, trip.kept));
        assert_eq!(held, Some((start, len as u32, false)), "{row}");
        let lines = case.lines();
        let last = &lines.last().expect("the hold's line")["held"];
        let named = (last["start"].as_u64(), last["len"].as_u64());
        assert_eq!(named, (Some(start), Some(len)), "{row}: {lines:?}");
        assert_eq!(case.parks.get(), 1, "{row}: one park");
        case.stopped();
    }
}

/// No hold stands whose trip record its readers could not read. With the record's bound below the trip
/// record's line, which states the tenure and a digest more than a write's line, the arming ends behind
/// the read at the hold: the write passes on behind its own line and its completion is handed on, the
/// `unheld` line says why, and neither a hold's line nor a trip record stands.
#[test]
fn a_hold_whose_trip_record_would_pass_its_readers_bound_ends_the_arming() {
    let arena = arena();
    let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let memory = buffer.range(UNIT as u32).unwrap();
    for instant in [Instant::SegmentWrite, Instant::SegmentLanded] {
        let mut case = holding(instant);
        case.writes.borrow_mut().within(300);
        // SAFETY: the simulated device reaches the buffer only on this thread inside driver and control calls, the write's completion is picked ahead of the next row's submit, and the buffer, declared ahead of the driver, stands until the stop the row proves.
        let passed = unsafe { case.held.submit_write(token(1), units(40, 1), memory) };
        assert_eq!(passed, Ok(()), "{instant:?}: the write passes on");
        assert_eq!(case.picked(), [1], "{instant:?}");
        let lines = case.lines();
        let unheld = stated(&lines, "unheld");
        let why = unheld.first().and_then(|line| line["why"].as_str());
        let over = "the hold's trip record would pass the bytes its readers take";
        assert_eq!(why, Some(over), "{instant:?}: {lines:?}");
        assert!(stated(&lines, "held").is_empty(), "{instant:?}: {lines:?}");
        assert_eq!((case.trip(), case.parks.get()), (None, 0), "{instant:?}");
        assert!(!case.writes.borrow().latched(), "{instant:?}");
        case.stopped();
    }
}

/// The end of an arming under a landed write's token has a line of its own. Where that line does not
/// sync, here over a record that left its name, the record latches, and the read or the reservation
/// command submitted under the token is refused ahead of the driver, which gets no call.
#[test]
fn a_command_under_a_landed_write_s_token_is_refused_where_the_arming_s_end_does_not_sync() {
    let arena = arena();
    let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let memory = buffer.range(UNIT as u32).unwrap();
    for reserves in [false, true] {
        let mut case = holding(Instant::SegmentLanded);
        // The read at the hold is the wrapper's first submit and the held write its second, which
        // unwinds ahead of the device.
        case.control.unwind_after(1, Some(Unwind::Submit));
        let submitted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            // SAFETY: the simulated device reaches the buffer only on this thread inside driver and control calls, queued no command of the write that unwound, and the buffer, declared ahead of the driver, stands until the stop the row proves.
            unsafe { case.held.submit_write(token(1), units(40, 1), memory) }
        }));
        assert!(submitted.is_err(), "the held write's submit unwinds");
        assert!(!case.writes.borrow().latched(), "reserves {reserves}");
        let dir = case.scratch.path();
        std::fs::rename(dir.join(WRITES), dir.join("moved")).unwrap();
        let calls = case.control.driver_calls();
        let refused = match reserves {
            // SAFETY: as above; a refusal ends the obligation at once.
            false => unsafe { case.held.submit_read(token(1), units(44, 1), memory) },
            true => {
                let report = ReservationCommand::Report { not_before: 0 };
                // SAFETY: as above.
                unsafe { case.held.submit_reservation(token(1), report, memory) }
            }
        };
        assert_eq!(refused, Err(GONE), "reserves {reserves}");
        assert!(case.writes.borrow().latched(), "reserves {reserves}");
        let reached = case.control.driver_calls() - calls;
        assert_eq!(reached, 0, "reserves {reserves}: no call of the driver");
        case.stopped();
    }
}

/// The command's own arming, as the owner's tenure runs it: `holding` arms a record the tenure begins by
/// the layout the owner sizes for its shape and pattern, and passes every other arming on as it is. A
/// write on each side of the sized layout's payload edge shows whose regions the hold has: under
/// `segment-write`, with the driver refusing the read at the hold, the write of the last unit below the
/// payload passes on with no line of an arming, and the write of the payload's first unit ends the arming
/// behind an `unheld` line at its start. The record the command armed states that hold's regions in its
/// first line behind the header, ahead of its attach's line. An arming of no record comes back as it
/// went in, and over a
/// pattern that does not size the record stays unarmed: the payload's first write passes on with no line,
/// and the record states no regions.
#[test]
fn the_command_arms_a_begun_record_by_the_layout_the_owner_sizes() {
    use super::hold::Arming;
    use super::sizing::{self, Pattern};
    let full = SubmitRefusal {
        reason: RefusalReason::QueueFull,
        code: Some(7),
    };
    let sizes = Run::of(1).pattern;
    let unfit = Pattern {
        fills: u64::MAX,
        invalidations: 1,
    };
    assert!(sizing::sized(&widened(&shape()), unfit, &super::owner::BOUNDS).is_err());
    let edge = sizing::sized(&widened(&shape()), sizes, &super::owner::BOUNDS);
    let edge = edge.expect("the cases' shape sizes").layout.units;
    let unparked = || -> Box<dyn FnMut()> { Box::new(|| panic!("no hold stands")) };
    let plain = super::commands::holding(Arming::Plain, &widened(&shape()), sizes, unparked());
    assert!(matches!(plain, Arming::Plain), "an arming of no record");
    let arena = arena();
    let buffers: Vec<_> = (0..2)
        .map(|_| arena.acquire(PoolKind::ReceiveWrite).unwrap())
        .collect();
    let memory = |at: usize| buffers[at].range(UNIT as u32).unwrap();
    for (pattern, armed) in [(sizes, true), (unfit, false)] {
        let scratch = Scratch::new();
        let begun = Header {
            instant: Instant::SegmentWrite,
            ..header()
        };
        let writes = Writes::begin(scratch.path(), &begun).unwrap();
        let arming = Arming::Recorded(writes);
        let arming = super::commands::holding(arming, &widened(&shape()), pattern, unparked());
        let Arming::Recorded(writes) = arming else {
            panic!("a record's arming comes back as one");
        };
        let (disk, control) = attached(config_for(29));
        let mut held = HoldAt::new(disk, Rc::new(RefCell::new(writes)));
        // SAFETY: the simulated device reaches a buffer only on this thread inside driver and control calls, each write has a buffer of its own, and the buffers, declared ahead of the driver, stand until the stop the row proves.
        unsafe { held.submit_write(token(1), units(edge - 1, 1), memory(0)) }.unwrap();
        // The driver refuses its next submit: the read at the hold where a hold is armed, else the write.
        control.refuse_next(full);
        // SAFETY: as above.
        let named = unsafe { held.submit_write(token(2), units(edge, 1), memory(1)) };
        assert_eq!(
            named.is_ok(),
            armed,
            "armed {armed}: the read is what is refused"
        );
        let lines = lines_behind(scratch.path());
        let unheld: Vec<Option<u64>> = (stated(&lines, "unheld").iter())
            .map(|line| line["start"].as_u64())
            .collect();
        let ended = if armed {
            vec![Some(edge * UNIT)]
        } else {
            Vec::new()
        };
        assert_eq!(unheld, ended, "armed {armed}: {lines:?}");
        // The command has the record it armed state the hold's regions, once: the line is the record's
        // first behind its header, ahead of the attach's line, under the header's instant and with
        // the sized layout's payload edge. A record it did not arm states none.
        let stated = |at: &usize| lines[*at].get("armed").is_some();
        let stated: Vec<usize> = (0..lines.len()).filter(stated).collect();
        let first = if armed { vec![0] } else { Vec::new() };
        assert_eq!(stated, first, "armed {armed}: {lines:?}");
        if armed {
            let regions = &lines[0]["armed"];
            let of = (regions["instant"].as_str(), regions["payload"].as_u64());
            let sized = (Some(Instant::SegmentWrite.name()), Some(edge * UNIT));
            assert_eq!(of, sized, "{lines:?}");
            assert!(lines[1].get("attach").is_some(), "{lines:?}");
        }
        control.set_quiesce(QuiesceMode::Reset);
        assert_eq!(held.quiesce(), QuiesceStatus::Stopped);
    }
}

/// The lines a hold leaves replay only as the wrapper writes them. Each row alters one member of a
/// hold's line or of the line of an arming's end in a record the wrapper wrote, and the record no longer
/// replays: a status beside a kept write, a kept write stated as a landed one, a landed write with no
/// status or with one that states no whole transfer, a range of no byte, a member more, and for the
/// arming's end an instant that names no state and a reason that is no text.
#[test]
fn a_hold_s_line_that_is_not_the_wrapper_s_does_not_replay() {
    type Alter = fn(&mut Value);
    let full = SubmitRefusal {
        reason: RefusalReason::QueueFull,
        code: Some(7),
    };
    let arena = arena();
    let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let memory = buffer.range(UNIT as u32).unwrap();
    // The record of a kept hold, of a landed one, and of an arming that ended at a refused read.
    let written = |instant: Instant, refused: bool| {
        let mut case = holding(instant);
        if refused {
            case.control.refuse_next(full);
        }
        // SAFETY: the simulated device reaches the buffer only on this thread inside driver and control calls, and the buffer, declared ahead of the driver, stands until the stop the record's case proves.
        let _ = unsafe { case.held.submit_write(token(1), units(40, 1), memory) };
        let _ = case.picked();
        let text = std::fs::read_to_string(case.scratch.path().join(WRITES)).unwrap();
        case.stopped();
        text
    };
    let kept = written(Instant::SegmentWrite, false);
    let landed = written(Instant::SegmentLanded, false);
    let ended = written(Instant::SegmentLanded, true);
    let rows: [(&str, &str, &str, Alter); 10] = [
        ("a status beside a kept write", &kept, "held", |held| {
            held["status"] = json!({ "kernel": 4096 });
        }),
        ("a kept write as a landed one", &kept, "held", |held| {
            held["kept"] = json!(false);
        }),
        ("a kept write of no byte", &kept, "held", |held| {
            held["len"] = json!(0);
        }),
        ("a member more", &kept, "held", |held| {
            held["write"] = json!(0);
        }),
        ("a landed write with no status", &landed, "held", |held| {
            held["status"] = Value::Null;
        }),
        ("a landed write's failed status", &landed, "held", |held| {
            held["status"] = json!({ "kernel": -5 });
        }),
        (
            "an end's instant that names no state",
            &ended,
            "unheld",
            |ended| {
                ended["instant"] = json!("segment");
            },
        ),
        ("an end's range of no byte", &ended, "unheld", |ended| {
            ended["len"] = json!(0);
        }),
        (
            "an end's reason that is no text",
            &ended,
            "unheld",
            |ended| {
                ended["why"] = json!(7);
            },
        ),
        ("an end's member more", &ended, "unheld", |ended| {
            ended["write"] = json!(0);
        }),
    ];
    for (what, record, member, alter) in rows {
        let replayed = super::reading::replay(record.as_bytes());
        assert!(
            replayed.is_ok(),
            "premise: the wrapper's own record replays"
        );
        let altered: String = (record.split_inclusive('\n'))
            .map(|line| {
                let stated: Option<Value> = serde_json::from_str(line.trim_end()).ok();
                match stated.filter(|stated| stated.get(member).is_some()) {
                    Some(mut stated) => {
                        alter(&mut stated[member]);
                        format!("{stated}\n")
                    }
                    None => line.to_owned(),
                }
            })
            .collect();
        assert_ne!(altered, record, "{what}: the record states the line");
        let refused = super::reading::replay(altered.as_bytes());
        assert!(refused.is_err(), "{what}");
    }
}

/// The trip record states the two images of the held range: `old`, one digest for each piece of what the
/// range held at the hold, as the read through the driver gave it, and `new`, one for each piece of the
/// held write's own bytes. The write lends two pieces of bytes of its own over a range of two pieces of
/// other bytes. For a state that keeps its write and for one that lands it, the published record's
/// digests are those of the two images, piece for piece, the medium holds the old image behind the kept
/// write and the new one behind the landed one, and the write's buffer holds what it lent.
#[test]
fn the_trip_record_states_what_the_range_held_and_the_write_s_own_bytes_piece_for_piece() {
    let image = |first: u8| -> Vec<u8> { [[first; IO_UNIT], [first + 1; IO_UNIT]].concat() };
    let digests = |image: &[u8]| -> Vec<String> { image.chunks(PIECE).map(sha256_of).collect() };
    let (stood, lent) = (image(0x11), image(0xa5));
    let arena = arena();
    let mut buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    for instant in [Instant::SegmentWrite, Instant::SegmentLanded] {
        let name = instant.name();
        buffer.bytes_mut()[..2 * IO_UNIT].copy_from_slice(&lent);
        let memory = buffer.range(2 * UNIT as u32).unwrap();
        let mut case = holding(instant);
        let (media, at) = (case.control.shared_media(), 40 * IO_UNIT);
        media.borrow_mut()[at..at + 2 * IO_UNIT].copy_from_slice(&stood);
        // SAFETY: the simulated device reaches the buffer only on this thread inside driver and control calls, and the buffer, declared ahead of the driver, stands until the stop the row proves; its bytes are read again only behind that stop.
        let submitted = unsafe { case.held.submit_write(token(1), units(40, 2), memory) };
        assert_eq!(submitted.is_err(), instant.keeps(), "{name}");
        assert_eq!(
            case.picked(),
            [0_u64; 0],
            "{name}: the held write's completion"
        );
        let trip = case.trip().expect("the hold's trip record");
        let held = (trip.start, trip.len, trip.kept);
        assert_eq!(
            held,
            (40 * UNIT, 2 * UNIT as u32, instant.keeps()),
            "{name}"
        );
        assert_eq!(trip.old, digests(&stood), "{name}: what the range held");
        assert_eq!(trip.new, digests(&lent), "{name}: the write's own bytes");
        let behind = if instant.keeps() { &stood } else { &lent };
        let holds = media.borrow()[at..at + 2 * IO_UNIT] == behind[..];
        assert!(holds, "{name}: the medium behind the hold");
        case.stopped();
        let whole = buffer.bytes()[..2 * IO_UNIT] == lent[..];
        assert!(whole, "{name}: the write's buffer holds what it lent");
    }
}

fn pointed(instant: Instant) -> Holding {
    let scratch = Scratch::new();
    let begun = Header {
        instant,
        ..header()
    };
    let mut writes = Writes::begin(scratch.path(), &begun).unwrap();
    writes.pointed();
    let (disk, control) = attached(config_for(29));
    let parks = Rc::new(Cell::new(0_u32));
    let (parked, device) = (Rc::clone(&parks), control.clone());
    let park = Box::new(move || parked.set(parked.get() + 1));
    let hold = writes.arm(&LAYOUT, park).expect("a record's hold");
    hold.turn = Box::new(move || device.tick(64));
    assert!(writes.regioned(), "the line of the hold's regions");
    let writes = Rc::new(RefCell::new(writes));
    let held = HoldAt::new(disk, Rc::clone(&writes));
    Holding {
        scratch,
        writes,
        held,
        control,
        parks,
    }
}

#[test]
fn each_point_holds_the_first_write_of_its_state_behind_a_publication() {
    let whole = [8_u64, 0, 9, 40, 21, 13, 44, 36, 22, 23];
    let held_at = [
        (Instant::SegmentWrite, 6, 1),
        (Instant::SegmentLanded, 6, 1),
        (Instant::HeaderWrite, 7, 1),
        (Instant::HeaderLanded, 7, 1),
        (Instant::SuffixWrite, 8, 1),
        (Instant::SuffixLanded, 8, 1),
        (Instant::CheckpointWrite, 5, 1),
        (Instant::CheckpointLanded, 5, 1),
        (Instant::InvalidationWrite, 9, 2),
        (Instant::InvalidationLanded, 9, 2),
    ];
    assert_eq!(held_at.map(|(instant, ..)| instant), Instant::POINTS);
    let unpublished = [8_u64, 0, 9, 40, 44, 36, 13];
    let uncaptured = [8_u64, 0, 40, 21, 13, 14];
    let unfed = [8_u64, 0, 9, 21, 40, 44];
    let failed = [8_u64, 0, 9, 40, 21, 44];
    let held = |(instant, at, published)| (&whole[..], instant, Some((at, published)), None);
    let unheld = |order, instant, failing| (order, instant, None, failing);
    let rows = (held_at.into_iter().map(held))
        .chain(Instant::POINTS.map(|instant| unheld(&unpublished[..], instant, None)))
        .chain([
            unheld(&uncaptured[..], Instant::CheckpointWrite, None),
            unheld(&unfed[..], Instant::SegmentWrite, None),
            unheld(&failed[..], Instant::SegmentWrite, Some(4_usize)),
        ]);
    let arena = arena_with(4, whole.len() as u32);
    let gone = {
        use crate::storage::recovery::delta::Cause;
        use crate::storage::recovery::delta_tests::{remove, wide};
        delta_block(2, &[remove(&wide(0, 40, 1), Cause::Invalidate)], false)
    };
    let buffers: Vec<_> = (0..whole.len())
        .map(|number| {
            let mut buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
            match number {
                9 => buffer.bytes_mut()[..IO_UNIT].copy_from_slice(&gone),
                _ => buffer.bytes_mut()[..IO_UNIT].fill(number as u8 + 1),
            }
            buffer
        })
        .collect();
    for (order, instant, at, failing) in rows {
        let name = instant.name();
        let mut case = pointed(instant);
        let mut handed = Vec::new();
        for (number, (unit, buffer)) in order.iter().zip(&buffers).enumerate() {
            let memory = buffer.range(UNIT as u32).unwrap();
            // SAFETY: the simulated device reaches a buffer only on this thread inside driver and control calls, each write has a buffer of its own, and the buffers, declared ahead of the driver, stand until the stop the row proves.
            let _ = unsafe {
                case.held
                    .submit_write(token(number as u64 + 1), units(*unit, 1), memory)
            };
            if failing == Some(number) {
                let status = DeviceStatus::Kernel(-5);
                (case.control).fault(token(number as u64 + 1), Fault::Status(status));
            }
            handed.extend(case.picked());
        }
        handed.extend(case.picked());
        let lines = case.lines();
        let regions = &lines[0]["armed"];
        assert_eq!(regions["behind"], json!("publication"), "{name}: {regions}");
        let hold = lines.last().and_then(|line| line.get("held"));
        let named = hold.map(|hold| (hold["start"].as_u64(), hold["kept"].as_bool()));
        let kept = name.ends_with("-write");
        let expected = at.map(|(at, _)| (Some(order[at] * UNIT), Some(kept)));
        assert_eq!(named, expected, "{name}: {order:?}");
        let ahead = at.map_or(order.len(), |(at, _)| at) as u64;
        let ahead: Vec<u64> = (1..=ahead).collect();
        assert_eq!(handed, ahead, "{name}: the writes ahead of the held one");
        assert_eq!(case.parks.get(), u32::from(at.is_some()), "{name}");
        let record = std::fs::read(case.scratch.path().join(WRITES)).unwrap();
        let replayed = super::reading::replay(&record);
        let published = replayed.map(|replay| replay.published);
        assert_eq!(published, Ok(at.map(|(_, published)| published)), "{name}");
        let relabels = [
            (Instant::HeaderWrite, Instant::SegmentWrite),
            (Instant::CheckpointWrite, Instant::SegmentWrite),
            (Instant::SegmentWrite, Instant::HeaderWrite),
        ];
        let other = relabels.iter().find(|(held, _)| *held == instant);
        if let Some((_, other)) = other.filter(|_| at.is_some()) {
            let relabeled = String::from_utf8(record).unwrap();
            let relabeled = relabeled.replace(name, other.name());
            let refused = super::reading::replay(relabeled.as_bytes()).err();
            let refused = refused.unwrap_or_default();
            assert!(
                refused.contains("behind a publication"),
                "{name} as {}: {refused}",
                other.name()
            );
        }
        case.stopped();
    }
}

#[test]
fn a_point_s_hold_replays_by_each_write_a_driver_took_and_each_completion_in_the_record_s_order() {
    let behind = [8_u64, 0, 9, 40, 21, 44];
    let header: Vec<u64> = behind.iter().copied().chain([36]).collect();
    let suffix: Vec<u64> = behind.iter().copied().chain([22]).collect();
    let slot = [8_u64, 0, 40, 21, 9, 13];
    let (in_order, slot_first) = ([0_u64, 1, 2, 3, 4], [0_u64, 1, 2, 4, 3]);
    // Each row holds the point, the units in submit order, the unit whose write stays pending on the
    // device, the optional unit whose write completes before the pending write, and the write numbers of
    // the `completed` lines in record order. The hold takes the last unit.
    let rows = [
        (Instant::HeaderWrite, &header[..], 44, None, in_order),
        (Instant::HeaderLanded, &header[..], 44, None, in_order),
        (Instant::SuffixWrite, &suffix[..], 44, None, in_order),
        (Instant::SuffixLanded, &suffix[..], 44, None, in_order),
        (Instant::CheckpointWrite, &slot[..], 21, Some(9), slot_first),
        (
            Instant::CheckpointLanded,
            &slot[..],
            21,
            Some(9),
            slot_first,
        ),
    ];
    let arena = arena_with(4, header.len() as u32);
    let buffers: Vec<_> = (0..header.len())
        .map(|number| {
            let mut buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
            buffer.bytes_mut()[..IO_UNIT].fill(number as u8 + 1);
            buffer
        })
        .collect();
    for (instant, order, late, ahead, stated) in rows {
        let name = instant.name();
        let mut case = pointed(instant);
        let mut waits = None;
        for (number, (unit, buffer)) in order.iter().zip(&buffers).enumerate() {
            let own = token(number as u64 + 1);
            let memory = buffer.range(UNIT as u32).unwrap();
            // SAFETY: The simulated device accesses a buffer only on this thread inside driver and control calls. Each write has its own buffer, and the buffers outlive the driver's proven stop.
            let _ = unsafe { case.held.submit_write(own, units(*unit, 1), memory) };
            if *unit == late {
                case.control.hold(own);
                waits = Some(own);
                continue;
            }
            if Some(*unit) == ahead {
                case.control.post(own);
                case.control.release(waits.expect("a write that waits"));
            }
            let _ = case.picked();
        }
        let lines = case.lines();
        let held = lines.last().and_then(|line| line["held"]["start"].as_u64());
        let last = order.last().map(|unit| unit * UNIT);
        assert_eq!(held, last, "{name}: the hold takes the last write");
        let completed = lines.iter().filter_map(|line| line["completed"].as_u64());
        let completed: Vec<u64> = completed.collect();
        assert_eq!(completed, stated, "{name}: the `completed` lines");
        let record = std::fs::read(case.scratch.path().join(WRITES)).unwrap();
        let replayed = super::reading::replay(&record);
        let published = replayed.map(|replay| replay.published);
        assert_eq!(published, Ok(Some(1)), "{name}");
        let text = String::from_utf8(record).unwrap();
        let forged = if ahead.is_some() {
            let mut lines: Vec<&str> = text.lines().collect();
            let completed = |number: u64| {
                let states = |line: &&str| {
                    let line: Value = serde_json::from_str(line).unwrap();
                    line["completed"] == json!(number)
                };
                lines.iter().position(states).expect("a `completed` line")
            };
            let (slot, block) = (completed(4), completed(3));
            lines.swap(slot, block);
            format!("{}\n", lines.join("\n"))
        } else {
            text.replace(name, &name.replace("header", "segment"))
        };
        if forged != text {
            let refused = super::reading::replay(forged.as_bytes()).err();
            let refused = refused.unwrap_or_default();
            assert!(
                refused.contains("behind a publication"),
                "{name}, with the block's completion first or as a segment's hold: {refused}"
            );
        }
        case.stopped();
    }
}

#[test]
fn a_block_s_completion_publishes_that_block_alone() {
    enum Act {
        Write(u64),
        Wide(u64),
        Pend(u64),
        Land(u64),
    }
    use Act::{Land, Pend, Wide, Write};
    let rows = [
        (
            "a block behind no payload write completes over a pending candidate of its unit",
            vec![
                Pend(21),
                Write(40),
                Pend(21),
                Land(0),
                Write(44),
                Land(2),
                Write(48),
            ],
            48_u64,
        ),
        (
            "a two-unit write into the delta region stands between a payload write and a block",
            vec![
                Write(40),
                Wide(22),
                Write(21),
                Write(44),
                Write(23),
                Write(48),
            ],
            48,
        ),
    ];
    let arena = arena_with(4, 8);
    let buffers: Vec<_> = (0..8_u8)
        .map(|number| {
            let mut buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
            buffer.bytes_mut()[..IO_UNIT].fill(number + 1);
            buffer
        })
        .collect();
    for (name, acts, held) in rows {
        for instant in [Instant::SegmentWrite, Instant::SegmentLanded] {
            let mut case = pointed(instant);
            let mut submitted = 0_u64;
            for act in &acts {
                match *act {
                    Write(unit) | Wide(unit) | Pend(unit) => {
                        let count = if matches!(act, Wide(_)) { 2 } else { 1 };
                        let buffer = &buffers[submitted as usize];
                        let memory = buffer.range((count * UNIT) as u32).unwrap();
                        submitted += 1;
                        let own = token(submitted);
                        // SAFETY: The simulated device accesses a buffer only on this thread inside driver and control calls. Each write has its own buffer, and the buffers outlive the driver's proven stop.
                        let _ = unsafe { case.held.submit_write(own, units(unit, count), memory) };
                        if matches!(act, Pend(_)) {
                            case.control.hold(own);
                        }
                    }
                    Land(write) => case.control.release(token(write + 1)),
                }
                let _ = case.picked();
            }
            let lines = case.lines();
            let start = lines.last().and_then(|line| line["held"]["start"].as_u64());
            let point = instant.name();
            assert_eq!(start, Some(held * UNIT), "{name}, {point}");
            let record = std::fs::read(case.scratch.path().join(WRITES)).unwrap();
            let replayed = super::reading::replay(&record);
            let published = replayed.map(|replay| replay.published);
            assert_eq!(published, Ok(Some(1)), "{name}, {point}");
            case.stopped();
        }
    }
}

fn delta_block(
    lsn: u64,
    records: &[crate::storage::recovery::delta::Record],
    sealed: bool,
) -> Vec<u8> {
    use crate::storage::recovery::delta::Block;
    use crate::storage::recovery::delta_tests::{packed_as, packed_sectored_at};
    let block = Block {
        shard: crate::net::ownership::Shard::new(3).unwrap(),
        session: (5 << 32) | 2,
        lsn,
    };
    let units = match sealed {
        false => packed_as(block, records),
        true => packed_sectored_at(block, 0, records),
    };
    assert_eq!(units.len(), 1, "the records fit one block");
    units[0].to_vec()
}

#[test]
fn an_invalidation_s_point_holds_the_first_block_that_carries_an_invalidation_s_removal() {
    use crate::storage::recovery::delta::{Cause, Record};
    use crate::storage::recovery::delta_tests::{remove, wide};
    let (first, second) = (wide(0, 40, 1), wide(1, 44, 1));
    let gone = remove(&first, Cause::Invalidate);
    let evicted = remove(&first, Cause::Evict);
    let stated = |entry: &crate::storage::CaptureEntry| super::hold::Removed {
        key: super::super::cell::tools::hex(&entry.key),
        version: entry.version,
    };
    let removed = [stated(&first), stated(&second)];
    assert_ne!(removed[0], removed[1], "two keys");
    let two = [gone.clone(), remove(&second, Cause::Invalidate)];
    let insert = |lsn: u64| Some(delta_block(lsn, &[Record::Insert(second.clone())], false));
    let published = Some(delta_block(0, &[Record::Insert(first.clone())], false));
    let ahead = [
        (8_u64, None),
        (0, None),
        (9, None),
        (40, None),
        (21, published),
        (44, None),
    ];
    let both = [Record::Insert(second.clone()), gone.clone()];
    let rows = [
        (
            "the last fill's insert alone in a block behind no payload write",
            vec![
                (22, insert(1)),
                (23, insert(2)),
                (24, Some(delta_block(3, std::slice::from_ref(&gone), false))),
            ],
            Some((8_usize, 2_u64, 1_usize)),
        ),
        (
            "an earlier fill's insert behind a slow block",
            vec![(22, insert(1)), (23, insert(2))],
            None,
        ),
        (
            "an insert and a removal in one block behind a payload write",
            vec![(22, Some(delta_block(1, &both, false)))],
            Some((6, 1, 1)),
        ),
        (
            "a removal in a block of the sealed form, the first of its log",
            vec![(22, Some(delta_block(0, std::slice::from_ref(&gone), true)))],
            Some((6, 1, 1)),
        ),
        (
            "a removal in a block of the sealed form behind the first of its log",
            vec![(22, Some(delta_block(1, std::slice::from_ref(&gone), true)))],
            Some((6, 1, 1)),
        ),
        (
            "two removals in one block",
            vec![(22, Some(delta_block(1, &two, false)))],
            Some((6, 1, 2)),
        ),
        (
            "an eviction's removal",
            vec![
                (22, insert(1)),
                (23, Some(delta_block(2, &[evicted], false))),
            ],
            None,
        ),
    ];
    let arena = arena_with(4, 10);
    let (mut seen, mut wanted) = (Vec::new(), Vec::new());
    for (name, behind, at) in rows {
        for instant in [Instant::InvalidationWrite, Instant::InvalidationLanded] {
            let order: Vec<_> = ahead.iter().chain(&behind).collect();
            let buffers: Vec<_> = (order.iter().enumerate())
                .map(|(number, (_, block))| {
                    let mut buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
                    match block {
                        Some(block) => buffer.bytes_mut()[..IO_UNIT].copy_from_slice(block),
                        None => buffer.bytes_mut()[..IO_UNIT].fill(number as u8 + 1),
                    }
                    buffer
                })
                .collect();
            let mut case = pointed(instant);
            let mut handed = Vec::new();
            for (number, ((unit, _), buffer)) in order.iter().zip(&buffers).enumerate() {
                let memory = buffer.range(UNIT as u32).unwrap();
                // SAFETY: the simulated device reaches a buffer only on this thread inside driver and control calls, each write has a buffer of its own, and the buffers, declared ahead of the driver, stand until the stop the row proves.
                let _ = unsafe {
                    case.held
                        .submit_write(token(number as u64 + 1), units(*unit, 1), memory)
                };
                handed.extend(case.picked());
            }
            handed.extend(case.picked());
            let lines = case.lines();
            let hold = lines.last().and_then(|line| line.get("held"));
            let named = hold.map(|hold| (hold["start"].as_u64(), hold["kept"].as_bool()));
            let kept = instant == Instant::InvalidationWrite;
            let expected = at.map(|(at, ..)| (Some(order[at].0 * UNIT), Some(kept)));
            let passed = at.map_or(order.len(), |(at, ..)| at) as u64;
            let passed: Vec<u64> = (1..=passed).collect();
            if let Some(trip) = case.trip() {
                assert_eq!(Trip::parse(&trip.line()), Some(trip.clone()), "{name}");
                let (mut bare, mut short) = (trip.clone(), trip);
                bare.removed.clear();
                short.removed[0].key.pop();
                let lines = [bare.line(), short.line()];
                assert_eq!(lines.map(|line| Trip::parse(&line)), [None, None], "{name}");
            }
            let stated = case.trip().map(|trip| trip.removed);
            let removed = at.map(|(.., count)| removed[..count].to_vec());
            let record = std::fs::read(case.scratch.path().join(WRITES)).unwrap();
            let replayed = super::reading::replay(&record).map(|replay| replay.published);
            let published = Ok(at.map(|(_, published, _)| published));
            let parks = (case.parks.get(), u32::from(at.is_some()));
            seen.push((
                name,
                instant.name(),
                named,
                handed,
                parks.0,
                stated,
                replayed,
            ));
            wanted.push((
                name,
                instant.name(),
                expected,
                passed,
                parks.1,
                removed,
                published,
            ));
            case.stopped();
            drop(buffers);
        }
    }
    for (seen, wanted) in seen.iter().zip(&wanted) {
        if seen != wanted {
            eprintln!("row: {seen:?}\nasked: {wanted:?}");
        }
    }
    assert_eq!(seen, wanted);
}

const FIRST_WRITES: &str = "storage::device::spdk::hardware_tests::gated::hold_tests::\
                            a_gated_owner_s_own_records_find_their_start_s_tenure_record_at_their_first_write";

/// The readers take an entry at the name of a gated owner's gated, instant, successor or returned record, or of its
/// record of its last status, as an entered tenure of its start, so the tenure record has to stand at the first write
/// of each. Four owners enter a start through the cell's entry. The first opens cold with an ask laid ahead of it and
/// writes the gated, instant and status records. The open of the second is refused on a disk of other bytes, and it
/// writes the status record too. The third restarts behind a takeover over no carried store and writes its successor
/// record beside the refusal. The fourth is of a volume that another host took over and writes the returned record. An
/// entry that published the tenure record behind the owner's tenure would leave each of the six with none at its first
/// write.
#[test]
fn a_gated_owner_s_own_records_find_their_start_s_tenure_record_at_their_first_write() {
    use super::super::cell::binding::OwnerLock;
    use super::super::cell::commands::{Put, owner_held, put};
    use super::super::cell::exercise::{record_name, start_record};
    use super::super::cell::state;
    use super::commands::Road;
    use super::instants::{Watch, ask, parked, watching};
    use super::owner_tests::KEYS;
    use super::returned::{At, Probe, Return, served_by};
    use super::successor::{Taking, wall_us};
    let started = || {
        // The cell's entry takes the owner lock of the state directory, so the fixture holds another directory's.
        let (mut setup, mut aside) = (owner_setup(), owner_setup());
        std::mem::swap(&mut setup.lock, &mut aside.lock);
        drop(aside);
        let base = super::commands_tests::based(&setup.state);
        let start = start_record(&base, 1, "boot", (1_000_000, None, None), true);
        state::publish(&setup.state, &record_name("start", 1), start.as_bytes()).unwrap();
        (setup, base)
    };
    crate::exact_child::run(FIRST_WRITES, Duration::from_secs(120), || {
        // The names that each owner wrote, each with whether the tenure record stood at its first write.
        let first = std::sync::Mutex::new(Vec::<std::collections::BTreeMap<String, bool>>::new());
        let entering = || first.lock().unwrap().push(Default::default());
        let noting = |dir: &Path, name: &str, bytes: &[u8], form: Put| {
            let tenured = dir.join(record_name("tenure", 1)).is_file();
            let mut first = first.lock().unwrap();
            let own = first.last_mut().unwrap();
            own.entry(name.to_owned()).or_insert(tenured);
            drop(first);
            put(dir, name, bytes, form)
        };
        let arena = shape().arena(TestPlatform::heap(4096));
        let taking = Taking::new(None, Rc::new(wall_us));
        let (mut ended, mut opens) = (None, Vec::new());
        for (successor, damaged) in [(None, false), (None, true), (Some(&taking), false)] {
            let ((mut setup, base), (mut rig, _)) = (started(), rig(&arena));
            if damaged {
                rig.media.borrow_mut().fill(0x5a);
            }
            entering();
            let watch = Watch::of(&setup.state, &base, (1, KEYS), None, parked()).unwrap();
            let watching = watching(watch);
            assert_eq!(ask(&setup.state, &base, 1), Ok(1));
            owner_held(&base, 1, None, |lock| {
                setup.lock = lock.0;
                let run = Run {
                    publish: &noting,
                    successor,
                    ..Run::of(1)
                };
                let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
                opens.push(tenured.open);
                ended = Some(tenured);
                false
            });
            drop(watching);
        }
        let (mut setup, base) = started();
        entering();
        let unread = || At {
            boot_us: None,
            wall_us: None,
        };
        let probe = Probe {
            byte: shape().bytes,
            peer: None,
            patience_us: 1,
            clock: Rc::new(unread),
        };
        let tenure = |road: &mut Return, lock: OwnerLock| {
            setup.lock = lock.0;
            drop(road.deposed(Doubled::new(), (&arena, 1), &setup.lock));
            road.served(ended.as_ref().unwrap(), (true, true), None);
            (true, None)
        };
        let mut put =
            |dir: &Path, name: &str, bytes: &[u8], form: Put| noting(dir, name, bytes, form);
        served_by(&base, (1, None), probe, tenure, &mut put);
        assert_eq!(opens, [Opened::Cold, Opened::Refused, Opened::Refused]);
        let first = first.into_inner().unwrap();
        let stood = [
            (0, "gated"),
            (0, "instant"),
            (0, "status"),
            (1, "status"),
            (2, "successor"),
            (3, "returned"),
        ]
        .map(|(owner, kind)| first[owner].get(&record_name(kind, 1)).copied());
        assert_eq!(stood, [Some(true); 6], "{first:?}");
    });
}

/// What a case's printer was handed, with what stood in the act of the write: the trip record as a
/// reader takes it, and the count of the park's calls.
struct Said {
    bytes: Vec<u8>,
    taken: Result<Option<Trip>, String>,
    parks: u32,
}

/// A [`Holding`] armed as [`holding`] arms it, or as a point's where `point`, whose hold hands its
/// owner's line to the printer that `print` makes of the case's directory and of the count of the
/// park's calls. The hold's turn ticks the device.
fn printing(
    instant: Instant,
    point: bool,
    print: impl FnOnce(&Path, &Rc<Cell<u32>>) -> Printer,
) -> Holding {
    let scratch = Scratch::new();
    let begun = Header {
        instant,
        ..header()
    };
    let mut writes = Writes::begin(scratch.path(), &begun).unwrap();
    if point {
        writes.pointed();
    }
    let (disk, control) = attached(config_for(29));
    let parks = Rc::new(Cell::new(0_u32));
    let (parked, device) = (Rc::clone(&parks), control.clone());
    let park = Box::new(move || parked.set(parked.get() + 1));
    let hold = writes.arm(&LAYOUT, park).expect("a record's hold");
    hold.turn = Box::new(move || device.tick(64));
    hold.print = print(scratch.path(), &parks);
    assert!(writes.regioned(), "the line of the hold's regions");
    let writes = Rc::new(RefCell::new(writes));
    let held = HoldAt::new(disk, Rc::clone(&writes));
    Holding {
        scratch,
        writes,
        held,
        control,
        parks,
    }
}

/// A [`Holding`] whose printer keeps each line it is handed ([`Said`]): a state's hold, or a point's
/// where `point`.
fn saying_as(instant: Instant, point: bool) -> (Holding, Rc<RefCell<Vec<Said>>>) {
    let said: Rc<RefCell<Vec<Said>>> = Rc::default();
    let heard = Rc::clone(&said);
    let case = printing(instant, point, move |dir, parks| {
        let (dir, parks) = (dir.to_path_buf(), Rc::clone(parks));
        Box::new(move |line| {
            heard.borrow_mut().push(Said {
                bytes: line.to_vec(),
                taken: Trip::standing(&dir),
                parks: parks.get(),
            });
            Ok(())
        })
    });
    (case, said)
}

/// [`saying_as`] for a state's hold.
fn saying(instant: Instant) -> (Holding, Rc<RefCell<Vec<Said>>>) {
    saying_as(instant, false)
}

/// The five members that the line `text` states behind [`HOLDS`], where `text` is that one line: a
/// line feed, the word, one JSON object of exactly those members and the line's end, with no line
/// feed between.
fn said_of(text: &[u8]) -> Option<(String, u64, u64, String, String)> {
    let text = std::str::from_utf8(text).ok()?;
    let line = text.strip_prefix('\n')?.strip_suffix('\n')?;
    let stated = line.strip_prefix(HOLDS)?.strip_prefix(' ')?;
    let value: Value = serde_json::from_str(stated).ok()?;
    let whole = !line.contains('\n') && value.as_object()?.len() == 5;
    whole.then_some(())?;
    Some((
        value["run"].as_str()?.to_owned(),
        value["cycle"].as_u64()?,
        value["ordinal"].as_u64()?,
        value["started"].as_str()?.to_owned(),
        value["instant"].as_str()?.to_owned(),
    ))
}

/// The five members a line of the cases' own tenure states under `instant`, by the cases' header.
fn said_under(instant: Instant) -> (String, u64, u64, String, String) {
    (
        super::super::cell::sim::RUN.to_owned(),
        super::super::cell::sim::CYCLE,
        1,
        sha256_of(b"the record of the start 1"),
        instant.name().to_owned(),
    )
}

/// THE-LINE at the hold. The owner says that its hold stands in one line, once, behind a publish that
/// is confirmed and ahead of the park. Over the steps of the standing case of the publish's order:
/// where each step passes, the printer is handed one line, and in the act of that write a reader
/// takes the trip record, so no mark stands, and the park has not been called; the line states the
/// run, the cycle, the start, the start record's digest and the state of the cases' tenure. Where the
/// mark is not proven durable, where a step of the trip record's own publish fails, where the entry
/// is stranded behind a failed publish, and where another writer's entry stands at the mark's name at
/// the removal, the printer is handed nothing and no park is called. Where a step of the mark's
/// removal fails behind the mark's leaving its name, the owner parks as it did and says no line: its
/// publish is not confirmed. A hold's line that does not append leaves no line of the owner either.
///
/// The wrong forms this turns away: a line ahead of the publish, which the look in the act of the
/// write finds with no record; a line behind a publish that failed; and a line behind a removal of
/// the mark that did not return.
#[test]
fn the_owner_says_its_hold_in_one_line_only_behind_a_confirmed_publish_and_ahead_of_the_park() {
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Row {
        Whole,
        Step(usize),
        Stranded,
        Replaced,
        Unappended,
    }
    let arena = arena();
    let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let memory = buffer.range(UNIT as u32).unwrap();
    let eio = Scripted::Errno(libc::EIO);
    let (sync, unlink) = (RecordStep::DirectorySync, RecordStep::Unlink);
    let steps = [
        sync,
        RecordStep::FileSync,
        RecordStep::Rename,
        sync,
        unlink,
        sync,
    ];
    let rows = [Row::Whole]
        .into_iter()
        .chain((0..steps.len()).map(Row::Step))
        .chain([Row::Stranded, Row::Replaced, Row::Unappended]);
    for row in rows {
        let held = Instant::ActivationWrite;
        let (mut case, said) = saying(held);
        let dir = case.scratch.path().to_path_buf();
        let (trip, mark) = (dir.join(TRIP), dir.join(PENDING));
        let outcomes = match row {
            Row::Step(at) => {
                let ahead = steps[..at].iter().filter(|step| **step == steps[at]);
                let passes = ahead.map(|step| (*step, Scripted::Pass));
                passes.chain([(steps[at], eio)]).collect()
            }
            // The publish fails at its directory's sync, and the removal of the entry at its unlink.
            Row::Stranded => vec![(sync, Scripted::Pass), (sync, eio), (unlink, eio)],
            Row::Whole | Row::Replaced | Row::Unappended => Vec::new(),
        };
        let replaced = Cell::new(row != Row::Replaced);
        SCRIPT.set(Some(Script {
            outcomes,
            reached: Vec::new(),
            observe: Box::new(move |step| {
                // Behind the trip record's own publish another writer's file takes the mark's name.
                if step == sync && trip.exists() && !replaced.replace(true) {
                    std::fs::remove_file(&mark).unwrap();
                    std::fs::write(&mark, b"another writer's\n").unwrap();
                }
            }),
        }));
        if row == Row::Unappended {
            std::fs::rename(dir.join(WRITES), dir.join("moved")).unwrap();
        }
        // SAFETY: the simulated device reaches the buffer only on this thread inside driver and control calls, and the buffer, declared ahead of the driver, stands until the stop the row proves.
        let kept = unsafe { case.held.submit_write(token(1), units(8, 1), memory) };
        let reached = SCRIPT.take().expect("the script this case set").reached;
        assert!(kept.is_err(), "{row:?}: the write is kept");
        let said = said.borrow();
        let parked = match row {
            Row::Whole => true,
            // A step of the mark's removal fails behind the mark's leaving its name.
            Row::Step(at) => at > 3,
            Row::Stranded | Row::Replaced | Row::Unappended => false,
        };
        let stood = (true, parked, u32::from(parked));
        assert_eq!(case.stands(), stood, "{row:?}: premise: {reached:?}");
        if row != Row::Whole {
            assert!(
                said.is_empty(),
                "{row:?}: no line of the owner: {reached:?}"
            );
            case.stopped();
            continue;
        }
        assert_eq!(said.len(), 1, "one line, once");
        let line = &said[0];
        assert_eq!(said_of(&line.bytes), Some(said_under(held)), "the line");
        // The line's members are the record's own. Each name the line states is one that the trip
        // record, read from its name, states, with the record's value; the record's other members
        // are the ones that state the held write and the record's form, by name, so a member that
        // the record gains is weighed against the line here.
        let record = std::fs::read_to_string(dir.join(TRIP)).unwrap();
        let record: Value = serde_json::from_str(record.trim_end()).unwrap();
        let text = std::str::from_utf8(&line.bytes).unwrap();
        let stated: Value = serde_json::from_str(&text[HOLDS.len() + 2..]).unwrap();
        let (record, stated) = (record.as_object().unwrap(), stated.as_object().unwrap());
        for (name, value) in stated {
            assert_eq!(record.get(name), Some(value), "{name}: the record's member");
        }
        let mut beside: Vec<&str> = (record.keys())
            .filter(|name| !stated.contains_key(*name))
            .map(String::as_str)
            .collect();
        beside.sort_unstable();
        let write = [
            "authority",
            "coverage",
            "form",
            "kept",
            "len",
            "new",
            "old",
            "prefixes",
            "record",
            "start",
        ];
        assert_eq!(beside, write, "the members the line leaves to the record");
        let taken = line.taken.as_ref().map(|trip| trip.is_some());
        assert_eq!(
            (taken, line.parks),
            (Ok(true), 0),
            "in the act of the write: a confirmed record and no park yet"
        );
        assert_eq!(pending(&dir), Ok(false), "no mark behind the line");
        case.stopped();
    }
}

/// THE-LINE leaves only the owner whose own hold of a state stands. An arming that ended says no
/// line: a read at the hold that the driver refuses, and a landed write whose completion states no
/// whole transfer, each leave their `unheld` line, no trip record, no park and no line of the owner.
/// The twin of each row, with no fault, holds and says its one line. A point's hold stands, parks and
/// says no line, for a kept and for a landed point and for a point that is no state of the nine: the
/// relay of a crash exercise's fill says that instant.
///
/// The wrong forms this turns away: a line for an arming that ended, and a line of the owner beside
/// the crash relay's own.
#[test]
fn an_arming_that_ended_and_a_point_s_hold_say_no_line() {
    let failed = DeviceStatus::Kernel(-5);
    let full = SubmitRefusal {
        reason: RefusalReason::QueueFull,
        code: Some(7),
    };
    let arena = arena_with(4, 10);
    let buffers: Vec<_> = (0..10_u8)
        .map(|number| {
            let mut buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
            buffer.bytes_mut()[..IO_UNIT].fill(number + 1);
            buffer
        })
        .collect();
    let memory = |at: usize| buffers[at].range(UNIT as u32).unwrap();
    for (instant, ended) in [
        (Instant::ActivationWrite, true),
        (Instant::ActivationWrite, false),
        (Instant::SegmentLanded, true),
        (Instant::SegmentLanded, false),
    ] {
        let row = format!("{}, its arming ended: {ended}", instant.name());
        let (mut case, said) = saying(instant);
        let unit = if instant.keeps() { 8 } else { 40 };
        if ended && instant.keeps() {
            case.control.refuse_next(full);
        }
        // SAFETY: the simulated device reaches a buffer only on this thread inside driver and control calls, each write has a buffer of its own, and the buffers, declared ahead of the driver, stand until the stop the row proves.
        let _ = unsafe { case.held.submit_write(token(1), units(unit, 1), memory(0)) };
        if ended && !instant.keeps() {
            case.control.fault(token(1), Fault::Status(failed));
        }
        let _ = case.completions();
        let lines = case.lines();
        let (unheld, held) = (stated(&lines, "unheld"), stated(&lines, "held"));
        let stands = (case.trip().is_some(), case.stands().2);
        match ended {
            true => {
                assert_eq!((unheld.len(), held.len()), (1, 0), "{row}: {lines:?}");
                assert_eq!(stands, (false, 0), "{row}");
                assert!(said.borrow().is_empty(), "{row}: no line of the owner");
            }
            false => {
                assert_eq!((unheld.len(), held.len()), (0, 1), "{row}: {lines:?}");
                assert_eq!(stands, (true, 1), "{row}");
                let said = said.borrow();
                let lines: Vec<_> = said.iter().map(|line| said_of(&line.bytes)).collect();
                assert_eq!(lines, [Some(said_under(instant))], "{row}: one line");
            }
        }
        case.stopped();
    }
    // The writes of the standing case of the points, in its order, and the write each point holds.
    let order = [8_u64, 0, 9, 40, 21, 13, 44, 36, 22, 23];
    for (instant, at) in [
        (Instant::SegmentWrite, 6),
        (Instant::HeaderLanded, 7),
        (Instant::SuffixLanded, 8),
        (Instant::CheckpointWrite, 5),
    ] {
        let name = instant.name();
        let (mut case, said) = saying_as(instant, true);
        for (number, unit) in order.iter().enumerate() {
            // SAFETY: as above.
            let _ = unsafe {
                let token = token(number as u64 + 1);
                case.held
                    .submit_write(token, units(*unit, 1), memory(number))
            };
            let _ = case.picked();
        }
        let _ = case.picked();
        let held = case.trip().map(|trip| trip.start);
        assert_eq!(held, Some(order[at] * UNIT), "{name}: premise: the hold");
        assert_eq!(case.stands(), (true, true, 1), "{name}: premise: the park");
        assert!(
            said.borrow().is_empty(),
            "{name}: a point's hold says no line"
        );
        case.stopped();
    }
}

/// THE-LINE states the trip record's own values. For a trip record of each of two launches of one
/// unit name, the same run, cycle and start behind a wipe, whose start records differ, the line
/// states the five members by which the record names its tenure, each with the value the record's
/// own line states under that name, and nothing else: the two lines differ in `started` alone, so a
/// reader of a journal that holds both tells the earlier launch's line from the later one's. The text
/// holds two line feeds, its first byte and its last, so no part of it that a cut write left ends a
/// line. The state is the record's: a record of another state than the one the process's word of the
/// instant names gives its own state's name.
///
/// The wrong form this turns away: a line whose state, or another member, comes from elsewhere than
/// the trip record, such as the word the arming read.
#[test]
fn the_line_states_the_trip_record_s_own_values_and_no_word_of_the_arming() {
    let digest = sha256_of(&[0x5a; IO_UNIT]);
    let launched = |record: &[u8], instant: Instant| {
        let kept = instant.keeps();
        Trip {
            of: Header {
                started: sha256_of(record),
                instant,
                ..header()
            },
            kept,
            start: 40 * UNIT,
            len: UNIT as u32,
            old: vec![digest.clone()],
            new: vec![digest.clone()],
            prefixes: match kept {
                true => Vec::new(),
                false => Trip::prefixes(&[0x5a; IO_UNIT]),
            },
            removed: Vec::new(),
        }
    };
    let members = ["run", "cycle", "ordinal", "started", "instant"];
    let stated = |trip: &Trip| -> Vec<Value> {
        let record: Value = serde_json::from_str(trip.line().trim_end()).unwrap();
        members.map(|member| record[member].clone()).to_vec()
    };
    let said = |trip: &Trip| -> Vec<Value> {
        let text = trip.said();
        assert_eq!(text.matches('\n').count(), 2, "{text:?}");
        assert!(
            text.starts_with("\nHOLDS {") && text.ends_with("}\n"),
            "{text:?}"
        );
        let value: Value = serde_json::from_str(&text[HOLDS.len() + 2..]).unwrap();
        assert_eq!(value.as_object().unwrap().len(), members.len(), "{text:?}");
        members.map(|member| value[member].clone()).to_vec()
    };
    for instant in Instant::ALL {
        let name = instant.name();
        let earlier = launched(b"the record of the start 1, ahead of the wipe", instant);
        let later = launched(b"the record of the start 1, behind the wipe", instant);
        let (first, second) = (said(&earlier), said(&later));
        assert_eq!(first, stated(&earlier), "{name}: the earlier launch");
        assert_eq!(second, stated(&later), "{name}: the later launch");
        assert_eq!(second[4], json!(name), "{name}: the record's state");
        let differing: Vec<_> = (0..members.len())
            .filter(|at| first[*at] != second[*at])
            .map(|at| members[at])
            .collect();
        assert_eq!(differing, ["started"], "{name}");
    }
}

/// A writer that takes `room` bytes and then refuses every write.
struct Cut {
    taken: Vec<u8>,
    room: usize,
    writes: u32,
}

impl io::Write for Cut {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.writes += 1;
        let part = bytes.len().min(self.room);
        if part == 0 {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        self.taken.extend_from_slice(&bytes[..part]);
        self.room -= part;
        Ok(part)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A line that is cut short is not there to be read as whole, and its owner parks all the same. The
/// hold's printer hands the line, by the owner's own one write ([`written_once`]), to a writer that
/// takes a part of it: no byte, the line feed ahead of the word, a part of the object, and all but the
/// line's end. The writer is asked once: behind a short count no second write follows, so the bytes
/// of a line that left stand together and no rest follows a part. What the writer
/// took ends no line, since the text's only line feed behind its first byte is its last, so a reader
/// that takes a line with its end takes none. The hold stands in each row: the trip record is
/// confirmed, the record is latched and the park is called once. The twin, a writer with room for the
/// whole text, takes the line with its end.
///
/// The wrong forms this turns away: an owner that does not park, or that withdraws its hold, where its
/// line does not leave whole, and a line whose rest is sent behind a part, with room between the two
/// for another writer's bytes.
#[test]
fn a_line_that_is_cut_short_has_no_line_s_end_and_its_owner_parks() {
    let held = Instant::ActivationWrite;
    let arena = arena();
    let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let memory = buffer.range(UNIT as u32).unwrap();
    let whole = Trip {
        of: Header {
            instant: held,
            ..header()
        },
        kept: true,
        start: 8 * UNIT,
        len: UNIT as u32,
        old: Vec::new(),
        new: Vec::new(),
        prefixes: Vec::new(),
        removed: Vec::new(),
    }
    .said()
    .len();
    for room in [0, 1, 40, whole - 1, whole] {
        let taken: Rc<RefCell<(Vec<u8>, u32)>> = Rc::default();
        let kept = Rc::clone(&taken);
        let mut case = printing(held, false, move |_, _| {
            Box::new(move |line| {
                let mut out = Cut {
                    taken: Vec::new(),
                    room,
                    writes: 0,
                };
                let wrote = written_once(&mut out, line);
                *kept.borrow_mut() = (out.taken, out.writes);
                wrote
            })
        });
        // SAFETY: the simulated device reaches the buffer only on this thread inside driver and control calls, and the buffer, declared ahead of the driver, stands until the stop the row proves.
        let kept = unsafe { case.held.submit_write(token(1), units(8, 1), memory) };
        assert!(kept.is_err(), "a room of {room}: the write is kept");
        assert_eq!(case.stands(), (true, true, 1), "a room of {room}: the hold");
        assert!(case.trip().is_some(), "a room of {room}: the trip record");
        let (taken, writes) = &*taken.borrow();
        assert_eq!(
            (taken.len(), *writes),
            (room, 1),
            "a room of {room}: one write"
        );
        let ended = taken.len() > 1 && taken.ends_with(b"\n");
        assert_eq!(ended, room == whole, "a room of {room}: a line's end");
        let line = (room == whole).then(|| said_under(held));
        assert_eq!(said_of(taken), line, "a room of {room}");
        case.stopped();
    }
}

/// `topped_up` fills the pipe of the write end `out` until a write of one byte would wait, through an
/// open of its own that does not block, and returns the count of the bytes it added.
fn topped_up(out: &std::io::PipeWriter) -> usize {
    use std::io::Write;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    let again = format!("/proc/self/fd/{}", out.as_raw_fd());
    let mut filling = std::fs::OpenOptions::new();
    let mut filling = (filling.write(true).custom_flags(libc::O_NONBLOCK))
        .open(again)
        .unwrap();
    let mut wrote = 0;
    for block in [&[0_u8; 4096][..], &[0_u8]] {
        loop {
            match filling.write(block) {
                Ok(some) => wrote += some,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(error) => panic!("the pipe's filling: {:?}", error.kind()),
            }
        }
    }
    wrote
}

/// An owner whose standard output does not take its line parks all the same and keeps its hold. The
/// child runs the real hold with the printer an arming gives, the owner's own, over its own
/// descriptor 1, which each row sets: a pipe with room, a full pipe whose reader stays open, a pipe
/// whose reader is gone, a device with no room and a closed descriptor. In each row the write is
/// kept, the trip record stands confirmed, the record is latched and the park is called once. The
/// pipe with room holds the whole line once and no other byte. The full pipe holds, once it is
/// drained behind the park, the bytes that filled it and no byte of the line: the owner made no
/// second try and waited on no reader. Beside another writer of descriptor 1, a thread that writes
/// bytes with no line feed while the owner reaches its hold, the line begins at its own line feed
/// inside that writer's bytes and stands together to its end: it left in one write, and a reader
/// takes it whole.
///
/// The wrong forms this turns away: an owner that waits on its standard output in the place of its
/// park, one that ends or withdraws its record where the write fails, a line that leaves later, and a
/// line that a reader cannot tell from the text it began in.
#[test]
fn an_owner_whose_standard_output_takes_no_byte_parks_all_the_same_and_keeps_its_hold() {
    use std::io::Read;
    use std::os::fd::{AsFd, AsRawFd};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Row {
        Room,
        Full,
        Gone,
        NoSpace,
        Closed,
    }
    let id = concat!(
        "storage::device::spdk::hardware_tests::gated::hold_tests::",
        "an_owner_whose_standard_output_takes_no_byte_parks_all_the_same_and_keeps_its_hold",
    );
    crate::exact_child::run(id, Duration::from_secs(120), || {
        let held = Instant::ActivationWrite;
        let arena = arena();
        let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
        let memory = buffer.range(UNIT as u32).unwrap();
        let first = std::io::stdout().as_fd().try_clone_to_owned().unwrap();
        for row in [Row::Room, Row::Full, Row::Gone, Row::NoSpace, Row::Closed] {
            let mut case = holding(held);
            let (pipe, out) = std::io::pipe().unwrap();
            let filled = match row {
                Row::Full => topped_up(&out),
                _ => 0,
            };
            let mut pipe = (row != Row::Gone).then_some(pipe);
            let full = std::fs::OpenOptions::new().write(true).open("/dev/full");
            let full = full.unwrap();
            let set = match row {
                Row::Room | Row::Full | Row::Gone => out.as_raw_fd(),
                Row::NoSpace | Row::Closed => full.as_raw_fd(),
            };
            // SAFETY: Both descriptors are open across the call, and `dup2` changes the descriptor
            // table alone. The child runs this one case, so no other thread writes descriptor 1.
            assert_eq!(unsafe { libc::dup2(set, 1) }, 1, "{row:?}");
            if row == Row::Closed {
                // SAFETY: Descriptor 1 is this case's own, and no other thread of the child uses it.
                assert_eq!(unsafe { libc::close(1) }, 0, "{row:?}");
            }
            drop((out, full));
            // SAFETY: the simulated device reaches the buffer only on this thread inside driver and control calls, and the buffer, declared ahead of the driver, stands until the stop the row proves.
            let kept = unsafe { case.held.submit_write(token(1), units(8, 1), memory) };
            // SAFETY: As above; descriptor 1 names the case's first standard output again.
            assert_eq!(unsafe { libc::dup2(first.as_raw_fd(), 1) }, 1, "{row:?}");
            assert!(kept.is_err(), "{row:?}: the write is kept");
            assert_eq!(case.stands(), (true, true, 1), "{row:?}: the hold");
            assert!(case.trip().is_some(), "{row:?}: the trip record");
            // Descriptor 1 was the pipe's last write end, so the read ends at what the pipe holds.
            let mut left = Vec::new();
            if let Some(pipe) = pipe.as_mut() {
                pipe.read_to_end(&mut left).unwrap();
            }
            match row {
                Row::Room => assert_eq!(said_of(&left), Some(said_under(held)), "{row:?}"),
                Row::Full => {
                    let untouched = left.len() == filled && left.iter().all(|byte| *byte == 0);
                    assert!(untouched, "{row:?}: {} bytes of {filled}", left.len());
                }
                Row::Gone | Row::NoSpace | Row::Closed => assert!(left.is_empty(), "{row:?}"),
            }
            case.stopped();
        }
        // Another writer of descriptor 1: a thread that writes bytes with no line feed, a small
        // write at a time, while the owner reaches its hold. Its bytes stay below a pipe's least
        // room, so the poll finds the descriptor ready.
        let mut case = holding(held);
        let (mut pipe, out) = std::io::pipe().unwrap();
        // SAFETY: As above.
        assert_eq!(unsafe { libc::dup2(out.as_raw_fd(), 1) }, 1, "beside");
        drop(out);
        let (ended, wrote) = (AtomicBool::new(false), AtomicUsize::new(0));
        let kept = std::thread::scope(|threads| {
            threads.spawn(|| {
                let noise = [b'x'; 64];
                while !ended.load(Ordering::Acquire) && wrote.load(Ordering::Acquire) < 16 << 10 {
                    // SAFETY: `noise` is readable for its length through the call.
                    let took = unsafe { libc::write(1, noise.as_ptr().cast(), noise.len()) };
                    assert_eq!(took, noise.len() as isize, "the other writer's write");
                    wrote.fetch_add(noise.len(), Ordering::AcqRel);
                    std::thread::sleep(Duration::from_micros(200));
                }
            });
            while wrote.load(Ordering::Acquire) == 0 {
                std::thread::yield_now();
            }
            // SAFETY: as in the rows above.
            let kept = unsafe { case.held.submit_write(token(1), units(8, 1), memory) };
            ended.store(true, Ordering::Release);
            kept
        });
        // SAFETY: As above; descriptor 1 names the case's first standard output again.
        assert_eq!(unsafe { libc::dup2(first.as_raw_fd(), 1) }, 1, "beside");
        assert!(kept.is_err(), "beside: the write is kept");
        assert_eq!(case.stands(), (true, true, 1), "beside: the hold");
        let mut left = Vec::new();
        pipe.read_to_end(&mut left).unwrap();
        let feeds: Vec<usize> = (0..left.len()).filter(|at| left[*at] == b'\n').collect();
        let [from, to] = feeds[..] else {
            panic!("beside: the line's two line feeds and no other: {feeds:?}");
        };
        assert!(
            from > 0,
            "beside: the line begins inside the other writer's bytes"
        );
        let line = said_of(&left[from..=to]);
        assert_eq!(
            line,
            Some(said_under(held)),
            "beside: the line stands together"
        );
        let other = left[..from].iter().chain(&left[to + 1..]);
        assert!(
            other.clone().all(|byte| *byte == b'x'),
            "beside: the other bytes"
        );
        assert_eq!(other.count(), wrote.load(Ordering::Acquire), "beside");
        case.stopped();
    });
}

/// A [`Holding`] whose record a state armed behind a publication ([`Writes::behind`]), with the lines
/// that its hold handed to the owner's printer. The hold's turn ticks the device.
fn waiting(instant: Instant) -> (Holding, Rc<RefCell<Vec<String>>>) {
    let scratch = Scratch::new();
    let begun = Header {
        instant,
        ..header()
    };
    let mut writes = Writes::begin(scratch.path(), &begun).unwrap();
    writes.behind();
    let (disk, control) = attached(config_for(29));
    let parks = Rc::new(Cell::new(0_u32));
    let (parked, device) = (Rc::clone(&parks), control.clone());
    let park = Box::new(move || parked.set(parked.get() + 1));
    let said = Rc::new(RefCell::new(Vec::new()));
    let lines = Rc::clone(&said);
    let hold = writes.arm(&LAYOUT, park).expect("a record's hold");
    hold.turn = Box::new(move || device.tick(64));
    hold.print = Box::new(move |line| {
        (lines.borrow_mut()).push(String::from_utf8(line.to_vec()).unwrap());
        Ok(())
    });
    assert!(writes.regioned(), "the line of the hold's regions");
    let writes = Rc::new(RefCell::new(writes));
    let held = HoldAt::new(disk, Rc::clone(&writes));
    let case = Holding {
        scratch,
        writes,
        held,
        control,
        parks,
    };
    (case, said)
}

/// The hold of a state behind a publication is the point's hold. The tenure's writes come in one order:
/// the activation record, a root slot, a checkpoint unit, a fill of two payload writes whose second
/// starts below its first, that fill's suffix block, and a second fill with its block. A record that a
/// state armed alone holds the first write its state names, inside the first fill: nothing was
/// acknowledged ahead of it. A record that the state armed behind a publication lets that whole fill
/// pass, takes the first fill's block, once its whole completion was handed on, as the publication,
/// and holds the first write its state names behind it, inside the second fill. Its `armed` line
/// states `behind` as a point's does and `by` beside it, its replay counts the one publication by the
/// function that judges a point's, and its owner says its hold in the one line of a state's hold. With
/// no block behind the first fill, and with a block whose completion is no whole transfer, there is no
/// publication: every write passes on and nothing is held. The wrong form this turns away is an arming
/// that gives the state's hold no wait under the word: it would hold the first fill's write again.
#[test]
fn under_the_word_behind_the_hold_takes_its_state_s_first_write_behind_the_first_publication() {
    let order = [8_u64, 0, 9, 44, 40, 21, 48, 46, 22];
    // Each state with the write a hold of the state alone takes, and the write its hold takes behind the
    // publication, by their places in the order.
    let rows = [
        (Instant::SegmentWrite, 3, 6),
        (Instant::SegmentLanded, 3, 6),
        (Instant::HeaderWrite, 4, 7),
        (Instant::HeaderLanded, 4, 7),
        (Instant::SuffixWrite, 5, 8),
        (Instant::SuffixLanded, 5, 8),
    ];
    let arena = arena_with(4, order.len() as u32);
    let buffers: Vec<_> = (0..order.len())
        .map(|number| {
            let mut buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
            buffer.bytes_mut()[..IO_UNIT].fill(number as u8 + 1);
            buffer
        })
        .collect();
    // Submits the writes of `order` up to `count` through `case`, failing the completion of the write at
    // `failing`, and returns the place of the held write and the tokens handed on.
    let run = |case: &mut Holding, count: usize, failing: Option<usize>| {
        let mut handed = Vec::new();
        for (number, (unit, buffer)) in order.iter().zip(&buffers).enumerate().take(count) {
            let memory = buffer.range(UNIT as u32).unwrap();
            // SAFETY: the simulated device reaches a buffer only on this thread inside driver and control calls, each write has a buffer of its own, and the buffers, declared ahead of the driver, stand until the stop the row proves.
            let _ = unsafe {
                case.held
                    .submit_write(token(number as u64 + 1), units(*unit, 1), memory)
            };
            if failing == Some(number) {
                let status = DeviceStatus::Kernel(-5);
                (case.control).fault(token(number as u64 + 1), Fault::Status(status));
            }
            handed.extend(case.picked());
        }
        handed.extend(case.picked());
        let lines = case.lines();
        let hold = lines.last().and_then(|line| line.get("held"));
        let start = hold.and_then(|hold| hold["start"].as_u64());
        let place = start.and_then(|start| order.iter().position(|unit| unit * UNIT == start));
        (place, handed)
    };
    for (instant, first, behind) in rows {
        let name = instant.name();
        let mut alone = holding(instant);
        let (place, _) = run(&mut alone, order.len(), None);
        assert_eq!(place, Some(first), "{name}: armed by the state alone");
        alone.stopped();
        let (mut case, said) = waiting(instant);
        let (place, handed) = run(&mut case, order.len(), None);
        assert_eq!(place, Some(behind), "{name}: behind the publication");
        let ahead: Vec<u64> = (1..=behind as u64).collect();
        assert_eq!(handed, ahead, "{name}: the writes ahead of the held one");
        assert_eq!(case.parks.get(), 1, "{name}");
        let lines = case.lines();
        let armed = lines[0]["armed"].as_object().expect("the arming's line");
        let stated = (armed.len(), &armed["behind"], &armed["by"]);
        let expected = (5, &json!("publication"), &json!("instant"));
        assert_eq!(stated, expected, "{name}: {armed:?}");
        let record = std::fs::read(case.scratch.path().join(WRITES)).unwrap();
        let replayed = super::reading::replay(&record).unwrap();
        let judged = (replayed.published, replayed.form);
        let one = (Some(1), Some(super::hold::Form::Behind));
        assert_eq!(judged, one, "{name}: the replay");
        let trip = case.trip().expect("the hold's trip record");
        assert_eq!(*said.borrow(), [trip.said()], "{name}: the owner's line");
        case.stopped();
        // No block behind the first fill: no publication, and no write is held.
        let (mut case, said) = waiting(instant);
        let unblocked = [8_u64, 0, 9, 44, 40];
        assert_eq!(order[..unblocked.len()], unblocked);
        let (place, handed) = run(&mut case, unblocked.len(), None);
        assert_eq!((place, handed.len()), (None, 5), "{name}: no block");
        assert_eq!((case.parks.get(), said.borrow().len()), (0, 0), "{name}");
        case.stopped();
        // A block whose completion states no whole transfer is no publication.
        let (mut case, said) = waiting(instant);
        let (place, handed) = run(&mut case, order.len(), Some(5));
        assert_eq!(place, None, "{name}: a block that failed: {handed:?}");
        assert_eq!((case.parks.get(), said.borrow().len()), (0, 0), "{name}");
        assert!(case.trip().is_none(), "{name}: no trip record");
        case.stopped();
    }
}
