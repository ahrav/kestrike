//! One hand-written history of a deposed tenure whose commands precede its successor's fence, with a sibling whose
//! window is empty, a control whose held write lands and a control whose takeover record lacks the deposed tenure's
//! suffix, each run from a root.
//!
//! The agreed property is the outcome of the run `run-deposedWrites` of the preservation model (`quint/preserve.qnt`),
//! which the case `preserve-run-deposedWrites` checks. After the takeover's compare-and-swap the deposed tenure
//! invalidates, fills and captures, its Publish fails on the record's version, and after the successor's fence its
//! fill attempt has ended. The history carries the part of that outcome which production code decides: an operation
//! that fails leaves unchanged the checkpoint the store names, and a recovery serves no byte of an object invalidated
//! ahead of the fence. [`World::judged`] judges it through the history oracle's and the ownership monitor's standing
//! rules.
//!
//! The history, as states of its procedure ([`run`]):
//!
//! 1. A single-shard world of four objects whose record names the seeded checkpoint. C takes it over, serves and
//!    reads every object.
//! 2. The reconciler's fresh-host steps name D standby. C's production serving duties are built as the
//!    `alarm_histories` tenure's are ([`capturing_duties`]), over a store client that records its requests, with a
//!    view period longer than the window and a capture policy whose time ceiling falls inside it. C turns until its
//!    journal is open; the open's one view followed the designation. The record's version, the named slot's bytes
//!    and the bytes of C's recorded suffix are noted.
//! 3. D's takeover runs over a device that runs the window before it forwards the preempt ([`Windowed`]), so the
//!    takeover's compare-and-swap has committed and C still holds the reservation. In the window C (a) takes an
//!    INVALIDATE of one object and turns until its duties acknowledge it; (b) turns until its capture pass has
//!    written and read back its units and its Publish is refused, so the duties count one pass abandoned; (c) as its
//!    last act receives a fill of the invalidated key at the next cache version, whose one write is submitted and
//!    stays unexecuted at the device, with no turn after it.
//! 4. The preempt and the fence. C is stepped without its duties: the held write completes with Reservation Conflict
//!    and moves no byte, and C's authority withdraws on the conflict.
//! 5. D loads from the named slot and reads every object; the invalidated object misses.
//! 6. The history is judged and passes.
//!
//! What the history adds, in three parts, and what each rests on:
//!
//! - The deposed tenure's own capture pass, turned by its duties, sends its Publish at the version its duties hold as
//!   their read, which D's takeover moved, and the Publish is refused. This rests on the store's exact-version
//!   condition alone, which the store double decides here. The history reads the Publish's expected version, the
//!   unmoved record and one abandoned pass, and no reply of the store, so the refusal is inferred from those three
//!   readings. The refusal of a Publish on a stale version as one step
//!   belongs to the record `store-named-checkpoint-slots`; this history claims the composition around it.
//! - The units of the slot the store names keep their bytes while that pass writes its rows, read as three images
//!   of the slot: at step 2, at the window's end behind C's commands, and after D's load. This rests on the
//!   possibly named set and on no fence premise.
//! - D's load from the named slot is the model's recovered set, the named cut less the invalidated object, and the
//!   held write lands nothing. Among the units of the checkpoint slots, D's device reads those of the named
//!   checkpoint alone. The harness runs C's INVALIDATE and capture commands before D's fence in both the witness
//!   and the control; the Reservation Conflict script stands in for END-foreign for the held write, which reaches
//!   its terminal without moving a byte. The harness supplies that premise, which the next paragraph states, and
//!   no test establishes it.
//!
//! The fence premise is END-foreign: a successor's preempt ends a command that another host's registration
//! submitted before it. It is named for the one write C submitted ahead of D's preempt and the device had not
//! executed when the fence landed. The history supplies that end by the harness's Reservation Conflict script
//! ([`device_round`]), which completes a command the device has not executed with Reservation Conflict once the
//! takeover's preempt removed the tenure's registration. The parent module documents the script for a command
//! issued after the preempt, and this history is the one exception to its sentence that a stepped tenure holds no
//! waiting command at a takeover's preempt. The simulated device draws no line between a write submitted ahead of
//! the preempt and not yet executed and a write issued behind it: the device counts the write accepted at its
//! submit, and C takes no turn between the submit and the fence, so its next
//! `Commands` step follows D's `Fenced` step and the ownership monitor records the held write as accepted after the
//! fence. The script's terminal is the Reservation Conflict status, so the history reads C's withdrawal on a conflict
//! and not on the status of a command that a Preempt-and-Abort aborted. The control clears the script for that write.
//! Neither run establishes END-foreign. END-self is an external premise of the preservation model's END; this history
//! runs no in-tenure barrier, which [`run`] asserts on C's reservation commands, and neither relies on nor
//! establishes it. NEW-EXCLUSION is the premise of the successor's fence for a command issued behind it, and C issues
//! no command behind the fence, which [`run`] asserts on the count of medium submissions C's driver keeps, admitted
//! or refused, across C's [`BEHIND`] steps there, so this history does not exercise it.
//!
//! The model's run takes the fill ahead of the capture. The history takes the held write last: the ownership rule
//! passes a write the monitor saw accepted before the fence, and the control needs one it did not. The order changes
//! what the capture and the recovery meet. In the model the fill's payload is on the media and the capture stages a
//! row of it in its unnamed slot; the recovery reads the named cut and excludes the invalidated payload, and the
//! run then probes the landing of the fill's write. Here the fill's write is still waiting at D's fence and C's next
//! device round completes it with no byte moved, C's stage holds no row of the invalidated key, and the write has
//! its terminal before D loads. The pass's start seals the INVALIDATE's removal record into C's suffix, which lands
//! ahead of the fence and which D replays, so D's miss does not tell that replay from the fenced coverage. Two
//! readings of [`run`] stand beside the miss. The first reads the recorded range and its bytes ahead of D's attach:
//! the record D takes over holds C's suffix as step 2 noted it, with its cut at or below the suffix's start, and the
//! suffix holds on the media its bytes of step 2 with the block of the removal record in its first block. The
//! second reads the count of entries D's warm load omitted, which is zero: an entry that the replay removed never
//! reaches the coverage's omission.
//!
//! The sibling runs the procedure with an empty window, under one root, since no draw changes a run whose window
//! holds no command: D serves all four objects, and C sent no refused write of the shard record. The control runs
//! the history with the Reservation Conflict script cleared for the held write, as the standing no-fence control
//! clears it: the write lands after the fence, and the judgment fails "a deposed tenure's medium command, accepted
//! after its successor's fence, succeeded". A second control runs the history over a store that commits the
//! takeover's write without C's suffix, the version and the checkpoint of that write kept ([`Dropping`]): D's
//! takeover refuses that store at its last shard read, whose record's suffixes do not extend the ones its write
//! committed (LAST-READ-JUDGED in `failover::takeover`), ahead of [`run`]'s own reading of the record D takes over.
//! The history, its sibling and the first control reach that reading, with its comparison against the suffix
//! noted at step 2, and pass it; no control makes it fail, since a takeover refuses a store that commits another
//! record than its write.
//!
//! A root draws the invalidated object and the rounds between the window's commands ([`Drawn`]). [`ROOTS`] pins
//! three, and a failure names its root ([`Rooted`]). The history's test runs its first pinned root twice and requires
//! an equal recorded history and equal ownership steps. The history is written by hand and binds no trace, model digest
//! or registry entry, so it carries no trace-replay credit. Its class is a simulation result under its roots. Test
//! builds alone construct the host gate (HOST-GATE in `host`), so the duties that turn C's pass run in no deployed
//! binary.

