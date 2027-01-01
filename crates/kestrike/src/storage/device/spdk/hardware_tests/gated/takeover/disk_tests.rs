use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::panic::{AssertUnwindSafe, resume_unwind};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

use super::super::super::super::disk_tests::Kind;
use super::super::super::super::pairs_tests::{driver as scripted_pairs, limits_of, submit_at};
use super::super::super::cell::cap::Capped;
use super::super::super::cell::commands::own_euid;
use super::super::super::cell::exercise::{Exercise, opening, record_name};
use super::super::super::cell::measure::{Stopped, clock_us};
use super::super::super::cell::owner::{FORM, Opened};
use super::super::super::cell::sim::{CYCLE, RUN, Sim};
use super::super::super::cell::state;
use super::super::super::cell::tools::sha256_of;
use super::super::commands_tests::based;
use super::super::crash::Timing;
use super::super::crash_tests::{Cycle, Device, fill, tagged, tenure_over, untouched};
use super::super::hold::Arming;
use super::super::instants::{DEFAULT_PACE_MS, DEFAULT_ROUNDS, Given, line};
use super::super::instants_tests::captured_undeferred;
use super::super::owner_tests::{Doubled, Run, rig, shape};
use super::super::reading_tests::By;
use super::block::{Block, Start, Tag};
use super::commands::pending;
use super::desk::{Armed, Shared, TURNS, laid};
use super::disk::{Kept, Recorder};
use super::form::{EXTENTS, Form, UNIT};
use super::form_tests::{accepted, enters};
use super::records::{ASK, Act, Ask, Of};
use super::worker::{AHEAD, Piece};
use crate::bind::authority_tests::{Setup, owner_setup};
use crate::bind::record_step::{RecordStep, Scripted, scripted_run};
use crate::failover::bounds::Bounds;
use crate::failover::evidence::{Pair, Registrant, Report, ReservationType};
use crate::failover::identity::Exhid;
use crate::failover::poll_tests::volume;
use crate::failover::records::{Host, VolumeRecord, VolumeState, attachment_key};
use crate::storage::device::loss_pairing::{Subject, reports};
use crate::storage::device::sim::{SimControl, SimDisk};
use crate::storage::device::table::Operation;
use crate::storage::gate_fixture;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::volume_fixture::{attached, config_for};
use crate::storage::{
    BufferArena, CommandToken, Completion, CompletionSink, DeviceGeometry, DeviceRange,
    DeviceStatus, Disk, DmaRange, EndedPreempt, Fenced, LossLatch, LossWord, PoolKind,
    QuiesceStatus, RefusalReason, ReservationCommand, SubmitRefusal,
};

/// The first named extent under the fixture's 64 MiB, by hand: 67,108,864 less four units.
pub(super) const FIRST: u64 = 67_092_480;
pub(super) const SESSION: u64 = (1 << 32) | 2;
pub(super) const CONFLICT: DeviceStatus = DeviceStatus::Nvme(0x83 << 1);
pub(super) const LANDED: DeviceStatus = DeviceStatus::Nvme(0);

/// A driver that notes each command it takes and hands out the completions a case puts in `ready`. A write stands on
/// `medium` from its submit, and a read takes what stands there.
#[derive(Default)]
pub(super) struct Bare {
    pub(super) taken: Vec<(CommandToken, &'static str, u64, u32, usize)>,
    ready: VecDeque<Completion>,
    /// The content of each write it took, by its token.
    bytes: Vec<(CommandToken, Vec<u8>)>,
    pub(super) medium: BTreeMap<u64, Vec<u8>>,
    pub(super) takes: Option<usize>,
    pub(super) unwinds: bool,
    pub(super) loss: LossLatch,
    /// The next loss query unwinds.
    pub(super) loss_unwinds: bool,
    /// The next query of the geometry unwinds.
    pub(super) geometry_unwinds: bool,
    /// The next pick latches the loss behind its pushes.
    pub(super) loses: bool,
    /// The count of the commands that the driver takes ahead of one that it refuses.
    pub(super) refuses: Option<usize>,
    /// The next pick behind a command of this kind moves the cases' clock on by so much.
    pub(super) slow: Option<(&'static str, u64)>,
    /// The last command that stayed out by `answers` ends with the next read's take.
    pub(super) stale: bool,
    held: Option<CommandToken>,
    /// The next pick unwinds behind its pushes, where it finds no completion in `late`.
    pub(super) pick_unwinds: bool,
    /// The completions that come to the driver behind its next pick.
    late: Vec<Completion>,
    /// The bytes of the device above the cap that a case puts on it.
    spare: u64,
    /// The driver keeps what it took to itself: no pick reports it drained.
    unrung: bool,
    drained: bool,
    /// The next gate pass unwinds in the driver.
    pub(super) gate_unwinds: bool,
    stops: bool,
    /// A request for the stop fails.
    stop_fails: bool,
    /// How each command from the next one on ends at its take, or that it stays out.
    pub(super) answers: VecDeque<Option<DeviceStatus>>,
}

#[derive(Clone, Default)]
pub(super) struct Handle(pub(super) Rc<RefCell<Bare>>);

impl Handle {
    fn take(
        &self,
        token: CommandToken,
        kind: &'static str,
        (start, memory): (u64, DmaRange),
    ) -> Result<(), SubmitRefusal> {
        let mut bare = self.0.borrow_mut();
        if bare.takes == Some(0) {
            let (reason, code) = (RefusalReason::QueueFull, None);
            return Err(SubmitRefusal { reason, code });
        }
        bare.takes = bare.takes.map(|left| left - 1);
        if std::mem::take(&mut bare.refuses).is_some_and(|ahead| {
            bare.refuses = ahead.checked_sub(1);
            ahead == 0
        }) {
            let (reason, code) = (RefusalReason::QueueFull, None);
            return Err(SubmitRefusal { reason, code });
        }
        let command = (token, kind, start, memory.byte_len(), memory.offset());
        bare.taken.push(command);
        match bare.answers.pop_front() {
            Some(Some(status)) => bare.ready.push_back(Completion { token, status }),
            Some(None) => bare.held = Some(token),
            None => {}
        }
        if kind == "read"
            && std::mem::take(&mut bare.stale)
            && let Some(token) = bare.held
        {
            let status = CONFLICT;
            bare.ready.push_back(Completion { token, status });
        }
        let unwinds = std::mem::take(&mut bare.unwinds);
        drop(bare);
        assert!(!unwinds, "the submit unwinds behind the device's take");
        Ok(())
    }

    pub(super) fn ends(&self, token: CommandToken, status: DeviceStatus) {
        self.0
            .borrow_mut()
            .ready
            .push_back(Completion { token, status });
    }

    /// The commands of the disk's own among those taken since `from`.
    pub(super) fn own(&self, from: usize) -> Vec<CommandToken> {
        let bare = self.0.borrow();
        let own = bare.taken[from..].iter().filter(|(token, ..)| own(*token));
        own.map(|(token, ..)| *token).collect()
    }
}

/// A command table issues tokens whose low 16 bits name a slot below its depth, at most 65,534.
pub(super) fn own(token: CommandToken) -> bool {
    token.raw() & 0xffff == 0xffff
}

// SAFETY: The driver accesses no memory but in `submit_read` and `submit_write`, inside the call, where the caller's
// contract keeps the range mapped, free of a writer and, for a read, of any other access; it reports each token
// once, as a case ends it.
unsafe impl Disk for Handle {
    fn geometry(&self) -> DeviceGeometry {
        let unwinds = std::mem::take(&mut self.0.borrow_mut().geometry_unwinds);
        assert!(!unwinds, "the query of the geometry unwinds");
        DeviceGeometry {
            capacity: shape().bytes + self.0.borrow().spare,
            max_transfer: 1 << 20,
            block_size: 4096,
            queue_depth: 12,
        }
    }

    unsafe fn submit_read(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        self.take(token, "read", (device.start(), memory))?;
        let bare = self.0.borrow();
        if let Some(unit) = bare.medium.get(&device.start()) {
            let len = unit.len().min(memory.byte_len() as usize);
            // SAFETY: The caller keeps the mapped bytes free of every other access from this submit to its terminal,
            // and `len` is within both ranges.
            unsafe { std::ptr::copy_nonoverlapping(unit.as_ptr(), memory.addr().as_ptr(), len) };
        }
        Ok(())
    }

    unsafe fn submit_write(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        self.take(token, "write", (device.start(), memory))?;
        let len = memory.byte_len() as usize;
        // SAFETY: The caller keeps the `len` mapped bytes free of a writer and of a live reference during the call.
        let bytes = unsafe { std::slice::from_raw_parts(memory.addr().as_ptr(), len) };
        let mut bare = self.0.borrow_mut();
        bare.medium.insert(device.start(), bytes.to_vec());
        bare.bytes.push((token, bytes.to_vec()));
        Ok(())
    }

    unsafe fn submit_reservation(
        &mut self,
        token: CommandToken,
        command: ReservationCommand,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        let kind = if command == (ReservationCommand::Report { not_before: 3 }) {
            "report"
        } else {
            "reservation"
        };
        self.take(token, kind, (0, memory))
    }

    fn pick_completions(&mut self, sink: &mut CompletionSink<'_>) {
        let mut bare = self.0.borrow_mut();
        bare.drained = false;
        while let Some(completion) = bare.ready.front().copied() {
            if sink.push(completion).is_err() {
                return;
            }
            bare.ready.pop_front();
        }
        if std::mem::take(&mut bare.loses) {
            bare.loss.latch();
        }
        let last = bare.taken.last().map(|(_, kind, ..)| *kind);
        if let Some((_, us)) = bare.slow.take_if(|(kind, _)| last == Some(*kind)) {
            STEPPED_US.set(STEPPED_US.get() + us);
        }
        bare.drained = !bare.unrung;
        let late = std::mem::take(&mut bare.late);
        if !late.is_empty() {
            bare.ready.extend(late);
            return;
        }
        let unwinds = std::mem::take(&mut bare.pick_unwinds);
        drop(bare);
        assert!(!unwinds, "the pick unwinds behind its pushes");
    }

    fn drained(&self) -> bool {
        self.0.borrow().drained
    }

    fn lost(&self) -> bool {
        let unwinds = std::mem::take(&mut self.0.borrow_mut().loss_unwinds);
        assert!(!unwinds, "the loss query unwinds");
        self.0.borrow().loss.word().is_lost()
    }

    fn loss_word(&self) -> Option<LossWord> {
        Some(self.0.borrow().loss.word())
    }

    fn admit_medium(&mut self, _: &Fenced) {
        let unwinds = std::mem::take(&mut self.0.borrow_mut().gate_unwinds);
        assert!(!unwinds, "the gate pass unwinds");
    }

    fn quiesce(&mut self) -> QuiesceStatus {
        let bare = self.0.borrow();
        match bare.stops {
            true => QuiesceStatus::Stopped,
            false if bare.stop_fails => QuiesceStatus::Failed(None),
            false => QuiesceStatus::Pending,
        }
    }

    fn ring(&mut self) -> u32 {
        0
    }
}

thread_local! {
    pub(super) static STEPPED_US: Cell<u64> = const { Cell::new(0) };
}

/// A clock that each reading moves by the disk's period, so each turn looks for an ask and no case waits.
pub(super) fn stepped() -> Option<u64> {
    STEPPED_US.set(STEPPED_US.get() + 10_000);
    Some(STEPPED_US.get())
}

/// What arms a tenure of the start 1, whose start record stands and whose accepted open record stands under [`SESSION`].
pub(super) fn arms(setup: &Setup, patience_us: u64) -> Armed {
    let base = based(&setup.state);
    enters(&base, 1, Some(Form::Own));
    state::publish(&setup.state, "cell-open.1", accepted(&base).as_bytes()).unwrap();
    Armed {
        dir: setup.state.clone(),
        base,
        form: Form::Own,
        former: true,
        ordinal: 1,
        ends: FIRST,
        clock: stepped,
        patience_us,
    }
}

/// The desk of a disk that `arms` arms. Its worker runs until the desk is gone.
pub(super) fn served(arms: Armed) -> Shared {
    let (desk, worker) = laid(arms);
    std::thread::spawn(|| worker.serve());
    desk
}

/// The desk of a disk that [`arms`] arms.
pub(super) fn armed(setup: &Setup, patience_us: u64) -> Shared {
    served(arms(setup, patience_us))
}

/// A turn of the owner that returns once the worker is done with each piece, so a case reads what stands behind it.
pub(super) fn turn(desk: &Shared) {
    let mut desk = desk.borrow_mut();
    desk.turned();
    desk.settled();
}

pub(super) fn asks(state: &Path, number: u64, act: Act) {
    asks_as(state, number, SESSION, act);
}

/// What a block names the start 1 of `state` by: the first 32 digits of its record's digest.
pub(super) fn start_in(state: &Path) -> Start {
    started_as(&digest(state))
}

pub(super) fn started_as(digest: &str) -> Start {
    digest.as_bytes()[..32].try_into().unwrap()
}

/// The digest of the start record that stands for the start 1, which each ask to it and each answer of its disk states.
pub(super) fn digest(state: &Path) -> String {
    let record = state::read(state, "cell-start.1").unwrap();
    sha256_of(record.expect("the start record").as_bytes())
}

pub(super) fn asks_as(state: &Path, number: u64, session: u64, act: Act) {
    let of = Of {
        form: FORM,
        run: RUN.to_owned(),
        cycle: CYCLE,
        ordinal: 1,
        started: digest(state),
        session,
        ask: number,
    };
    let ask = Ask { of, act };
    state::publish(state, &record_name(ASK, 1), line(&ask).as_bytes()).unwrap();
}

pub(super) fn picked(disk: &mut impl Disk, room: usize) -> Vec<Completion> {
    let mut out = Vec::with_capacity(room);
    disk.pick_completions(&mut CompletionSink::new(&mut out, room));
    out
}

/// `turned` is a pick of the cache between two turns of the owner: it returns what the pick gave. The pick takes the
/// ask that the first turn found, and the second turn publishes what the pick left.
pub(super) fn turned<D: Disk>(disk: &mut Recorder<'_, D>, room: usize) -> Vec<Completion> {
    turn(&disk.desk);
    let out = picked(disk, room);
    turn(&disk.desk);
    out
}

pub(super) fn passed(disk: &mut impl Disk) {
    disk.admit_medium(&Fenced::assumed_for(gate_fixture::own()));
}

/// The record or ask `text` with its member `member` cut out, in its canonical form but for that.
pub(super) fn lacking(text: &str, member: &str) -> String {
    let from = text.find(&format!("\"{member}\":")).expect("the member");
    let to = from + text[from..].find([',', '}']).expect("its end");
    match text[to..].strip_prefix(',') {
        Some(rest) => format!("{}{rest}", &text[..from]),
        None => format!("{}{}", &text[..from - 1], &text[to..]),
    }
}

fn standing(setup: &Setup) -> Option<Value> {
    let text = state::read(&setup.state, &record_name("pending", 1)).unwrap();
    text.map(|text| serde_json::from_str(&text).unwrap())
}

fn block(state: &Path, extent: usize, sequence: u64) -> Vec<u8> {
    let block = Block {
        tag: Tag::Pending,
        session: SESSION,
        extent: extent as u64,
        sequence,
        start: start_in(state),
    };
    block.bytes()
}

#[test]
fn each_command_and_terminal_of_the_cache_passes_as_through_the_bare_driver_beside_the_disk_s_stream()
 {
    let statuses = [
        LANDED,
        CONFLICT,
        DeviceStatus::Kernel(4096),
        DeviceStatus::Kernel(-5),
        DeviceStatus::Nvme(0x281 << 1),
    ];
    for room in 1..=6 {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (bare, inner) = (Handle::default(), Handle::default());
        let mut disk = Recorder::new(
            inner.clone(),
            gate_fixture::own(),
            armed(&setup, 0),
            &arena,
            Kept::default(),
        );
        asks(&setup.state, 1, Act::Pending);
        passed(&mut disk);
        assert_eq!(turned(&mut disk, room), []);
        assert_eq!(inner.own(0).len(), EXTENTS);
        let buffer = arena.acquire(PoolKind::Maintenance).unwrap();
        let memory = buffer.range(4096).unwrap();
        let issued = |disk: &mut dyn Disk, at: u64| {
            let (token, range) = (
                CommandToken::from_raw((at << 16) | (at % 8)),
                DeviceRange::new(at * 4096, 4096).unwrap(),
            );
            let new = gate_fixture::own().key;
            let command = [
                ReservationCommand::Report { not_before: 3 },
                ReservationCommand::Register { new },
            ];
            // SAFETY: `buffer` outlives every command here, and the driver touches `memory` inside each call alone.
            let submitted = unsafe {
                match at % 4 {
                    0 => disk.submit_read(token, range, memory),
                    1 => disk.submit_write(token, range, memory),
                    kind => disk.submit_reservation(token, command[kind as usize - 2], memory),
                }
            };
            submitted.unwrap();
            token
        };
        let (mut through, mut plain) = (bare.clone(), disk);
        let mut from = 0;
        for round in 0..4_u64 {
            for at in round * 8..round * 8 + 8 {
                // The first status that deposes ends the stream, so none comes ahead of the last round.
                let status = match statuses[at as usize % statuses.len()] {
                    CONFLICT if round < 3 => DeviceStatus::Nvme(0x80 << 1),
                    status => status,
                };
                bare.ends(issued(&mut through, at), status);
                let token = issued(&mut plain, at);
                for own in inner.own(from) {
                    inner.ends(own, LANDED);
                }
                from = inner.0.borrow().taken.len();
                inner.ends(token, status);
            }
            loop {
                let expected = picked(&mut through, room);
                assert_eq!(turned(&mut plain, room), expected, "a sink of {room}");
                if expected.is_empty() {
                    break;
                }
            }
        }
        let cache = |handle: &Handle| -> Vec<_> {
            let bare = handle.0.borrow();
            bare.taken
                .iter()
                .copied()
                .filter(|(token, ..)| !own(*token))
                .collect()
        };
        assert_eq!(cache(&inner), cache(&bare));
        assert_eq!(cache(&bare).len(), 32);
        assert!(inner.own(0).len() > 2 * EXTENTS, "the stream ran");
        inner.0.borrow_mut().stops = true;
        assert_eq!(plain.quiesce(), QuiesceStatus::Stopped);
        drop(plain.returned());
    }
}

#[test]
fn the_stream_keeps_one_write_out_for_each_named_extent_until_a_terminal_deposes() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let inner = Handle::default();
    let mut disk = Recorder::new(
        inner.clone(),
        gate_fixture::own(),
        armed(&setup, 0),
        &arena,
        Kept::default(),
    );
    asks(&setup.state, 1, Act::Pending);
    turned(&mut disk, 8);
    assert_eq!(inner.own(0), [], "no write ahead of the gate pass");
    passed(&mut disk);
    for (takes, out) in [(0, 0), (3, 3)] {
        inner.0.borrow_mut().takes = Some(takes);
        turned(&mut disk, 8);
        assert_eq!(
            (inner.own(0).len(), standing(&setup)),
            (out, None),
            "an extent with no write yet"
        );
    }
    inner.0.borrow_mut().takes = None;
    turned(&mut disk, 8);
    let tokens = inner.own(0);
    let placed: Vec<(u64, u32)> = (inner.0.borrow().taken.iter())
        .map(|(_, _, start, len, _)| (*start, *len))
        .collect();
    let units = [FIRST, FIRST + 4096, FIRST + 8192, FIRST + 12_288];
    assert_eq!(placed, units.map(|start| (start, 4096)));
    let written = |from: usize| -> Vec<Vec<u8>> {
        let bare = inner.0.borrow();
        bare.bytes[from..]
            .iter()
            .map(|(_, bytes)| bytes.clone())
            .collect()
    };
    let blocks =
        [(0, 1), (1, 2), (2, 3), (3, 4)].map(|(extent, at)| block(&setup.state, extent, at));
    assert_eq!(written(0), blocks);
    let ranges = units.map(|start| json!([start, start + 4096]));
    let of = json!({
        "form": 1, "run": RUN, "cycle": CYCLE, "ordinal": 1, "started": digest(&setup.state),
        "session": SESSION, "ask": 1,
    });
    let mut record = of.clone();
    record["extents"] = json!(ranges);
    (record["first"], record["together"]) = (json!(1), json!(true));
    record["ended"] = Value::Null;
    assert_eq!(standing(&setup), Some(record.clone()));
    let failed = DeviceStatus::Nvme(0x80 << 1);
    inner.ends(tokens[2], LANDED);
    inner.ends(tokens[1], failed);
    turned(&mut disk, 8);
    assert_eq!(
        inner.own(EXTENTS),
        [tokens[1], tokens[2]],
        "each ended extent's next write"
    );
    assert_eq!(
        written(EXTENTS),
        [block(&setup.state, 1, 5), block(&setup.state, 2, 6)]
    );
    inner.ends(tokens[0], CONFLICT);
    turned(&mut disk, 8);
    assert_eq!(
        inner.own(EXTENTS + 2),
        [],
        "no write behind a deposing status"
    );
    // The stream's end is on record while the last three writes drain: a record that still read as running would
    // answer a command for a stream that is written no further.
    let ended = |conflicts: u64| {
        json!({
            "submitted": 6,
            "terminals": [
                {"status": {"nvme": 0}, "count": 1},
                {"status": {"nvme": 256}, "count": 1},
                {"status": {"nvme": 262}, "count": conflicts},
            ],
            "outstanding": 4 - conflicts,
        })
    };
    record["ended"] = ended(1);
    assert_eq!(standing(&setup), Some(record.clone()));
    inner.ends(tokens[1], CONFLICT);
    turned(&mut disk, 8);
    assert_eq!(
        standing(&setup),
        Some(record.clone()),
        "once at the end, and once more behind the last terminal"
    );
    for token in &tokens[2..] {
        inner.ends(*token, CONFLICT);
    }
    turned(&mut disk, 8);
    record["ended"] = ended(4);
    assert_eq!(standing(&setup), Some(record.clone()));
    assert_eq!(inner.own(EXTENTS + 2), []);
    // A further ask behind the deposition begins no stream and leaves the record of the one that ended.
    asks(&setup.state, 2, Act::Pending);
    turned(&mut disk, 8);
    assert_eq!(inner.own(EXTENTS + 2), []);
    assert_eq!(standing(&setup), Some(record));
}

/// A Preempt by the own pair of an ended key that a Report shows registered beside it.
fn ended_preempt() -> ReservationCommand {
    let own = gate_fixture::own();
    let ended = attachment_key(3).unwrap();
    let registrant = |cntlid, holder, pair| Registrant {
        cntlid,
        holder,
        pair,
    };
    let other = Pair {
        exhid: Exhid::new([2; 16]).unwrap(),
        key: ended,
    };
    let entries = [registrant(1, true, own), registrant(2, false, other)];
    let report = Report {
        submitted_at: 0,
        rtype: ReservationType::ExclusiveAccess,
        regctl: 2,
        entries: &entries,
    };
    let volume = VolumeRecord {
        next: 5,
        ..volume(VolumeState::Active, Host::new(7).unwrap())
    };
    let bounds = Bounds::new(3, 1, 100, 10, 10, 0).unwrap();
    let preempt = EndedPreempt::resolve(&report, &volume, ended, own, &bounds);
    ReservationCommand::PreemptEnded(preempt.unwrap())
}

/// A status that deposes the owner ends the stream in the pick that brings it, also on a command of the cache: here on
/// one that ends beside a write of the disk, whose extent then takes no refill, and an ask that comes behind it begins
/// no other stream. The terminal of the cache's Preempt of an ended key is no verdict. The driver's loss ends the
/// stream as a deposition does, and the record states that end with the four writes still out: a disk that stated the
/// end behind a deposition alone would leave the record of a running stream over a lost driver. A deposing terminal
/// of the disk's own write stands in
/// [`the_stream_keeps_one_write_out_for_each_named_extent_until_a_terminal_deposes`].
#[test]
fn no_write_of_the_stream_follows_a_status_that_deposes_or_the_driver_s_loss() {
    let begun = |arena| {
        let setup = owner_setup();
        let inner = Handle::default();
        let mut disk = Recorder::new(
            inner.clone(),
            gate_fixture::own(),
            armed(&setup, 0),
            arena,
            Kept::default(),
        );
        asks(&setup.state, 1, Act::Pending);
        passed(&mut disk);
        turned(&mut disk, 8);
        assert_eq!(inner.own(0).len(), EXTENTS);
        (setup, inner, disk)
    };
    let cache = CommandToken::from_raw(1 << 16);
    let arena = shape().arena(TestPlatform::heap(4096));
    let (setup, inner, mut disk) = begun(&arena);
    inner.ends(inner.own(0)[0], LANDED);
    inner.ends(cache, CONFLICT);
    let conflict = Completion {
        token: cache,
        status: CONFLICT,
    };
    assert_eq!(turned(&mut disk, 8), [conflict]);
    assert_eq!(
        inner.own(EXTENTS),
        [],
        "no refill behind the cache's conflict"
    );
    asks(&setup.state, 2, Act::Pending);
    for token in &inner.own(0)[1..] {
        inner.ends(*token, LANDED);
    }
    for _ in 0..3 {
        turned(&mut disk, 8);
    }
    assert_eq!(inner.own(EXTENTS), []);
    let record = standing(&setup).unwrap();
    assert_eq!(
        (&record["ask"], &record["ended"]["submitted"]),
        (&json!(1), &json!(4))
    );

    let arena = shape().arena(TestPlatform::heap(4096));
    let (_setup, inner, mut disk) = begun(&arena);
    let buffer = arena.acquire(PoolKind::Maintenance).unwrap();
    // SAFETY: `buffer` outlives the command, and the driver touches no byte of it.
    unsafe { disk.submit_reservation(cache, ended_preempt(), buffer.range(4096).unwrap()) }
        .unwrap();
    inner.ends(inner.own(0)[0], LANDED);
    inner.ends(cache, CONFLICT);
    turned(&mut disk, 8);
    assert_eq!(inner.own(EXTENTS + 1).len(), 1, "the ended key's preempt");

    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (device, control) = attached(config_for(7));
    let mut disk = Recorder::new(
        device,
        gate_fixture::own(),
        armed(&setup, 0),
        &arena,
        Kept::default(),
    );
    asks(&setup.state, 1, Act::Pending);
    passed(&mut disk);
    turned(&mut disk, 8);
    let written = || control.accepted(Operation::Write);
    assert_eq!(
        (written(), standing(&setup).unwrap()["ask"].clone()),
        (4, json!(1))
    );
    control.set_gone();
    asks(&setup.state, 2, Act::Pending);
    turned(&mut disk, 8);
    // The device keeps what it accepted ahead of its loss and ends none of it here.
    let record = standing(&setup).unwrap();
    let ended = json!({"submitted": 4, "terminals": [], "outstanding": 4});
    assert_eq!(
        (written(), &record["ask"], &record["ended"]),
        (4, &json!(1), &ended)
    );
    drop(disk.returned());
}

/// The first request for the driver's stop ends the stream, whatever the driver answers it: an ask that comes behind
/// gets no answer of a running stream while the four writes are out, and no extent is written again as its write ends.
/// A disk that waited for a proven stop would go on behind a request that stays unproven. The record states the end at
/// the request, with the four writes out: a disk that stated the end behind a deposition alone would leave the record
/// of a running stream while the driver stops.
#[test]
fn the_first_request_for_the_driver_s_stop_ends_the_stream_whatever_its_answer() {
    for answer in [
        QuiesceStatus::Pending,
        QuiesceStatus::Failed(None),
        QuiesceStatus::Stopped,
    ] {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let inner = Handle::default();
        let mut disk = Recorder::new(
            inner.clone(),
            gate_fixture::own(),
            armed(&setup, 0),
            &arena,
            Kept::default(),
        );
        asks(&setup.state, 1, Act::Pending);
        passed(&mut disk);
        turned(&mut disk, 8);
        inner.0.borrow_mut().stops = answer == QuiesceStatus::Stopped;
        inner.0.borrow_mut().stop_fails = answer == QuiesceStatus::Failed(None);
        assert_eq!(disk.quiesce(), answer);
        asks(&setup.state, 2, Act::Pending);
        turned(&mut disk, 8);
        inner.ends(inner.own(0)[0], LANDED);
        turned(&mut disk, 8);
        assert_eq!(inner.own(EXTENTS), [], "{answer:?}");
        // The record on file is the one stated at the request. The terminal that came since is counted for the
        // closing record.
        let record = standing(&setup).unwrap();
        let ended = json!({"submitted": 4, "terminals": [], "outstanding": 4});
        assert_eq!(
            (&record["ask"], &record["ended"]),
            (&json!(1), &ended),
            "{answer:?}"
        );
    }
}

/// [`stepped`]'s clock where a case moves it itself.
fn still() -> Option<u64> {
    Some(STEPPED_US.get())
}

/// The owner's turn hands the worker a look at most once in the disk's period of 10 ms, and an ask that finds fewer than
/// four free buffers stands for a later look and takes none of them. A disk that took what is free would write three
/// extents for a stream that the record says covers four. A pick alone takes no ask from the directory and leaves no
/// record there, whatever the clock reads: one that did would hold the cache's completions up on the directory. A record
/// that waits goes to the worker ahead of a look that is due, so a slow directory's looks hold back none.
#[test]
fn an_ask_stands_until_a_look_s_time_has_come_and_four_buffers_are_free() {
    let reached = noting();
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let whole = free(&arena);
    let inner = Handle::default();
    let desk = armed(&setup, 0);
    desk.borrow_mut().clock = still;
    STEPPED_US.set(10_000);
    let mut disk = Recorder::new(
        inner.clone(),
        gate_fixture::own(),
        Rc::clone(&desk),
        &arena,
        Kept::default(),
    );
    passed(&mut disk);
    asks(&setup.state, 1, Act::Pending);
    for _ in 0..2 {
        picked(&mut disk, 8);
        assert_eq!(inner.own(0), [], "a pick looks for no ask");
    }
    let mut taken: Vec<_> = (3..whole)
        .map(|_| arena.acquire(PoolKind::ReceiveWrite).unwrap())
        .collect();
    turned(&mut disk, 8);
    assert_eq!((inner.own(0).len(), free(&arena)), (0, 3));
    taken.pop();
    STEPPED_US.set(19_999);
    turned(&mut disk, 8);
    assert_eq!(inner.own(0), [], "inside the period");
    STEPPED_US.set(20_000);
    turned(&mut disk, 8);
    assert_eq!((inner.own(0).len(), free(&arena)), (EXTENTS, 0));
    asks(&setup.state, 2, Act::Pending);
    let asked = || standing(&setup).unwrap()["ask"].clone();
    STEPPED_US.set(29_999);
    turned(&mut disk, 8);
    assert_eq!(asked(), json!(1), "inside the period");
    STEPPED_US.set(30_000);
    turn(&desk);
    for _ in 0..2 {
        picked(&mut disk, 8);
        assert_eq!(asked(), json!(1), "a pick publishes no record");
    }
    turn(&desk);
    assert_eq!(asked(), json!(2));
    // A look whose time comes while the disk has yet to take an ask is handed over behind that take: one ahead of it
    // could give the disk the same ask again.
    asks(&setup.state, 3, Act::Pending);
    STEPPED_US.set(40_000);
    turn(&desk);
    STEPPED_US.set(50_000);
    desk.borrow_mut().turned();
    picked(&mut disk, 8);
    turn(&desk);
    assert_eq!(asked(), json!(3));
    assert!(desk.borrow().asked.is_none(), "the ask 3 once more");
    // The looks at 10, 20, 30 and 40 ms, with the records of the asks 1 to 3. The look that is due at 50 ms waits behind
    // the last record.
    let pieces = ["look", "look", RECORD, "look", RECORD, "look", RECORD];
    assert_eq!(*reached.lock().unwrap(), pieces);
}

/// The record answers an ask only while the driver holds a write that it took for each extent, behind a pick that
/// found the device with nothing more to report. An answer from the extents' past writes would stand behind refused
/// refills, and one given at the submit would stand ahead of the pick that offers the writes to the device. A terminal
/// that the answer's own pick brings leaves three writes out, so the record waits for that extent's next write: a disk
/// that still counted the ended write would state four writes out with three.
#[test]
fn an_ask_is_answered_only_while_four_offered_writes_are_out() {
    for refused in [1, 4] {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let inner = Handle::default();
        let mut disk = Recorder::new(
            inner.clone(),
            gate_fixture::own(),
            armed(&setup, 0),
            &arena,
            Kept::default(),
        );
        let asked = |setup: &Setup| standing(setup).map(|record| record["ask"].clone());
        inner.0.borrow_mut().unrung = true;
        asks(&setup.state, 1, Act::Pending);
        passed(&mut disk);
        turned(&mut disk, 8);
        assert_eq!((inner.own(0).len(), asked(&setup)), (EXTENTS, None));
        inner.0.borrow_mut().unrung = false;
        turned(&mut disk, 8);
        assert_eq!(asked(&setup), Some(json!(1)));
        for token in &inner.own(0)[..refused] {
            inner.ends(*token, LANDED);
        }
        inner.0.borrow_mut().takes = Some(0);
        asks(&setup.state, 2, Act::Pending);
        turned(&mut disk, 8);
        assert_eq!(asked(&setup), Some(json!(1)), "{refused} refused");
        inner.0.borrow_mut().takes = None;
        turned(&mut disk, 8);
        assert_eq!(asked(&setup), Some(json!(2)), "{refused} refused");
        // The cache's pick finds nothing, and the pick for the answer brings the terminal of the first extent's write.
        let (token, status) = (inner.own(0)[0], LANDED);
        inner.0.borrow_mut().late.push(Completion { token, status });
        asks(&setup.state, 3, Act::Pending);
        turned(&mut disk, 8);
        assert_eq!(asked(&setup), Some(json!(2)), "three writes are out");
        turned(&mut disk, 8);
        assert_eq!(asked(&setup), Some(json!(3)), "behind the refill");
    }
}

/// The record states `together` by the pick that an answer stands behind and by nothing else. A stream whose fourth write
/// the driver refused, and one whose four writes no pick offered to the device, state it false at their end, both behind
/// a deposing status and at the hand-back. One that was answered once keeps it true for a further ask that finds three
/// writes out, and at its end. A disk that set it at the fourth write's submit or with the end would state four writes
/// that were never out together, and one that dropped it at the further ask would lose what a pick found.
#[test]
fn a_stream_s_end_states_four_writes_together_only_where_a_pick_found_them() {
    let (refused, unoffered, answered) = (0, 1, 2);
    for (row, ask, together) in [
        (refused, 1, false),
        (unoffered, 1, false),
        (answered, 2, true),
    ] {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let inner = Handle::default();
        let mut disk = Recorder::new(
            inner.clone(),
            gate_fixture::own(),
            armed(&setup, 0),
            &arena,
            Kept::default(),
        );
        let stated = || {
            let record = standing(&setup)?;
            let running = record["ended"].is_null();
            Some((
                record["ask"].as_u64()?,
                record["together"].as_bool()?,
                running,
            ))
        };
        inner.0.borrow_mut().takes = (row == refused).then_some(3);
        inner.0.borrow_mut().unrung = row == unoffered;
        asks(&setup.state, 1, Act::Pending);
        passed(&mut disk);
        turned(&mut disk, 8);
        let running = (row == answered).then_some((1, true, true));
        assert_eq!(stated(), running, "row {row}");
        if row == answered {
            for token in inner.own(0) {
                inner.ends(token, LANDED);
            }
            inner.0.borrow_mut().takes = Some(3);
            asks(&setup.state, 2, Act::Pending);
            turned(&mut disk, 8);
            assert_eq!(stated(), running, "three writes are out");
        }
        inner.ends(inner.own(0)[0], CONFLICT);
        turned(&mut disk, 8);
        assert_eq!(stated(), Some((ask, together, false)), "row {row}");
        drop(disk.returned());
        assert_eq!(stated(), Some((ask, together, false)), "row {row}");
    }
}

/// The disk takes an ask of the session that the start's accepted open record states, and of no other: ahead of the
/// open record an ask stands for a later look, and one of another session begins no stream and relabels none.
#[test]
fn an_ask_of_another_session_than_the_accepted_open_s_is_taken_by_no_look() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let inner = Handle::default();
    let mut disk = Recorder::new(
        inner.clone(),
        gate_fixture::own(),
        armed(&setup, 0),
        &arena,
        Kept::default(),
    );
    let open = setup.state.join("cell-open.1");
    let line = std::fs::read(&open).unwrap();
    std::fs::remove_file(&open).unwrap();
    passed(&mut disk);
    asks(&setup.state, 1, Act::Pending);
    turned(&mut disk, 8);
    assert_eq!(inner.own(0), [], "no accepted open stands");
    std::fs::write(&open, line).unwrap();
    asks_as(&setup.state, 1, SESSION + 1, Act::Pending);
    turned(&mut disk, 8);
    assert_eq!(inner.own(0), [], "another session's ask");
    asks(&setup.state, 1, Act::Pending);
    turned(&mut disk, 8);
    let record = standing(&setup);
    assert_eq!(record.as_ref().unwrap()["session"], json!(SESSION));
    asks_as(&setup.state, 2, SESSION + 1, Act::Pending);
    for token in inner.own(0) {
        inner.ends(token, LANDED);
    }
    turned(&mut disk, 8);
    assert_eq!(
        standing(&setup),
        record,
        "the running stream keeps its session"
    );
    let block = |extent, sequence| {
        let bytes = block(&setup.state, extent, sequence);
        (inner.own(0)[extent], bytes)
    };
    assert_eq!(inner.0.borrow().bytes[EXTENTS], block(0, 5));
}