use super::*;
use crate::failover::identity::Exhid;
use crate::failover::records::FIRST_SLOT_UNIT;
use crate::failover::records::Suffix as Recorded;
use crate::failover::records::{Ancestry, Namespace};
use crate::failover::report::Captures;
use crate::failover::restart::{Driver, Failed};
use crate::failover::serving::State;
use crate::failover::takeover::Device;
use crate::host::duties::capture_tests::policy_bounded;
use crate::host::duties::{Open, Periods};
use crate::storage::device::sim::Captured;
use crate::storage::seeded::SplitMix64;
use crate::storage::store::sim::{MemLog, Recorder, Request};
use crate::storage::store::{Item, Key, Unavailable, Write};
use crate::storage::warm_sim::{block_unit, invalidation_of, layout, suffix_block};
use crate::storage::{AuthorityRefusal, LineagePreempt, WritableFill};

/// The roots the history is pinned under. Each draws another object, and the last draws the earliest time ceiling
/// beside the longest wait ahead of the INVALIDATE, the draw that leaves the pass the least room behind it; the
/// history's test asserts both.
const ROOTS: [u64; 3] = [4, 6, 16];
/// The objects the seeded checkpoint holds.
const OBJECTS: u8 = 4;
/// The exclusive bound of each drawn count of rounds.
const WAIT: u64 = 4;
/// The rounds from the build of C's duties to the earliest time ceiling a root draws. The open's turns, the longest
/// drawn wait ahead of the INVALIDATE and the hold that removes its entry end inside them, so the pass walks the
/// index behind that removal under every root; [`published`] asserts that order on the cut the pass staged.
const CEILING: u64 = 12;
/// The view period of C's duties, in rounds: longer than the window under every root, so C's last view is the one
/// of its open and still reads C's own tenure when the pass submits its Publish.
const VIEW: u64 = 256;
/// The turns a wait for a state of C's duties may take.
const TURNS: u64 = 64;
/// The rounds C is stepped behind D's fence.
const BEHIND: u64 = 4;

/// What a root draws: the object C invalidates and the rounds between the window's commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Drawn {
    object: u8,
    /// The rounds C turns in the window ahead of its INVALIDATE.
    ahead: u64,
    /// The rounds from the build of C's duties to the capture policy's time ceiling, where the pass becomes due.
    ceiling: u64,
    /// The rounds C turns between the refused Publish and the fill.
    between: u64,
}

impl Drawn {
    /// What `root` draws, each value from one stream in a fixed order.
    fn under(root: u64) -> Self {
        let mut stream = SplitMix64::new(root);
        Self {
            object: 1 + stream.below(u64::from(OBJECTS)) as u8,
            ahead: stream.below(WAIT),
            ceiling: CEILING + stream.below(WAIT),
            between: stream.below(WAIT),
        }
    }
}

/// Prints the root of a run whose thread unwinds, so a failure of any assertion under the root names it. Each test
/// holds one for the whole of a root's run and judgment.
struct Rooted(u64);