/// The disk's four tokens are its own: the driver sees no command that another caller submits under one, with a
/// stream or without, and the terminal of the disk's own write stays its own. The tokens beside them that a table of
/// the greatest depth can issue pass.
#[test]
fn a_command_of_another_caller_under_a_token_of_the_disk_reaches_no_driver() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let inner = Handle::default();
    let mut disk = Recorder::new(
        inner.clone(),
        gate_fixture::own(),
        armed(&setup, 0),
        &arena,
        Kept::default(),
    );
    let buffer = arena.acquire(PoolKind::Maintenance).unwrap();
    let memory = buffer.range(4096).unwrap();
    let range = DeviceRange::new(0, 4096).unwrap();
    let report = ReservationCommand::Report { not_before: 3 };
    let each = |disk: &mut Recorder<'_, Handle>, raw: u64| {
        let token = CommandToken::from_raw(raw);
        // SAFETY: `buffer` outlives every command here, and the driver touches `memory` inside each call alone.
        let given = unsafe {
            [
                disk.submit_read(token, range, memory),
                disk.submit_write(token, range, memory),
                disk.submit_reservation(token, report, memory),
            ]
        };
        given.map(|given| given.map_err(|refusal| refusal.reason))
    };
    let private = [1, 2, 3, 4].map(|extent: u64| u64::MAX - (extent << 16));
    for streams in [false, true] {
        if streams {
            asks(&setup.state, 1, Act::Pending);
            passed(&mut disk);
            turned(&mut disk, 8);
            assert_eq!(inner.own(0), private.map(CommandToken::from_raw));
        }
        let taken = inner.0.borrow().taken.len();
        for raw in private {
            assert_eq!(each(&mut disk, raw), [Err(RefusalReason::NotVerified); 3]);
        }
        assert_eq!(inner.0.borrow().taken.len(), taken);
    }
    for raw in [u64::MAX, u64::MAX - 1, u64::MAX - (5 << 16)] {
        assert_eq!(each(&mut disk, raw), [Ok(()); 3], "{raw:x}");
        inner.ends(CommandToken::from_raw(raw), LANDED);
        assert_eq!(turned(&mut disk, 8).len(), 1, "{raw:x}");
    }
    inner.0.borrow_mut().stops = true;
    assert_eq!(disk.quiesce(), QuiesceStatus::Stopped);
    assert_eq!(
        each(&mut disk, private[0]),
        [Err(RefusalReason::DeviceGone); 3]
    );
}