impl Drop for Rooted {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("the history failed under root {}", self.0);
        }
    }
}

/// What C does between D's takeover write and D's preempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Window {
    /// Nothing: C takes no turn.
    Empty,
    /// C's INVALIDATE, capture pass and held fill write, which the harness's Reservation Conflict script ends.
    Fenced,
    /// The same commands with that script cleared for the held write.
    Unfenced,
}

/// A takeover's device that runs `window` before it forwards the preempt to `card`: the window lies behind the
/// takeover's compare-and-swap, which precedes every device call (CAS-BEFORE-DEVICE), and ahead of the fence.
struct Windowed<'a> {
    card: Card,
    window: &'a mut dyn FnMut(),
}

impl Device for Windowed<'_> {
    fn start(&mut self) -> Result<(), Driver> {
        Device::start(&mut self.card)
    }

    fn ready(&mut self) -> Result<(), Failed> {
        Device::ready(&mut self.card)
    }

    fn set_host_id(&mut self, exhid: Exhid) -> Result<(), Failed> {
        Device::set_host_id(&mut self.card, exhid)
    }

    fn report(&mut self) -> Result<Vec<u8>, Failed> {
        Device::report(&mut self.card)
    }

    fn register(&mut self, own: Pair) -> Result<(), Failed> {
        Device::register(&mut self.card, own)
    }

    fn preempt(&mut self, preempt: LineagePreempt) -> Result<(), Failed> {
        (self.window)();
        Device::preempt(&mut self.card, preempt)
    }
}

/// What the record of D's takeover holds of C's suffix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Carried {
    /// The suffix as the takeover read it.
    Whole,
    /// No entry of it: the plant of the record's control ([`Dropping`]).
    Dropped,
}

/// The world's store with one planted defect, for the takeover that writes through it: each shard-record write
/// commits without the suffix of `session`. The write keeps its expected version and every other member of its
/// record, so the record it leaves has the version and the checkpoint of the takeover's own write.
struct Dropping {
    store: Shared,
    session: Option<u64>,
}

impl Store for Dropping {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.store.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> crate::storage::store::Outcome {
        let (Some(session), Key::Shard(_), Write::Exact { expect, value }) =
            (self.session, key, write)
        else {
            return self.store.write(key, write);
        };
        let record = ShardRecord::decode(value).expect("a shard record that decodes");
        let kept: Vec<Recorded> = (record.ancestry.as_slice().iter().copied())
            .filter(|suffix| suffix.session != session)
            .collect();
        let ancestry = Ancestry::new(&kept).expect("a shorter ancestry");
        let planted = Write::Exact {
            expect: *expect,
            value: ShardRecord { ancestry, ..record }.encode(),
        };
        self.store.write(key, &planted)
    }

    fn namespace(&self) -> Namespace {
        self.store.namespace()
    }
}

/// `host`'s takeover of the record as it stands, as [`World::takeover`] runs it, with `window` run between the
/// takeover's compare-and-swap and its preempt. Its store drops the suffix of the session `dropped` from the
/// takeover's write, where one is given ([`Dropping`]). The takeover must succeed; its tenure's `Fenced` step is
/// emitted. Over a store that drops a suffix the takeover's refusal is first held to its place and its hint: its
/// device log ends with the preempt and Report #2, so the refusal is its last shard read's and not the tenure
/// read's ahead of the preempt, and it names the takeover's own tenure, so the next step is the same-host restart.
fn takeover_around(
    world: &mut World,
    (host, dropped): (Host, Option<u64>),
    mut window: impl FnMut(&mut World),
) -> Restarted {
    let (card, local) = world.host(host);
    super::fence_ahead(&world.records, world.shard, host);
    let path = takeover_of(&world.records, host);
    let read = {
        let store = world.records.0.borrow();
        let item = (store.current(&Key::Shard(world.shard))).expect("a stored shard record");
        ShardRecord::decode(&item.value).expect("a shard record that decodes")
    };
    let store = Dropping {
        store: world.records.clone(),
        session: dropped,
    };
    let mut client =
        StoreClient::open(store, MemLog::default()).expect("the takeover's store client");
    let (taken, log) = {
        let mut window = || window(world);
        let mut device = Windowed {
            card,
            window: &mut window,
        };
        let taken = path.run(&mut client, &local, &mut device);
        (taken, device.card.log)
    };
    if let (Some(_), Err(refused)) = (dropped, &taken) {
        assert!(
            log.ends_with(&["preempt", "report"]),
            "the refusal follows the takeover's preempt and Report #2: {log:?}"
        );
        let own = crate::failover::retire::Target {
            owner: host,
            attempts: read.attempts + 1,
            ..crate::failover::retire::Target::of(&read)
        };
        assert_eq!(
            refused.recovery,
            Some(own),
            "the refusal names the takeover's own tenure"
        );
    }
    let taken = taken.expect("the takeover around the window");
    world.fence(&taken);
    taken
}

/// The bytes of the units of checkpoint slot `slot` on the world's media.
fn slot_bytes(world: &World, slot: u32) -> Vec<u8> {
    let units = layout().slot_units;
    let first = FIRST_SLOT_UNIT as u32 + slot * units;
    (first..first + units)
        .flat_map(|unit| world.unit(unit))
        .collect()
}