/// The words of the unwind that [`Bare`]'s pick raises, where `call` unwinds with them.
fn unwound<T>(call: impl FnOnce() -> T) -> Option<&'static str> {
    let caught = std::panic::catch_unwind(AssertUnwindSafe(call)).err()?;
    caught.downcast_ref::<&str>().copied()
}

/// A disk whose stream has a write of each extent out, and an ask that `shown` says is answered.
struct Streaming<'a> {
    setup: Setup,
    inner: Handle,
    kept: Kept<'a>,
    whole: u32,
    disk: Recorder<'a, Handle>,
}

impl<'a> Streaming<'a> {
    fn over(arena: &'a BufferArena<TestPlatform>, shown: bool) -> Self {
        let (setup, inner, kept) = (owner_setup(), Handle::default(), Kept::default());
        let whole = free(arena);
        let desk = armed(&setup, 20_000);
        let mut disk = Recorder::new(
            inner.clone(),
            gate_fixture::own(),
            desk,
            arena,
            kept.clone(),
        );
        asks(&setup.state, 1, Act::Pending);
        passed(&mut disk);
        inner.0.borrow_mut().unrung = !shown;
        turned(&mut disk, 8);
        inner.0.borrow_mut().unrung = false;
        assert_eq!(standing(&setup).is_some(), shown);
        Self {
            setup,
            inner,
            kept,
            whole,
            disk,
        }
    }
}

/// The stream's closing record counts `landed` terminals and each other write as outstanding, and the buffers of
/// those others are out of their pool, with the adapter.
fn left(
    setup: &Setup,
    kept: &Kept<'_>,
    (arena, whole): (&BufferArena<TestPlatform>, u32),
    landed: u32,
) {
    let out = 4 - landed;
    let ended = json!({
        "submitted": 4, "terminals": [{"status": {"nvme": 0}, "count": landed}], "outstanding": out,
    });
    assert_eq!(standing(setup).unwrap()["ended"], ended);
    assert_eq!(
        (kept.offsets().len() as u32, free(arena)),
        (out, whole - out)
    );
}

const UNWOUND: Option<&str> = Some("the pick unwinds behind its pushes");

/// Two terminals of the cache with one of the disk's own between them.
fn three(own: CommandToken) -> [Completion; 3] {
    let landed = |token| Completion {
        token,
        status: LANDED,
    };
    let cache = |at: u64| landed(CommandToken::from_raw(at << 16));
    [cache(1), landed(own), cache(2)]
}

/// A pick of the driver that unwinds behind its pushes leaves in the caller's sink what the bare driver leaves there,
/// less the disk's own terminals, at the unwind itself: a proven stop behind it takes nothing back. The disk's stream
/// ends there with its record and its buffers, so a later ask begins none under a token that a write still carries.
#[test]
fn a_pick_that_unwinds_hands_on_what_the_driver_pushed_ahead_of_the_unwind() {
    let arena = shape().arena(TestPlatform::heap(4096));
    let Streaming {
        setup,
        inner,
        kept,
        whole,
        mut disk,
        ..
    } = Streaming::over(&arena, true);
    let [first, own, second] = three(inner.own(0)[0]);
    inner.0.borrow_mut().ready.extend([first, own, second]);
    inner.0.borrow_mut().pick_unwinds = true;
    let mut out = Vec::with_capacity(8);
    let pick = || disk.pick_completions(&mut CompletionSink::new(&mut out, 8));
    assert_eq!(unwound(pick), UNWOUND);
    assert_eq!(out, [first, second]);
    asks(&setup.state, 2, Act::Pending);
    for _ in 0..2 {
        assert_eq!(turned(&mut disk, 8), [], "handed on once");
    }
    assert_eq!(inner.own(EXTENTS), [], "no write behind the unwind");
    left(&setup, &kept, (&arena, whole), 1);
}

/// The pick that the disk makes for an ask's answer behind the cache's own hands on what the driver pushed ahead of its
/// unwind as well, and the disk's terminal in it is counted. A disk that left them where the cache's next pick finds
/// them would lose them at a proven stop, behind which no pick comes.
#[test]
fn a_pick_for_an_answer_that_unwinds_hands_on_what_the_driver_pushed_ahead_of_the_unwind() {
    let arena = shape().arena(TestPlatform::heap(4096));
    let Streaming {
        setup,
        inner,
        kept,
        whole,
        mut disk,
        ..
    } = Streaming::over(&arena, false);
    let [first, own, second] = three(inner.own(0)[0]);
    inner.0.borrow_mut().late.extend([first, own, second]);
    inner.0.borrow_mut().pick_unwinds = true;
    let mut out = Vec::with_capacity(8);
    let pick = || disk.pick_completions(&mut CompletionSink::new(&mut out, 8));
    assert_eq!(unwound(pick), UNWOUND);
    assert_eq!(out, [first, second]);
    inner.0.borrow_mut().stops = true;
    assert_eq!(disk.quiesce(), QuiesceStatus::Stopped);
    drop(disk.returned());
    left(&setup, &kept, (&arena, whole), 1);
}

/// A pick of the driver that unwinds at the hand-back is the last one there: the terminals it pushed are counted, the
/// closing record stands, and the buffer of each write with none is with the adapter. The same driver comes back, for
/// the rig to stop, and beside it what the pick said.
#[test]
fn a_pick_that_unwinds_at_the_hand_back_leaves_the_closing_record_and_the_kept_buffers() {
    let arena = shape().arena(TestPlatform::heap(4096));
    let Streaming {
        setup,
        inner,
        kept,
        whole,
        disk,
        ..
    } = Streaming::over(&arena, true);
    let pushed = three(inner.own(0)[0]);
    inner.0.borrow_mut().ready.extend(pushed);
    inner.0.borrow_mut().pick_unwinds = true;
    let (driver, picked) = disk.returned();
    assert_eq!(
        unwound(|| picked.unwrap_or_else(|said| resume_unwind(said))),
        UNWOUND
    );
    assert!(Rc::ptr_eq(&driver.0, &inner.0), "the driver that unwound");
    left(&setup, &kept, (&arena, whole), 1);
}

/// A stream that an unwound pick ended goes on counting: a terminal that a later pick brings, in the tenure or at the
/// hand-back, is in the closing record, and the writes with none are its outstanding ones. No write takes the place of
/// one that ended, and a later ask begins no stream. The buffers of the three writes that were out as the pick unwound
/// stay with the adapter, also that of the counted one and also where the driver then calls itself stopped: its word
/// proves nothing behind that pick. A disk that dropped the count with the unwind would state one terminal and three
/// outstanding here.
#[test]
fn a_stream_that_an_unwound_pick_ended_counts_each_terminal_that_comes_behind_it() {
    for (at_the_hand_back, stops) in [(false, false), (true, false), (false, true)] {
        let row = format!("at the hand-back {at_the_hand_back}, a stop {stops}");
        let arena = shape().arena(TestPlatform::heap(4096));
        let Streaming {
            setup,
            inner,
            kept,
            whole,
            mut disk,
        } = Streaming::over(&arena, true);
        let tokens = inner.own(0);
        let ended = |landed: u64| {
            json!({
                "submitted": 4, "terminals": [{"status": {"nvme": 0}, "count": landed}],
                "outstanding": 4 - landed,
            })
        };
        inner.ends(tokens[0], LANDED);
        inner.0.borrow_mut().pick_unwinds = true;
        assert_eq!(unwound(|| picked(&mut disk, 8)), UNWOUND, "{row}");
        turn(&disk.desk);
        assert_eq!(standing(&setup).unwrap()["ended"], ended(1), "{row}");
        asks(&setup.state, 2, Act::Pending);
        turned(&mut disk, 8);
        inner.ends(tokens[1], LANDED);
        if !at_the_hand_back {
            turned(&mut disk, 8);
        }
        if stops {
            inner.0.borrow_mut().stops = true;
            assert_eq!(disk.quiesce(), QuiesceStatus::Stopped);
        }
        assert!(disk.returned().1.is_ok(), "{row}");
        let record = standing(&setup).unwrap();
        assert_eq!(
            (&record["ask"], &record["ended"]),
            (&json!(1), &ended(2)),
            "{row}"
        );
        assert_eq!(inner.own(EXTENTS), [], "{row}");
        assert_eq!(
            (kept.offsets().len(), free(&arena)),
            (3, whole - 3),
            "{row}"
        );
    }
}

/// A pick that unwinds behind the stream's end has the record state what it brought. The cache can drop the driver in
/// that unwind, and no hand-back states the count then. A disk that stated the end once, and once more behind the last
/// terminal, would leave one terminal and three outstanding on file here.
#[test]
fn a_pick_that_unwinds_behind_the_stream_s_end_states_what_it_brought() {
    let arena = shape().arena(TestPlatform::heap(4096));
    let Streaming {
        setup,
        inner,
        mut disk,
        ..
    } = Streaming::over(&arena, true);
    let (tokens, desk) = (inner.own(0), Rc::clone(&disk.desk));
    inner.ends(tokens[0], CONFLICT);
    turned(&mut disk, 8);
    assert_eq!(standing(&setup).unwrap()["ended"]["outstanding"], json!(3));
    inner.ends(tokens[1], LANDED);
    inner.0.borrow_mut().pick_unwinds = true;
    assert_eq!(unwound(|| picked(&mut disk, 8)), UNWOUND);
    drop(disk);
    turn(&desk);
    let ended = json!({
        "submitted": 4,
        "terminals": [{"status": {"nvme": 0}, "count": 1}, {"status": {"nvme": 262}, "count": 1}],
        "outstanding": 2,
    });
    assert_eq!(standing(&setup).unwrap()["ended"], ended);
}

thread_local! {
    /// The state directory that [`seeing`] reads, and the end that the record stated at each of its readings.
    static SEEN: RefCell<(PathBuf, Vec<Value>)> = RefCell::default();
}

/// [`stepped`], which first notes the end that the stream's record states.
fn seeing() -> Option<u64> {
    SEEN.with_borrow_mut(|(dir, seen)| {
        let record = state::read(dir, "cell-pending.1").unwrap().unwrap();
        let record: Value = serde_json::from_str(&record).unwrap();
        seen.push(record["ended"].clone());
    });
    stepped()
}

/// The hand-back has the stream's end on record ahead of its wait for the last terminals, and the count behind that
/// wait. A disk that stated the end behind the wait alone would leave a record of a running stream for its length.
#[test]
fn the_stream_s_end_is_on_record_through_the_hand_back_s_wait() {
    let arena = shape().arena(TestPlatform::heap(4096));
    let Streaming {
        setup, inner, disk, ..
    } = Streaming::over(&arena, true);
    SEEN.set((setup.state.clone(), Vec::new()));
    disk.desk.borrow_mut().clock = seeing;
    for token in inner.own(0) {
        inner.ends(token, LANDED);
    }
    drop(disk.returned());
    let (_, seen) = SEEN.take();
    let begun = json!({"submitted": 4, "terminals": [], "outstanding": 4});
    assert!(seen.len() > 1, "{seen:?}");
    assert_eq!(seen, vec![begun; seen.len()]);
    let ended = json!({
        "submitted": 4, "terminals": [{"status": {"nvme": 0}, "count": 4}], "outstanding": 0,
    });
    assert_eq!(standing(&setup).unwrap()["ended"], ended);
}