/// The units of the checkpoint slots that `device` accepted a read of. A read counts each unit its range touches,
/// so a reading of one slot's units is no reading of another's.
fn slot_units_read(device: &SimControl) -> BTreeSet<u32> {
    let first = FIRST_SLOT_UNIT as u32;
    let slots = first..first + layout().slots * layout().slot_units;
    let capture = device.capture();
    assert!(!capture.overflow, "the capture holds every read");
    let mut units = BTreeSet::new();
    for event in &capture.events {
        let Captured::Submitted {
            operation: Operation::Read,
            device,
            ..
        } = event
        else {
            continue;
        };
        let start = (device.start() / IO_UNIT as u64) as u32;
        let end = (device.end().div_ceil(IO_UNIT as u64)) as u32;
        units.extend((start..end).filter(|unit| slots.contains(unit)));
    }
    units
}

/// The cut of the shard record as it stands and the suffix it holds for `tenure`'s session, read without a store
/// request.
fn recorded_suffix(world: &World, tenure: Tenure) -> (u64, Option<Recorded>) {
    let store = world.records.0.borrow();
    let item = (store.current(&Key::Shard(world.shard))).expect("a stored shard record");
    let record = ShardRecord::decode(&item.value).expect("a shard record that decodes");
    let suffixes = record.ancestry.as_slice().iter();
    let own = suffixes
        .rev()
        .find(|suffix| tenure_of(suffix.session) == tenure);
    (record.cut, own.copied())
}

/// The bytes of the delta blocks of `suffix` on the world's media, in LSN order.
fn suffix_bytes(world: &World, suffix: &Recorded) -> Vec<u8> {
    (suffix.start..suffix.end)
        .flat_map(|lsn| world.unit(block_unit(lsn)))
        .collect()
}

/// The writes of `shard`'s record among `sent`, in order: the version each expects and the checkpoint its record
/// names. Every write of a shard record among them targets `shard` and is an exact-version write.
fn shard_writes(
    sent: &[Request],
    shard: crate::net::ownership::Shard,
) -> Vec<(u64, Option<NamedCheckpoint>)> {
    let written = |request: &Request| match request {
        Request::Write(Key::Shard(of), write) => {
            let Write::Exact { expect, value } = write else {
                panic!("C creates no shard record: {request:?}");
            };
            assert_eq!(*of, shard, "C writes the record of its own shard alone");
            let record = ShardRecord::decode(value).expect("a shard record that decodes");
            Some((expect.get(), record.checkpoint))
        }
        _ => None,
    };
    sent.iter().filter_map(written).collect()
}

/// What step 2 notes ahead of the window.
struct Noted {
    /// The shard record's store version, the one C's duties hold as their read.
    version: u64,
    /// The bytes of the named slot's units on the media.
    slot: Vec<u8>,
    /// The suffix the record holds for C's session, with the bytes of its blocks on the media.
    suffix: (Recorded, Vec<u8>),
    /// The medium reads C's device had accepted.
    reads: usize,
}

/// Tenure C under its production serving duties and their capture policy, whose store client records every request
/// it sends.
struct Capturing<'a, 'w> {
    c: &'a mut Serving<'w>,
    duties: crate::host::Duties<'w, Recorder, MemLog, TestPlatform>,
    sent: Recorder,
}

impl<'a, 'w> Capturing<'a, 'w> {
    /// C's duties over `world`'s store, built at C's current round: a view every [`VIEW`] rounds and a capture
    /// policy whose time ceiling lies `ceiling` rounds ahead.
    fn over(world: &World, c: &'a mut Serving<'w>, ceiling: u64) -> Self {
        let sent = Recorder::new(&world.records);
        let client = StoreClient::open(sent.clone(), MemLog::default());
        let view_us = VIEW * ROUND_US;
        let periods = Periods::new(&world.bounds, view_us, view_us, (1, ROUND_US));
        // `policy_bounded` builds the policy at time zero of the turn clock, so its ceiling is a time on that clock.
        let ceiling_ns = (c.time() + ceiling * ROUND_US) * 1_000;
        let duties = capturing_duties(
            c,
            c_host(),
            client.expect("the duties' store client"),
            (
                periods.expect("periods the world's bounds admit"),
                policy_bounded(ceiling_ns, 1 << 12),
            ),
        );
        Self { c, duties, sent }
    }

    /// One round of C, then the turn of its duties.
    fn turn(&mut self) {
        let now = self.c.step();
        let exit = self.duties.turn(&mut self.c.owner, now);
        assert_eq!(exit, None, "C's duties keep the tenure serving");
    }

    /// Turns C until `reached` holds after a turn.
    fn turn_until(&mut self, what: &str, reached: impl Fn(&Self) -> bool) {
        for _ in 0..TURNS {
            self.turn();
            if reached(self) {
                return;
            }
        }
        panic!("C's duties did not reach {what} in {TURNS} turns");
    }