/// The pick for an ask's answer asks the driver for no more than the cache's sink still holds. With a full sink the disk
/// makes none: what is ready stays with the driver for the cache's next pick, and the answer waits. A disk that took it
/// would hold a completion where an unwind of that pick and a proven stop behind it lose it.
#[test]
fn a_pick_for_an_answer_takes_no_more_than_the_cache_s_sink_holds() {
    let arena = shape().arena(TestPlatform::heap(4096));
    let Streaming {
        setup,
        inner,
        mut disk,
        ..
    } = Streaming::over(&arena, true);
    let [first, _, second] = three(inner.own(0)[0]);
    let asked = || standing(&setup).unwrap()["ask"].clone();
    asks(&setup.state, 2, Act::Pending);
    inner.0.borrow_mut().ready.extend([first, second]);
    assert_eq!(turned(&mut disk, 1), [first]);
    assert_eq!(inner.0.borrow().ready, [second]);
    assert!(!disk.drained());
    assert_eq!(turned(&mut disk, 1), [second]);
    assert_eq!(asked(), json!(1), "no pick for the answer");
    assert_eq!(turned(&mut disk, 1), []);
    assert_eq!(asked(), json!(2));
    assert!(disk.drained());
}

/// The named extents lie below the cap that the disk's driver stands under, on a device that goes on behind it, and the
/// unit at the cap is refused. A cap at the end of the armed shape would refuse the four as well.
#[test]
fn the_disk_writes_below_the_rig_s_cap_on_a_larger_device() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let inner = Handle::default();
    inner.0.borrow_mut().spare = 1 << 20;
    let capped = Capped::new(inner.clone(), shape().bytes);
    let capped = capped.unwrap_or_else(|_| panic!("a cap below the device's end"));
    let mut disk = Recorder::new(
        capped,
        gate_fixture::own(),
        armed(&setup, 0),
        &arena,
        Kept::default(),
    );
    asks(&setup.state, 1, Act::Pending);
    passed(&mut disk);
    turned(&mut disk, 8);
    let starts = inner
        .0
        .borrow()
        .taken
        .iter()
        .map(|taken| taken.2)
        .collect::<Vec<_>>();
    assert_eq!(starts, [FIRST, FIRST + 4096, FIRST + 8192, FIRST + 12_288]);
    let buffer = arena.acquire(PoolKind::Maintenance).unwrap();
    let above = DeviceRange::new(shape().bytes, 4096).unwrap();
    // SAFETY: `buffer` outlives the command, which the cap refuses ahead of the driver.
    let refused = unsafe {
        let memory = buffer.range(4096).unwrap();
        disk.submit_write(CommandToken::from_raw(1 << 16), above, memory)
    };
    assert_eq!(
        refused.unwrap_err().reason,
        RefusalReason::InvalidRange,
        "the unit at the bound"
    );
    assert_eq!(inner.0.borrow().taken.len(), EXTENTS);
}

/// Under a cap of three units no four named extents lie, so an ask begins no stream, takes no buffer and has no
/// answer. A disk that counted its extents down from the cap alone would write to a start below the device's first
/// byte, wrapped to one far past the cap.
#[test]
fn a_cap_with_no_room_for_four_extents_takes_no_write_of_the_disk() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let whole = free(&arena);
    let inner = Handle::default();
    let capped = Capped::new(inner.clone(), 12_288);
    let capped = capped.unwrap_or_else(|_| panic!("a cap below the device's end"));
    let mut disk = Recorder::new(
        capped,
        gate_fixture::own(),
        armed(&setup, 0),
        &arena,
        Kept::default(),
    );
    asks(&setup.state, 1, Act::Pending);
    passed(&mut disk);
    for _ in 0..2 {
        turned(&mut disk, 8);
    }
    drop(disk.returned());
    assert_eq!((inner.own(0), free(&arena)), (Vec::new(), whole));
    assert_eq!(standing(&setup), None);
}

#[test]
fn the_bare_double_reports_the_loss_that_a_case_latches_in_it() {
    reports::<Handle>(|| {
        Subject::new(
            Handle::default(),
            |disk| disk.0.borrow_mut().loss.latch(),
            |disk| {
                disk.0.borrow_mut().stops = true;
                disk.quiesce()
            },
        )
    });
}

#[test]
fn the_recording_disk_forwards_its_simulated_device_s_loss_and_word() {
    let arena = shape().arena(TestPlatform::heap(4096));
    reports::<Recorder<'_, SimDisk>>(|| {
        let (disk, control) = attached(config_for(7));
        let setup = owner_setup();
        let armed = armed(&setup, 0);
        Subject::simulated(
            Recorder::new(disk, gate_fixture::own(), armed, &arena, Kept::default()),
            control,
        )
    });
}

/// The methods that `Disk` answers for a driver that does not: each answer here is another than that default, so a
/// forward that was left out fails. `ring` has no default, and one that answers 0 fails. A gate pass that stopped at
/// the disk would leave a real driver refusing the medium. A write by a list is refused under a token of the disk, as
/// every other command is.
#[test]
fn the_recording_disk_forwards_the_gate_pass_and_the_other_calls_that_have_a_default() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (device, control) = attached(config_for(7));
    let mut disk = Recorder::new(
        device,
        gate_fixture::own(),
        armed(&setup, 0),
        &arena,
        Kept::default(),
    );
    let calls = control.driver_calls();
    disk.service();
    assert_eq!(control.driver_calls(), calls + 1, "the service");
    passed(&mut disk);
    assert_eq!(control.admissions(), 1);
    assert!(disk.attach_facts().is_some());
    turned(&mut disk, 1);
    assert!(disk.drained(), "an idle device behind an empty pick");
    let transfer = disk.geometry().max_transfer;
    control.set_long_write(4 * transfer);
    assert_eq!(disk.long_write(), 4 * transfer);
    let lane = Some((3, 8));
    disk.write_lane(lane);
    assert_eq!(control.named_writes(), (0, lane), "the lane");
    let filled = |byte: u8| {
        let mut buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
        buffer.bytes_mut()[..UNIT].fill(byte);
        buffer
    };
    let (first, second) = (filled(0xA1), filled(0xB2));
    let pieces = [&first, &second].map(|buffer| buffer.range(UNIT as u32).unwrap());
    let range = DeviceRange::new(UNIT as u64, 2 * UNIT as u32).unwrap();
    let mut listed = |raw: u64| {
        let token = CommandToken::from_raw(raw);
        // SAFETY: Both buffers outlive the command, which ends below, and nothing writes them until then.
        let given = unsafe { disk.submit_write_list(token, range, &pieces) };
        given.map_err(|refusal| refusal.reason)
    };
    let calls = control.driver_calls();
    let private = [1, 2, 3, 4].map(|extent: u64| u64::MAX - (extent << 16));
    assert_eq!(
        private.map(&mut listed),
        [Err(RefusalReason::NotVerified); 4]
    );
    assert_eq!(control.driver_calls(), calls, "the driver saw none");
    assert_eq!(listed(1 << 16), Ok(()));
    assert_eq!(control.named_writes(), (1, lane), "the list in the lane");
    control.tick(64);
    let ended = Completion {
        token: CommandToken::from_raw(1 << 16),
        status: DeviceStatus::Kernel(8192),
    };
    assert_eq!(picked(&mut disk, 8), [ended]);
    let expected = [[0xA1; UNIT], [0xB2; UNIT]].concat();
    assert!(control.device(UNIT, 2 * UNIT) == expected, "both pieces");

    let mut page = vec![0; UNIT];
    let mut driver = scripted_pairs("scripted:ring-recorded", limits_of(8, 10, 2), 2, &mut page);
    let written = submit_at(&mut driver, Kind::Write, (0, 3), &mut page);
    assert_eq!(written, Ok(()));
    let mut disk = Recorder::new(
        driver,
        gate_fixture::own(),
        armed(&setup, 0),
        &arena,
        Kept::default(),
    );
    assert_eq!(disk.ring(), 1, "the write that the driver kept");
}

/// A submit that unwinds can leave its write with the device. The extent then takes no further command, and its
/// buffer stays out of the pool, until that write's terminal, also behind a further ask. A disk that gave its
/// buffers up with the stream would submit a second write under the same token.
#[test]
fn an_extent_whose_submit_unwound_takes_no_command_until_its_write_ends() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let whole = free(&arena);
    let inner = Handle::default();
    let mut disk = Recorder::new(
        inner.clone(),
        gate_fixture::own(),
        armed(&setup, 0),
        &arena,
        Kept::default(),
    );
    asks(&setup.state, 1, Act::Pending);
    passed(&mut disk);
    inner.0.borrow_mut().unwinds = true;
    let unwound = std::panic::catch_unwind(AssertUnwindSafe(|| turned(&mut disk, 8)));
    assert!(unwound.is_err());
    let first = inner.own(0);
    turned(&mut disk, 8);
    asks(&setup.state, 2, Act::Pending);
    turned(&mut disk, 8);
    let out = inner.own(0);
    assert_eq!(
        (first.len(), out.len()),
        (1, EXTENTS),
        "one write an extent"
    );
    assert_eq!(out.iter().filter(|token| **token == first[0]).count(), 1);
    assert_eq!(free(&arena), whole - 4);
    inner.ends(first[0], LANDED);
    turned(&mut disk, 8);
    assert_eq!(
        inner.own(EXTENTS),
        first,
        "the extent's next write behind the terminal"
    );
    // The unwound write keeps its number and its place in the count, and its terminal lands on the one stream.
    let sequences =
        [(1, 2), (2, 3), (3, 4), (0, 5)].map(|(extent, at)| block(&setup.state, extent, at));
    let written: Vec<_> = inner
        .0
        .borrow()
        .bytes
        .iter()
        .map(|(_, bytes)| bytes.clone())
        .collect();
    assert_eq!(written, sequences);
    assert_eq!(
        standing(&setup).unwrap()["ask"],
        json!(2),
        "no answer to the ask 1"
    );
    // A replacement whose submit unwinds behind the record leaves a stream that the hand-back still closes.
    inner.ends(first[0], LANDED);
    inner.0.borrow_mut().unwinds = true;
    let unwound = std::panic::catch_unwind(AssertUnwindSafe(|| turned(&mut disk, 8)));
    assert!(unwound.is_err());
    drop(disk.returned());
    let ended = json!({
        "submitted": 6, "terminals": [{"status": {"nvme": 0}, "count": 2}], "outstanding": 4,
    });
    assert_eq!(standing(&setup).unwrap()["ended"], ended);
}