    /// Step 2: C turns until its duties' open ended with its journal open, and what stands then is noted. The
    /// open's one view read the record the designation wrote, and its Confirm and Open each committed, so the
    /// duties hold the record's current version as their read.
    fn open(&mut self, world: &World) -> Noted {
        self.turn_until("an open journal", |capturing| {
            let journal = capturing.c.storage.with_suffix(|log| log.is_open());
            capturing.duties.open() == Open::Opened && journal == Ok(true)
        });
        let sent = self.sent.take();
        let views = (sent.iter()).filter(|request| matches!(request, Request::Read(Key::Shard(_))));
        assert_eq!(views.count(), 1, "one view followed the designation");
        let version = world.record_version();
        let expected: Vec<u64> = (shard_writes(&sent, world.shard).iter())
            .map(|(expect, _)| *expect)
            .collect();
        assert_eq!(
            expected,
            [version - 2, version - 1],
            "the open's Confirm and Open each committed"
        );
        self.c.idle_device();
        let (_, suffix) = recorded_suffix(world, self.c.tenure);
        let suffix = suffix.expect("the record holds C's suffix once its journal is open");
        Noted {
            version,
            slot: slot_bytes(world, world.a.named.slot),
            suffix: (suffix, suffix_bytes(world, &suffix)),
            reads: self.c.control.accepted(Operation::Read),
        }
    }

    /// Step 3: the window's commands, with the drawn rounds between them. C takes an INVALIDATE of the drawn object
    /// and turns until its duties acknowledge it, which the history records; turns until its capture pass ended,
    /// abandoned on its refused Publish, with the record as the window found it; and receives a fill of the
    /// invalidated key at the next cache version, whose one write is submitted and stays unexecuted at the device.
    /// Returns that fill. No turn follows.
    fn commands(&mut self, world: &mut World, drawn: Drawn) -> WritableFill<'w, 'w, TestPlatform> {
        let record = (world.record_version(), world.checkpoint_named());
        for _ in 0..drawn.ahead {
            self.turn();
        }
        let key = object_key(drawn.object);
        let removed = hold(self.c, drawn.object);
        assert_eq!(
            removed,
            Ok(true),
            "the INVALIDATE removes the object's entry"
        );
        self.turn_until("the acknowledgement of C's INVALIDATE", |capturing| {
            let acknowledged = capturing.duties.acknowledged();
            acknowledged.iter().any(|(of, _)| *of == key)
        });
        let tenure = Some(self.c.tenure);
        (world.events).push(Event::Invalidate {
            n: drawn.object,
            tenure,
        });
        // The wait ends on either outcome of the Publish, so a Publish that commits reaches the reading below.
        self.turn_until("the end of its capture pass", |capturing| {
            let abandoned = capturing.duties.captures().abandoned == Some(1);
            abandoned || world.record_version() != record.0
        });
        assert_eq!(
            (world.record_version(), world.checkpoint_named()),
            record,
            "the pass's Publish committed nothing"
        );
        for _ in 0..drawn.between {
            self.turn();
        }
        self.c.idle_device();
        let (metadata, body) = (METADATA as usize, BODY as usize);
        let storage = self.c.storage;
        let next = CacheVersion(1);
        let reserved =
            crate::storage::owner_fixture::reserve_at(storage, &key, next, metadata, body);
        let mut fill = reserved.expect("a reserved fill of the invalidated key");
        let payload = content(drawn.object, SECOND);
        let mut budget = WorkBudget::with_io(0, usize::MAX, usize::MAX);
        let taken = (self.c.owner).receive_fill(&mut fill, &payload, &mut budget);
        assert!(
            matches!(taken, Ok(taken) if taken == payload.len()),
            "the fill takes its bytes: {taken:?}"
        );
        let device = &self.c.control;
        let waiting = (device.pending(), device.ready(Stage::Execute).len());
        assert_eq!(waiting, (1, 1), "the fill's one write waits unexecuted");
        fill
    }

    /// Step 4: C's rounds behind D's fence, without its duties, from the count `submitted` of commands its device
    /// had accepted at the fence. The device completes a held write with Reservation Conflict unless `window`
    /// clears that script. C issues no command in those rounds: its device accepts none, and the count of medium
    /// submissions its driver keeps, admitted or refused, does not move. The media changes only where the script
    /// is cleared. Under the script C's authority withdraws on the conflict.
    fn fenced(&mut self, world: &World, window: Window, submitted: u64) {
        self.c.fence(window != Window::Unfenced);
        let media = world.a.media.borrow().clone();
        // The driver counts each read and write submitted to it ahead of forwarding it, so the count holds a
        // submission its device refuses.
        let calls = self.c.registry.borrow().medium;
        for _ in 0..BEHIND {
            self.c.step();
        }
        let device = &self.c.control;
        let behind = (
            device.pending(),
            accepted_by(device),
            self.c.registry.borrow().medium,
        );
        assert_eq!(
            behind,
            (0, submitted, calls),
            "the held write reached its terminal, and behind the fence C's device accepted no command and its driver \
             counted no medium submission"
        );
        let landed = world.a.media.borrow()[..] != media[..];
        assert_eq!(
            landed,
            window == Window::Unfenced,
            "a byte moves behind the fence only where the script is cleared"
        );
        if window == Window::Fenced {
            let authority = self.c.owner.authority_report();
            assert_eq!(
                (authority.state, authority.refusal),
                (State::Withdrawn, Some(AuthorityRefusal::Conflict)),
                "C withdraws on the conflict"
            );
        }
    }
}