pub(super) fn free(arena: &BufferArena<TestPlatform>) -> u32 {
    arena.report(PoolKind::ReceiveWrite).free
}

#[test]
fn a_hand_back_counts_the_terminals_it_waits_for_and_keeps_the_buffer_of_each_write_without_one() {
    let ended = |setup: &Setup| standing(setup).unwrap()["ended"].clone();
    let landed = |count: u64| match count {
        0 => json!([]),
        count => json!([{"status": {"nvme": 0}, "count": count}]),
    };
    for (stops, comes, kept) in [(false, 0, 4), (false, 3, 1), (false, 4, 0), (true, 0, 0)] {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let whole = free(&arena);
        let (inner, held) = (Handle::default(), Kept::default());
        let mut disk = Recorder::new(
            inner.clone(),
            gate_fixture::own(),
            armed(&setup, 20_000),
            &arena,
            held.clone(),
        );
        asks(&setup.state, 1, Act::Pending);
        passed(&mut disk);
        turned(&mut disk, 8);
        assert_eq!(free(&arena), whole - 4, "one buffer an extent");
        let (tokens, ended_first) = (inner.own(0), [1, 0, 3, 2]);
        for extent in &ended_first[..comes] {
            inner.ends(tokens[*extent], LANDED);
        }
        let mut unended: Vec<_> = ended_first[comes..]
            .iter()
            .map(|extent| inner.0.borrow().taken[*extent].4)
            .collect();
        unended.sort_unstable();
        if stops {
            inner.0.borrow_mut().stops = true;
            assert_eq!(disk.quiesce(), QuiesceStatus::Stopped);
        }
        drop(disk.returned());
        let row = format!("a stop {stops}, {comes} terminals");
        assert_eq!(
            inner.own(EXTENTS),
            [],
            "{row}: no write behind the hand-back"
        );
        let expected = json!({
            "submitted": 4, "terminals": landed(comes as u64), "outstanding": 4 - comes,
        });
        assert_eq!(ended(&setup), expected, "{row}");
        let mut kept_at = held.offsets();
        kept_at.sort_unstable();
        match stops {
            true => assert!(kept_at.is_empty(), "{row}"),
            false => assert_eq!(kept_at, unended, "{row}"),
        }
        assert_eq!(free(&arena), whole - kept as u32, "{row}");
    }
}

pub(super) const OWN: Given = Given {
    instant: None,
    rounds: DEFAULT_ROUNDS,
    pace_ms: DEFAULT_PACE_MS,
    endings: false,
    leaves: false,
    ceiling_ns: None,
    takeover: Some(Form::Own),
    timeout_us: None,
};

pub(super) fn roomy(arena: &BufferArena<TestPlatform>) -> Sim<'_> {
    let (mut rig, _) = rig(arena);
    rig.grant = Some(12);
    rig
}

pub(super) fn unit(rig: &Sim<'_>, extent: usize) -> Vec<u8> {
    let start = FIRST as usize + extent * UNIT;
    rig.media.borrow()[start..start + UNIT].to_vec()
}

fn ran(exercise: &Exercise) -> (i32, String) {
    let mut out = Vec::new();
    let timing: Timing<'_> = (&mut clock_us, &mut |pause| std::thread::sleep(pause));
    let exit = pending(
        exercise,
        (own_euid(), Form::Own),
        shape().bytes,
        timing,
        &mut out,
    );
    (exit, String::from_utf8(out).unwrap())
}

#[test]
fn pending_s_line_is_the_record_of_a_stream_that_keeps_four_writes_out_to_the_tenure_s_end() {
    let cycle = Cycle::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, mut doubled) = (roomy(&arena), Doubled::new());
    let whole = free(&arena);
    let copy = Rc::new(RefCell::new(None::<SimControl>));
    let copied = Rc::clone(&copy);
    let (watched, looks, short) = (
        &*Box::leak(Box::new(AtomicBool::new(false))),
        &*Box::leak(Box::new(AtomicU64::new(0))),
        &*Box::leak(Box::new(AtomicU64::new(0))),
    );
    let device: Device = Box::new(move |control| {
        *copied.borrow_mut() = Some(control.clone());
        if watched.load(Ordering::Acquire) {
            let out = control.held().iter().filter(|held| own(held.token)).count();
            looks.fetch_add(1, Ordering::AcqRel);
            short.fetch_add(u64::from(out != EXTENTS), Ordering::AcqRel);
        }
    });
    let commands = |_: &AtomicBool| {
        assert_eq!(fill(&cycle.exercise, &OWN), (0, String::new()));
        let printed = ran(&cycle.exercise);
        watched.store(true, Ordering::Release);
        let begun = std::time::Instant::now();
        while looks.load(Ordering::Acquire) <= 100 && begun.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(1));
        }
        watched.store(false, Ordering::Release);
        printed
    };
    let rigs = (&mut rig, &mut doubled);
    let (tenured, (exit, out), _) = tenure_over(&cycle, rigs, (1, &OWN), device, commands);
    assert_eq!(
        (tenured.open, &tenured.stopped, tenured.ended.as_deref()),
        (Opened::Cold, &Stopped::Clean, None),
        "{tenured:?}"
    );
    assert_eq!(exit, 0, "{out}");
    let session = cycle.ledger().lines[0].session;
    let ranges = [0, 1, 2, 3].map(|at| [FIRST + at * 4096, FIRST + (at + 1) * 4096]);
    let expected = json!({
        "form": 1, "run": RUN, "cycle": CYCLE, "ordinal": 1, "started": digest(cycle.dir()),
        "session": session, "ask": 1,
        "extents": ranges, "first": 1, "together": true, "ended": null,
    });
    assert_eq!(tagged(&out, "PENDING"), Some(expected));
    let (looks, short) = (looks.load(Ordering::Acquire), short.load(Ordering::Acquire));
    assert!(looks > 100, "{looks} looks at the device");
    assert_eq!(
        short, 0,
        "looks that found another count than four writes out"
    );
    let ended = standing(&cycle.setup).unwrap()["ended"].clone();
    let submitted = ended["submitted"].as_u64().unwrap();
    let landed = submitted - ended["outstanding"].as_u64().unwrap();
    assert_eq!(
        ended["terminals"],
        json!([{"status": {"kernel": 4096}, "count": landed}]),
        "{ended}"
    );
    for extent in 0..EXTENTS {
        let word = &unit(&rig, extent)[..32];
        assert_eq!(&word[..8], b"pending\0", "extent {extent}");
        let sequence = u64::from_le_bytes(word[24..].try_into().unwrap());
        assert!((1..=submitted).contains(&sequence), "{extent}: {sequence}");
    }
    let bound = shape().bytes as usize;
    let above = rig.media.borrow()[bound..].to_vec();
    assert_eq!(above, vec![0; UNIT], "the device's unit at the bound");
    assert_eq!(free(&arena), whole, "behind the driver's stop");
    let copy = copy.take().expect("the device's control");
    assert_eq!(copy.held().len(), 0, "no write can still read a buffer");
    assert!(ended["outstanding"].as_u64() > Some(0), "{ended}");
}

/// Behind a stop that the rig cannot prove, the buffer of each write with no terminal stays out of its pool. An
/// adapter that gave the kept buffers back behind any stop would lend memory that the device may still read.
#[test]
fn the_buffer_of_an_unended_write_stays_out_of_its_pool_behind_an_unproven_stop() {
    let cycle = Cycle::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let whole = free(&arena);
    let (mut rig, mut doubled) = (roomy(&arena), Doubled::unproven_at_stop());
    let commands = |_: &AtomicBool| {
        assert_eq!(fill(&cycle.exercise, &OWN), (0, String::new()));
        ran(&cycle.exercise)
    };
    let rigs = (&mut rig, &mut doubled);
    let (tenured, (exit, out), _) = tenure_over(&cycle, rigs, (1, &OWN), untouched(), commands);
    assert_eq!(exit, 0, "{out}");
    assert!(
        matches!(tenured.stopped, Stopped::Unproven(_)),
        "{tenured:?}"
    );
    let ended = standing(&cycle.setup).unwrap()["ended"].clone();
    let outstanding = ended["outstanding"].as_u64().unwrap();
    assert!(outstanding > 0, "{ended}");
    assert_eq!(u64::from(whole - free(&arena)), outstanding);
}

/// A record is visible behind its rename also where the sync of its directory then fails. The disk publishes nothing
/// behind that failure, so the record of a running stream stands past the hand-back and the tenure's end tells of it.
/// A disk that took the visible record for a confirmed one would replace it at the hand-back.
#[test]
fn a_record_whose_directory_sync_failed_is_the_disk_s_last() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let inner = Handle::default();
    let (desk, worker) = laid(arms(&setup, 0));
    let failing = [(RecordStep::DirectorySync, Scripted::Errno(libc::EIO))];
    std::thread::spawn(move || scripted_run(&failing, |_| {}, || worker.serve()));
    let mut disk = Recorder::new(
        inner,
        gate_fixture::own(),
        Rc::clone(&desk),
        &arena,
        Kept::default(),
    );
    asks(&setup.state, 1, Act::Pending);
    passed(&mut disk);
    turn(&desk);
    picked(&mut disk, 8);
    turn(&desk);
    let record = standing(&setup).unwrap();
    assert_eq!(
        (&record["ask"], &record["ended"]),
        (&json!(1), &Value::Null)
    );
    drop(disk.returned());
    assert_eq!(standing(&setup), Some(record));
    assert!(desk.borrow().unconfirmed);
}