/// Step 6's readings of C's store requests in the window, `sent`: no read, so C's last view precedes the window,
/// and one shard-record write, its Publish, which expects the version of step 2 and names C's staged checkpoint: a
/// checkpoint of C's session, in another slot than the named one, whose units on the media hold the entries C
/// kept behind its INVALIDATE of `object`. The duties count that one pass abandoned and no start refused. Returns
/// the staged checkpoint.
fn published(
    world: &World,
    capturing: &Capturing<'_, '_>,
    noted: &Noted,
    (sent, object): (&[Request], u8),
) -> NamedCheckpoint {
    let viewed = sent
        .iter()
        .any(|request| matches!(request, Request::Read(_)));
    assert!(!viewed, "C's last view precedes the window");
    let writes = shard_writes(sent, world.shard);
    let [(expected, Some(staged))] = writes[..] else {
        panic!("C's one shard-record write in the window names a checkpoint: {writes:?}");
    };
    assert_eq!(
        (expected, tenure_of(staged.session)),
        (noted.version, capturing.c.tenure),
        "the Publish expects the version of step 2 and names a checkpoint of C's session"
    );
    assert_ne!(
        staged.slot, world.a.named.slot,
        "C's stage lies outside the named slot"
    );
    let entries = checkpoint_entries(capturing.c.storage, &world.a.media, (world.shard, staged));
    let mut captured: Vec<[u8; 32]> = entries.iter().map(|entry| entry.key).collect();
    captured.sort_unstable();
    let mut kept: Vec<[u8; 32]> = (1..=OBJECTS)
        .filter(|&n| n != object)
        .map(object_key)
        .collect();
    kept.sort_unstable();
    assert_eq!(
        captured, kept,
        "the staged units hold the entries C kept behind its INVALIDATE"
    );
    let counted = Captures {
        refused: Some(0),
        abandoned: Some(1),
        side_list: false,
    };
    assert_eq!(
        capturing.duties.captures(),
        counted,
        "one pass ended abandoned"
    );
    staged
}

/// Step 6's reading of the recorded steps of tenures `c` and `d`. The last count C's device reported ahead of D's
/// fence is one below `submitted`, its count with the held write, so the held write is the one command first
/// reported behind the fence. Each turn of C behind the fence reports `submitted`. C's INVALIDATE of `object`
/// stands in the history below `fenced_at`, the count of the history's events at D's fence; the harness records
/// it inside the window, so that order is the script's.
fn ahead_of_the_fence(
    world: &World,
    (c, d): (Tenure, Tenure),
    object: u8,
    fenced_at: usize,
    submitted: u64,
) {
    let steps = world.steps.borrow();
    let fenced = |step: &Step| matches!(step, Step::Fenced { tenure, .. } if *tenure == d);
    let fence = steps.list.iter().position(fenced).expect("D's fence");
    let reported = |step: &Step| match step {
        Step::Commands {
            tenure, accepted, ..
        } if *tenure == c => Some(*accepted),
        _ => None,
    };
    let floor = (steps.list[..fence].iter().rev())
        .find_map(reported)
        .expect("a turn of C ahead of D's fence");
    assert_eq!(
        floor + 1,
        submitted,
        "C reports its pass's commands ahead of D's fence and the held write behind it"
    );
    let behind: Vec<u64> = steps.list[fence..].iter().filter_map(reported).collect();
    assert_eq!(
        behind, [submitted; BEHIND as usize],
        "each turn of C behind D's fence reports the held write accepted"
    );
    let invalidated = |event: &Event| match event {
        Event::Invalidate { n, tenure } => (*n, *tenure) == (object, Some(c)),
        _ => false,
    };
    let at = (world.events.iter().position(invalidated)).expect("C's INVALIDATE");
    assert!(at < fenced_at, "C's INVALIDATE precedes D's fence");
}

/// What a run leaves for its test to judge.
struct Ran {
    /// The objects D served, ascending.
    served: Vec<u8>,
    /// The history's verdict ([`World::judged`]).
    judged: Result<Vec<Preserved>, Verdict>,
    /// The oracle history and the ownership steps the run recorded, rendered.
    recorded: (String, String),
}