/// A disk that cannot confirm a record says so in its tenure's end, so the owner publishes no clean one. The disk
/// publishes nothing behind the failure: where its first record failed, the name stays empty once the entry that
/// stood there is gone, and a disk that went on would leave its closing record there. The entry that failed the
/// closing record stays. Nothing reaches the worker behind the record that failed, a look as little as a record.
/// The failure ends the stream as well: the device takes no write of the disk behind it. A disk that read the
/// failure for the tenure's end alone would go on writing its extents under a record that it could not confirm.
#[test]
fn a_tenure_whose_disk_confirms_no_record_ends_with_that_cause() {
    for first in [true, false] {
        let cycle = Cycle::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, mut doubled) = (roomy(&arena), Doubled::new());
        let (dir, exercise) = (cycle.dir(), &cycle.exercise);
        let record = dir.join("cell-pending.1");
        let reached = noting();
        // The services of the device that came behind the one that first saw the failure, and the writes of the disk
        // that the device took since that one. A write is pending at the service ahead of the tick that executes it.
        let (behind, written) = (
            &*Box::leak(Box::new(AtomicU64::new(0))),
            &*Box::leak(Box::new(AtomicU64::new(0))),
        );
        let (mut failed, mut newest) = (false, None::<u64>);
        let device: Device = Box::new(move |control| {
            let seen = failed;
            failed |= TURNS
                .with_borrow(|desk| desk.as_ref().is_some_and(|desk| desk.borrow().unconfirmed));
            let taken = control.held().into_iter().filter(|held| own(held.token));
            let ordinals = taken.map(|held| held.ordinal);
            let fresh: Vec<u64> = ordinals.filter(|ordinal| Some(*ordinal) > newest).collect();
            newest = newest.max(fresh.iter().copied().max());
            if seen {
                behind.fetch_add(1, Ordering::AcqRel);
                written.fetch_add(fresh.len() as u64, Ordering::AcqRel);
            }
        });
        let commands = |_: &AtomicBool| {
            assert_eq!(fill(exercise, &OWN), (0, String::new()));
            if first {
                std::fs::create_dir(&record).unwrap();
                let (open, _) = opening(dir, 1, &exercise.base).unwrap().unwrap();
                asks_as(dir, 1, open.session.unwrap(), Act::Pending);
                let begun = std::time::Instant::now();
                while behind.load(Ordering::Acquire) <= 100
                    && begun.elapsed() < Duration::from_secs(20)
                {
                    std::thread::sleep(Duration::from_millis(1));
                }
                std::fs::remove_dir(&record).unwrap();
                return 1;
            }
            let (exit, out) = ran(exercise);
            assert_eq!(exit, 0, "{out}");
            // The record can be read behind its rename, ahead of the worker's own look at its name. The next look for an
            // ask reaches the worker only behind the answer to the record.
            let begun = std::time::Instant::now();
            while reached.lock().unwrap().last() == Some(&RECORD)
                && begun.elapsed() < Duration::from_secs(20)
            {
                std::thread::sleep(Duration::from_millis(1));
            }
            std::fs::remove_file(&record).unwrap();
            std::fs::create_dir(&record).unwrap();
            exit
        };
        let rigs = (&mut rig, &mut doubled);
        let (tenured, _, _) = tenure_over(&cycle, rigs, (1, &OWN), device, commands);
        assert_eq!(
            (&tenured.stopped, tenured.ended.as_deref()),
            (&Stopped::Clean, Some("takeover-record")),
            "{first}: {tenured:?}"
        );
        assert_eq!(record.exists(), !first, "{first}");
        let (behind, written) = (
            behind.load(Ordering::Acquire),
            written.load(Ordering::Acquire),
        );
        assert!(
            !first || behind > 100,
            "{behind} services of the device behind the failure"
        );
        assert_eq!(
            written, 0,
            "{first}: writes of the disk that the device took behind the failure"
        );
        let reached = reached.lock().unwrap();
        let records = reached.iter().filter(|piece| **piece == RECORD).count();
        let last = reached.last().copied();
        assert_eq!((records, last), (2 - usize::from(first), Some(RECORD)));
    }
}

const RECORD: &str = "record";

/// Notes each piece that reaches the worker of this thread's next armed tenure.
fn noting() -> Arc<Mutex<Vec<&'static str>>> {
    let reached = Arc::<Mutex<Vec<_>>>::default();
    let notes = Arc::clone(&reached);
    AHEAD.set(Some(Box::new(move |piece| {
        let word = match piece {
            Piece::Look { .. } => "look",
            Piece::Record { .. } => RECORD,
        };
        notes.lock().unwrap().push(word);
    })));
    reached
}

/// A stop of the driver that the rig cuts short ends the tenure as unfinished, with the driver gone: no write of the
/// disk is left to the device's queue by then, and every buffer is back in its pool. A rig that dropped its driver
/// with the disk's writes pending could still read a buffer that the pool lent again.
#[test]
fn a_stop_that_ends_unfinished_leaves_the_device_no_write_of_the_disk() {
    let cycle = Cycle::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let whole = free(&arena);
    let (mut rig, mut doubled) = (roomy(&arena), Doubled::new());
    rig.stop_refuses = true;
    let copy = Rc::new(RefCell::new(None::<SimControl>));
    let copied = Rc::clone(&copy);
    let device: Device = Box::new(move |control| *copied.borrow_mut() = Some(control.clone()));
    let commands = |_: &AtomicBool| {
        assert_eq!(fill(&cycle.exercise, &OWN), (0, String::new()));
        ran(&cycle.exercise)
    };
    let rigs = (&mut rig, &mut doubled);
    let (tenured, (exit, out), _) = tenure_over(&cycle, rigs, (1, &OWN), device, commands);
    assert_eq!(exit, 0, "{out}");
    let unfinished = Stopped::Unfinished("stop-driver".to_owned());
    assert_eq!(tenured.stopped, unfinished, "{tenured:?}");
    let ended = standing(&cycle.setup).unwrap()["ended"].clone();
    assert!(ended["outstanding"].as_u64() > Some(0), "{ended}");
    let copy = copy.take().expect("the device's control");
    assert_eq!((copy.held().len(), free(&arena)), (0, whole));
}

/// A tenure that ended with another cause keeps it beside a record that its disk could not confirm, and the owner tells
/// of the record: an owner that told nothing would leave the lost counts to be missed. The device is lost under the
/// stream, and the closing record finds a directory at its name.
#[test]
fn a_tenure_that_ended_with_another_cause_keeps_it_and_tells_of_the_unconfirmed_record() {
    // The child writes the cell's lines to its own descriptors, so its standard error holds what was told.
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::takeover::disk_tests::a_tenure_that_ended_with_another_cause_keeps_it_and_tells_of_the_unconfirmed_record",
        Duration::from_secs(120),
        || {
            let cycle = Cycle::new();
            let arena = shape().arena(TestPlatform::heap(4096));
            let (mut rig, mut doubled) = (roomy(&arena), Doubled::new());
            let gone = &*Box::leak(Box::new(AtomicBool::new(false)));
            let device: Device = Box::new(|control| {
                if gone.load(Ordering::Acquire) {
                    control.set_gone();
                }
            });
            let record = cycle.dir().join("cell-pending.1");
            let commands = |_: &AtomicBool| {
                assert_eq!(fill(&cycle.exercise, &OWN), (0, String::new()));
                let (exit, out) = ran(&cycle.exercise);
                assert_eq!(exit, 0, "{out}");
                std::fs::remove_file(&record).unwrap();
                std::fs::create_dir(&record).unwrap();
                gone.store(true, Ordering::Release);
                std::thread::sleep(Duration::from_millis(500));
            };
            let rigs = (&mut rig, &mut doubled);
            let (tenured, told) =
                captured_undeferred(|| tenure_over(&cycle, rigs, (1, &OWN), device, commands).0);
            let cause = tenured.unwrap().ended.unwrap();
            assert!(!cause.contains("takeover-record"), "{cause}");
            let line = format!(
                "cell: takeover-record: the tenure ended with \"{cause}\", and its disk could not confirm a record\n"
            );
            assert!(told.contains(&line), "{told:?}");
        },
    );
}

/// An unarmed tenure starts no worker: the hook that a worker takes with it stays in its place, and no piece reaches one.
#[test]
fn a_tenure_with_no_form_answers_no_ask_and_no_tenure_writes_a_named_extent_unasked() {
    for (given, asked) in [(Given::default(), true), (OWN, false)] {
        let cycle = Cycle::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, mut doubled) = (roomy(&arena), Doubled::new());
        let dir = cycle.dir();
        let commands = |_: &AtomicBool| {
            if asked {
                asks(dir, 1, Act::Pending);
            }
            let filled = fill(&cycle.exercise, &given);
            std::thread::sleep(Duration::from_millis(50));
            filled
        };
        let rigs = (&mut rig, &mut doubled);
        let start = (1, &given);
        let reached = noting();
        let (tenured, filled, _) = tenure_over(&cycle, rigs, start, untouched(), commands);
        let (left, pieces) = (AHEAD.take().is_some(), reached.lock().unwrap().len());
        assert_eq!((left, pieces == 0), (asked, asked), "{pieces} pieces");
        assert_eq!(filled, (0, String::new()), "{tenured:?}");
        assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
        assert_eq!(standing(&cycle.setup), None);
        for extent in 0..EXTENTS {
            assert_eq!(unit(&rig, extent), vec![0; UNIT], "extent {extent}");
        }
    }
}

#[test]
fn an_armed_start_is_refused_over_a_driver_with_no_room_for_the_disk_s_writes() {
    // A queue one slot short, and a shape that ends one unit above the first named extent.
    for (grant, ends, code) in [
        (11, FIRST, "takeover-depth"),
        (12, FIRST + 4096, "takeover-bound"),
    ] {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, doubled) = (roomy(&arena), Doubled::new());
        rig.grant = Some(grant);
        let registry = Rc::clone(&doubled.registry);
        let armed = Armed {
            ends,
            ..arms(&setup, 0)
        };
        std::fs::remove_file(setup.state.join("cell-open.1")).unwrap();
        let by = By(&setup, Run::of(1));
        let tenured = super::tenured(&mut rig, doubled, Arming::Plain, by, Some(armed)).0;
        assert_eq!(
            (tenured.open, tenured.code.as_str(), &tenured.stopped),
            (Opened::Refused, code, &Stopped::Clean),
            "{tenured:?}"
        );
        assert_eq!(rig.stops, 1);
        assert!(registry.borrow().log.is_empty(), "no fence command");
    }
}