/// Runs the procedure with the draws `drawn`, with `window` between D's takeover write and its preempt, and with
/// `carried` of C's suffix in the record of D's takeover. It
/// asserts each step's premises and, for a window that holds C's commands, the readings of step 6 ([`published`],
/// [`ahead_of_the_fence`]) and that the write guard checked the held fill's write; for every window, that the
/// store committed the takeover's write alone since step 2, that the record names the seeded checkpoint, that
/// the named slot's units keep their bytes of step 2 at the window's end and after D's load, that the record D
/// takes over holds C's suffix as step 2 noted it, with its cut at or below the suffix's start, that C's recorded
/// suffix holds ahead of D's attach its bytes of step 2, with the block of the INVALIDATE's removal record in its
/// first block where the window holds C's commands, that D's warm load omitted no entry, and that D's device
/// reads no unit of a checkpoint slot but those of the named checkpoint.
fn run(drawn: Drawn, window: Window, carried: Carried) -> Ran {
    let mut world = World::new(OBJECTS, false);
    let seeded = world.a.named;
    let served = serve_taken(&mut world, c_host(), |world, c, _| {
        assert_eq!(c.read_all(world).len(), usize::from(OBJECTS));
        world.designate_fresh();
        // The capture's helpers run on this thread, so a pass takes the same turns in every run.
        let _inline = Inline::set();
        let mut capturing = Capturing::over(world, c, drawn.ceiling);
        let noted = capturing.open(world);
        let mut held = None;
        let dropped = (carried == Carried::Dropped).then_some(noted.suffix.0.session);
        capturing.c.detaches = false;
        let taken = takeover_around(world, (d_host(), dropped), |world| {
            let moved = world.record_version() == noted.version + 2;
            assert!(
                moved && !capturing.c.deposed(),
                "the window lies behind the takeover's write and ahead of its preempt"
            );
            if window != Window::Empty {
                held = Some(capturing.commands(world, drawn));
            }
            assert!(
                slot_bytes(world, seeded.slot) == noted.slot,
                "the named slot's units keep their bytes of step 2 through the window"
            );
        });
        assert!(
            capturing.c.deposed(),
            "D's preempt removed C's registration"
        );
        let fenced_at = world.events.len();
        let sent = capturing.sent.take();
        let submitted = accepted_by(&capturing.c.control);
        let read_back = capturing.c.control.accepted(Operation::Read) - noted.reads;
        capturing.fenced(world, window, submitted);
        // The history keeps the fill across the fence, so it ends no fill whose write the device still holds.
        // The fill ends here, behind that write's terminal and ahead of D's tenure.
        drop(held);
        // C takes no round after this point, so its driver's log holds every reservation command of its tenure,
        // those of its rounds behind the fence included.
        let other = {
            let table = capturing.c.registry.borrow();
            let mut logged = table.log.iter().copied().enumerate();
            logged.find(|(_, command)| !command.is_report())
        };
        assert!(
            other.is_none(),
            "C's reservation commands are its Reports alone, so it ran no in-tenure barrier: the first other \
             command, with its place in the log, is {other:?}"
        );
        // The record D takes over is the store's behind the takeover's write: the takeover reads it once more
        // behind its preempt and builds D's warm source from that read. It holds C's suffix as step 2 noted it,
        // the certified end included, since C certifies nothing in the window.
        assert_eq!(
            (world.record_version(), world.checkpoint_named()),
            (noted.version + 2, Some(seeded)),
            "the record D takes over is at the version of the takeover's write and names the seeded checkpoint"
        );
        let (suffix, mut journal) = noted.suffix.clone();
        let (cut, taken_over) = recorded_suffix(world, capturing.c.tenure);
        assert_eq!(
            taken_over,
            Some(suffix),
            "the record D takes over holds C's suffix as step 2 noted it"
        );
        assert!(
            cut <= suffix.start,
            "the cut of the record D takes over lies at or below the start of C's suffix: {cut}"
        );
        // C's recorded suffix ahead of D's attach: the bytes of step 2, and behind a window that holds C's commands
        // the block of its INVALIDATE's removal record in the suffix's first block.
        if window != Window::Empty {
            let seeded_entry = (world.a.entries.iter())
                .find(|entry| entry.key == object_key(drawn.object))
                .expect("the seeded entry of the drawn object");
            let block = suffix_block(
                suffix.session,
                suffix.start,
                &[invalidation_of(seeded_entry)],
            );
            journal[..IO_UNIT].copy_from_slice(&block);
        }
        assert!(
            suffix_bytes(world, &suffix) == journal,
            "C's recorded suffix holds the removal record of its INVALIDATE and no other new byte"
        );
        let d = tenure_of(taken.session().get());
        let served = serve(world, taken, Source::Named, |world, d, outcome| {
            assert_eq!(outcome, MetadataOutcome::Open, "D's warm load opens");
            assert_eq!(
                d.restores,
                Some(seeded),
                "D's warm source names the seeded checkpoint"
            );
            let first = FIRST_SLOT_UNIT as u32 + seeded.slot * layout().slot_units;
            let named: BTreeSet<u32> = (first..first + seeded.units).collect();
            assert_eq!(
                slot_units_read(&d.control),
                named,
                "D's checkpoint reads are the units of the named checkpoint"
            );
            // The load omits an entry that its conversion meets and the fenced coverage covers. An entry that the
            // replay removed never reaches the coverage's omission.
            assert_eq!(
                d.owner.recovery_report().warm.omitted,
                0,
                "D's warm load omitted no entry"
            );
            let served = d.read_all(world);
            assert_eq!(
                slot_units_read(&d.control),
                named,
                "D's checkpoint reads behind its GETs are the units of the named checkpoint"
            );
            served
        });
        if window == Window::Empty {
            let idle = Captures {
                refused: Some(0),
                abandoned: Some(0),
                side_list: false,
            };
            assert!(
                sent.is_empty() && capturing.duties.captures() == idle,
                "C sent no request in an empty window"
            );
        } else {
            assert!(world.missed(drawn.object), "the invalidated object misses");
            let staged = published(world, &capturing, &noted, (&sent, drawn.object));
            // In the window only the stage's read-backs read C's device: the journal and the fill write.
            assert!(
                read_back >= staged.units as usize,
                "the pass read back each staged unit ahead of D's fence: {read_back}"
            );
            let tenures = (capturing.c.tenure, d);
            ahead_of_the_fence(world, tenures, drawn.object, fenced_at, submitted);
        }
        let record = (world.record_version(), world.checkpoint_named());
        assert_eq!(
            record,
            (noted.version + 2, Some(seeded)),
            "the store committed the fence's write-back and the takeover's write, and the record names the seeded checkpoint"
        );
        assert!(
            slot_bytes(world, seeded.slot) == noted.slot,
            "the named slot's units keep their bytes of step 2"
        );
        served
    });
    assert!(
        window == Window::Empty || world.guarded.checked > 0,
        "the write guard checked the held fill's write"
    );
    let judged = world.judged();
    let history = format!("{:?}", world.history(None));
    let steps = format!("{:?}", world.steps.borrow().list);
    Ran {
        served,
        judged,
        recorded: (history, steps),
    }
}

/// The accounts of a passing run: each tenure's activation number with its retained members and the members it
/// served.
fn accounts(judged: Result<Vec<Preserved>, Verdict>) -> Vec<(u64, u32, u32)> {
    let accounts = judged.unwrap_or_else(|verdict| panic!("{verdict:?}"));
    (accounts.iter())
        .map(|account| (account.tenure.a, account.members, account.served))
        .collect()
}

/// The witness of `run-deposedWrites`. Under each pinned root C invalidates one object, runs its own capture pass
/// and submits a fill between D's takeover write and D's preempt. [`run`] asserts that the pass's Publish was sent
/// at the version D's takeover moved and committed nothing, that the named slot's units hold at the window's end
/// and after D's load the bytes they held at step 2, that the record D takes over holds C's suffix and the suffix
/// the removal record ahead of D's attach, that D's warm load omitted no entry,
/// and that the held write had its terminal behind the fence with no byte moved. D reads the named checkpoint's
/// units alone, recovers the named cut less the invalidated object and serves it whole, and the history passes
/// with C's four members and D's three served. The first pinned root runs twice and records an equal history
/// and equal ownership steps.
#[test]
fn a_deposed_tenures_refused_publish_keeps_the_named_checkpoint_and_slot() {
    let draws = ROOTS.map(Drawn::under);
    let objects: BTreeSet<u8> = draws.iter().map(|drawn| drawn.object).collect();
    let tightest = |drawn: &Drawn| (drawn.ahead, drawn.ceiling) == (WAIT - 1, CEILING);
    assert!(
        objects.len() == ROOTS.len() && draws.last().is_some_and(tightest),
        "each pinned root draws its own object, and the last the earliest ceiling behind the longest wait: {draws:?}"
    );
    for (root, drawn) in ROOTS.into_iter().zip(draws) {
        let _rooted = Rooted(root);
        let ran = run(drawn, Window::Fenced, Carried::Whole);
        let retained: Vec<u8> = (1..=OBJECTS).filter(|&n| n != drawn.object).collect();
        assert_eq!(
            ran.served, retained,
            "D serves the named cut less the invalidated object"
        );
        assert_eq!(accounts(ran.judged), [(10, 4, 4), (12, 3, 3)]);
        if root == ROOTS[0] {
            let again = run(drawn, Window::Fenced, Carried::Whole);
            assert_eq!(
                ran.recorded.0, again.recorded.0,
                "one root replays to an equal history"
            );
            assert_eq!(
                ran.recorded.1, again.recorded.1,
                "one root replays to equal ownership steps"
            );
        }
    }
}

/// The sibling: the same procedure with no command of C in the window, under one root, since no draw changes a
/// run whose window is empty. D serves all four objects, C sent no request after its open, whose two shard-record
/// writes committed, and the history passes with both tenures' four members served.
#[test]
fn a_takeover_whose_window_holds_no_deposed_command_serves_every_object() {
    let root = ROOTS[0];
    let _rooted = Rooted(root);
    let ran = run(Drawn::under(root), Window::Empty, Carried::Whole);
    assert_eq!(ran.served, [1, 2, 3, 4]);
    assert_eq!(accounts(ran.judged), [(10, 4, 4), (12, 4, 4)]);
}

/// The control: the same history with the harness's Reservation Conflict script cleared for the held write. The
/// device executes C's write behind D's fence, [`run`] asserts that the media changed, and the judgment fails the
/// ownership monitor's rule for a deposed tenure's command accepted after its successor's fence. Under the
/// script the write completes with Reservation Conflict and the history passes.
#[test]
fn control_a_held_write_that_lands_behind_the_fence_fails_one_owner_at_a_time() {
    let rule = "a deposed tenure's medium command, accepted after its successor's fence, succeeded";
    for root in ROOTS {
        let _rooted = Rooted(root);
        let ran = run(Drawn::under(root), Window::Unfenced, Carried::Whole);
        assert_eq!(violated(ran.judged), (Obligation::Restart, rule));
    }
}

/// The control of the takeover's record: the history under its first pinned root, over a store that commits D's
/// takeover write without C's suffix ([`Dropping`]). D's takeover refuses that store at its last shard read: the
/// record the read returns holds suffixes that do not extend the ones the takeover's write committed, so the
/// takeover returns `Records(Successor(Ancestry))` with its own tenure as the recovery hint (LAST-READ-JUDGED in
/// `failover::takeover`), ahead of D's attach and ahead of [`run`]'s reading of C's suffix in the record D takes
/// over. [`takeover_around`] holds the refusal to its place and its hint before the panic this control expects:
/// the device log ends with the preempt and Report #2, and the hint is D's own tenure. A takeover that applied the
/// rule at its tenure read ahead of the preempt, or that refused with no hint, fails there with another message.
#[test]
#[should_panic(
    expected = "the takeover around the window: Refused { check: Records(Successor(Ancestry))"
)]
fn control_a_takeover_refuses_a_store_that_commits_its_write_without_the_deposed_suffix() {
    let root = ROOTS[0];
    let _rooted = Rooted(root);
    run(Drawn::under(root), Window::Fenced, Carried::Dropped);
}
