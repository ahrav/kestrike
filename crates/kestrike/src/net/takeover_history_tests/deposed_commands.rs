//! One hand-written history of a deposed tenure whose commands precede its successor's fence, with a sibling whose
//! window is empty and a control whose held write lands, each run from a root.
//!
//! The agreed property is the outcome of the run `run-deposedWrites` of the preservation model (`quint/preserve.qnt`).
//! After the takeover's compare-and-swap the deposed tenure invalidates, fills and captures, its Publish fails on the
//! record's version, and after the successor's fence its fill attempt has ended. The history carries the part of that
//! outcome which production code decides: an operation that fails leaves unchanged the checkpoint the store names,
//! and a recovery serves no byte of an object invalidated ahead of the fence. [`World::judged`] judges it through the
//! history oracle's and the ownership monitor's standing rules.
//!
//! The history, as states of its procedure ([`run`]):
//!
//! 1. A single-shard world of four objects whose record names the seeded checkpoint. C takes it over, serves and
//!    reads every object.
//! 2. The reconciler's fresh-host steps name D standby. C's production serving duties are built as the
//!    `alarm_histories` tenure's are ([`capturing_duties`]), over a store client that records its requests, with a
//!    view period longer than the window and a capture policy whose time ceiling falls inside it. C turns until its
//!    journal is open; the open's one view followed the designation. The record's version and the named slot's
//!    bytes are noted.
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
//! - The deposed tenure's own capture pass, turned by its duties, sends its Publish at the version of its last view,
//!   which D's takeover moved, and the Publish is refused. This rests on the store's exact-version condition alone,
//!   which the store double decides here. The refusal of a Publish on a stale version as one step belongs to the
//!   record `store-named-checkpoint-slots`; this history claims the composition around it.
//! - The units of the slot the store names keep their bytes while that pass writes its rows. This rests on the
//!   possibly named set and on no fence premise.
//! - D's load from the named slot is the model's recovered set, the named cut less the invalidated object, and the
//!   held write lands nothing. The end of the held write and the order of C's commands ahead of the fence rest on
//!   the fence premise below, which the harness supplies and no test establishes.
//!
//! The fence premise is END-foreign: a successor's preempt ends a command that another host's registration
//! submitted before it. It is named for the one write C submitted ahead of D's preempt and the device had not
//! executed when the fence landed. The history supplies that end by the harness's Reservation Conflict script
//! ([`device_round`]), which completes a command the device has not executed with Reservation Conflict once the
//! takeover's preempt removed the tenure's registration. The parent module documents the script for a command
//! issued after the preempt, and this history is the one exception to its sentence that a stepped tenure holds no
//! waiting command at a preempt. The simulated device draws no line between a write submitted ahead of the preempt
//! and not yet executed and a write issued behind it: C takes no turn between the submit and the fence, so its next
//! `Commands` step follows D's `Fenced` step and the ownership monitor records the held write as accepted after the
//! fence. The control clears the script for that write. Neither run establishes END-foreign. C issues no command
//! behind the fence, which [`run`] asserts, so no reading here rests on NEW-EXCLUSION.
//!
//! The model's run takes the fill ahead of the capture. The history takes the held write last: the ownership rule
//! passes a write the monitor saw accepted before the fence, and the control needs one it did not.
//!
//! The sibling runs the procedure with an empty window: D serves all four objects, and C sent no refused write of
//! the shard record. The control runs it with the Reservation Conflict script cleared for the held write, as the
//! standing no-fence control clears it: the write lands after the fence, and the judgment fails "a deposed tenure's
//! medium command, accepted after its successor's fence, succeeded".
//!
//! A root draws the invalidated object and the rounds between the window's commands ([`Drawn`]). [`ROOTS`] pins
//! three, and a failure names its root ([`Rooted`]). The history is written by hand and binds no trace, model digest
//! or registry entry, so it carries no trace-replay credit; a replay of the preservation model's traces would bind
//! one. Its class is a simulation result under its roots. Test builds alone construct the host gate (HOST-GATE in
//! `host`), so the duties that turn C's pass run in no deployed binary.

use super::*;
use crate::failover::identity::Exhid;
use crate::failover::records::FIRST_SLOT_UNIT;
use crate::failover::report::Captures;
use crate::failover::restart::{Driver, Failed};
use crate::failover::serving::State;
use crate::failover::takeover::Device;
use crate::host::duties::capture_tests::policy_bounded;
use crate::host::duties::{Open, Periods};
use crate::storage::seeded::SplitMix64;
use crate::storage::store::sim::{MemLog, Recorder, Request};
use crate::storage::store::{Key, Write};
use crate::storage::warm_sim::layout;
use crate::storage::{AuthorityRefusal, LineagePreempt, WritableFill};

/// The roots the history is pinned under. Each draws another object, which the history's test asserts.
const ROOTS: [u64; 3] = [1, 4, 6];
/// The objects the seeded checkpoint holds.
const OBJECTS: u8 = 4;
/// The exclusive bound of each drawn count of rounds.
const WAIT: u64 = 4;
/// The rounds from the build of C's duties to the earliest time ceiling a root draws. The open's turns, the longest
/// drawn wait ahead of the INVALIDATE and its page write end inside them, so the pass starts behind the
/// acknowledgement under every root; [`Deposed::commands`] asserts that order on the cut the pass staged.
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
    behind: u64,
}

impl Drawn {
    fn from(root: u64) -> Self {
        let mut stream = SplitMix64::new(root);
        Self {
            object: 1 + stream.below(u64::from(OBJECTS)) as u8,
            ahead: stream.below(WAIT),
            ceiling: CEILING + stream.below(WAIT),
            behind: stream.below(WAIT),
        }
    }
}

/// Prints the root of a run whose thread unwinds, so a failure of any assertion under the root names it.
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

/// `host`'s takeover of the record as it stands, as [`World::takeover`] runs it, with `window` run between the
/// takeover's compare-and-swap and its preempt. A takeover that returns `Restarted` emits its tenure's `Fenced`
/// step.
fn takeover_around(
    world: &mut World,
    host: Host,
    mut window: impl FnMut(&mut World),
) -> Result<Restarted, Refused> {
    let (card, local) = world.host(host);
    let path = takeover_of(&world.records, host);
    let mut client = store_client(&world.records);
    let taken = {
        let mut window = || window(world);
        let mut device = Windowed {
            card,
            window: &mut window,
        };
        path.run(&mut client, &local, &mut device)
    };
    if let Ok(taken) = &taken {
        world.fence(taken);
    }
    taken
}

/// The medium commands `serving`'s device has accepted, reads and writes.
fn accepted(serving: &Serving<'_>) -> u64 {
    let device = &serving.control;
    (device.accepted(Operation::Read) + device.accepted(Operation::Write)) as u64
}

/// The bytes of the units of checkpoint slot `slot` on the world's media.
fn slot_bytes(world: &World, slot: u32) -> Vec<u8> {
    let units = layout().slot_units;
    let first = FIRST_SLOT_UNIT as u32 + slot * units;
    (first..first + units)
        .flat_map(|unit| world.unit(unit))
        .collect()
}

/// The shard-record writes among `sent`, in order: the version each expects and the checkpoint its record names.
fn shard_writes(sent: &[Request]) -> Vec<(u64, Option<NamedCheckpoint>)> {
    let written = |request: &Request| match request {
        Request::Write(Key::Shard(_), Write::Exact { expect, value }) => {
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
    /// The medium commands C's device had accepted.
    accepted: u64,
}

/// Tenure C under its production serving duties, whose store client records every request it sends.
struct Deposed<'a, 'w> {
    c: &'a mut Serving<'w>,
    duties: crate::host::Duties<'w, Recorder, MemLog, TestPlatform>,
    sent: Recorder,
}

impl<'a, 'w> Deposed<'a, 'w> {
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
        self.turn_until("an open journal", |deposed| {
            let journal = deposed.c.storage.with_suffix(|log| log.is_open());
            deposed.duties.open() == Open::Opened && journal == Ok(true)
        });
        let sent = self.sent.take();
        let views = (sent.iter()).filter(|request| matches!(request, Request::Read(Key::Shard(_))));
        assert_eq!(views.count(), 1, "one view followed the designation");
        let version = world.record_version();
        let expected: Vec<u64> = (shard_writes(&sent).iter())
            .map(|(expect, _)| *expect)
            .collect();
        assert_eq!(
            expected,
            [version - 2, version - 1],
            "the open's Confirm and Open each committed"
        );
        self.c.idle_device();
        Noted {
            version,
            slot: slot_bytes(world, world.a.named.slot),
            accepted: accepted(self.c),
        }
    }

    /// Step 3: the window's commands, with the drawn rounds between them. C takes an INVALIDATE of the drawn object
    /// and turns until its duties acknowledge it, which the history records; turns until its capture pass ended
    /// abandoned on its refused Publish; and receives a fill of the invalidated key at the next cache version,
    /// whose one write is submitted and stays unexecuted at the device. Returns that fill. No turn follows.
    fn commands(&mut self, world: &mut World, drawn: Drawn) -> WritableFill<'w, 'w, TestPlatform> {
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
        self.turn_until("the acknowledgement of C's INVALIDATE", |deposed| {
            let acknowledged = deposed.duties.acknowledged();
            acknowledged.iter().any(|(of, _)| *of == key)
        });
        let tenure = Some(self.c.tenure);
        (world.events).push(Event::Invalidate {
            n: drawn.object,
            tenure,
        });
        self.turn_until("a refused Publish", |deposed| {
            deposed.duties.captures().abandoned == Some(1)
        });
        for _ in 0..drawn.behind {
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

    /// Step 4: C's rounds behind D's fence, without its duties. The device completes a held write with Reservation
    /// Conflict unless `window` clears that script, C issues no further command, and the media changes only where
    /// the script is cleared. Under the script C's authority withdraws on the conflict.
    fn fenced(&mut self, world: &World, window: Window) {
        self.c.scripts_conflict = window != Window::Unfenced;
        let media = world.a.media.borrow().clone();
        let submitted = accepted(self.c);
        for _ in 0..BEHIND {
            self.c.step();
        }
        assert_eq!(
            (self.c.control.pending(), accepted(self.c)),
            (0, submitted),
            "the held write reached its terminal and C issued no command behind the fence"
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
/// held behind its INVALIDATE of `object`. The duties count that one pass abandoned and no start refused.
fn published(
    world: &World,
    deposed: &Deposed<'_, '_>,
    noted: &Noted,
    (sent, object): (&[Request], u8),
) {
    let viewed = sent
        .iter()
        .any(|request| matches!(request, Request::Read(_)));
    assert!(!viewed, "C's last view precedes the window");
    let writes = shard_writes(sent);
    let [(expected, Some(staged))] = writes[..] else {
        panic!("C's one shard-record write in the window names a checkpoint: {writes:?}");
    };
    assert_eq!(
        (expected, tenure_of(staged.session)),
        (noted.version, deposed.c.tenure),
        "the Publish expects the version of step 2 and names a checkpoint of C's session"
    );
    assert_ne!(
        staged.slot, world.a.named.slot,
        "C's stage lies outside the named slot"
    );
    let entries = checkpoint_entries(deposed.c.storage, &world.a.media, (world.shard, staged));
    let mut staged: Vec<[u8; 32]> = entries.iter().map(|entry| entry.key).collect();
    staged.sort_unstable();
    let mut held: Vec<[u8; 32]> = (1..=OBJECTS)
        .filter(|&n| n != object)
        .map(object_key)
        .collect();
    held.sort_unstable();
    assert_eq!(
        staged, held,
        "the staged units hold C's entries behind its INVALIDATE"
    );
    let counted = Captures {
        refused: Some(0),
        abandoned: Some(1),
    };
    assert_eq!(
        deposed.duties.captures(),
        counted,
        "one pass ended abandoned"
    );
}

/// Step 6's reading of the recorded steps of tenures `c` and `d`: the last count C's device reported ahead of D's
/// fence holds the commands of its pass, above the count `noted` of step 2 and one below `submitted`, the count
/// with the held write; each turn of C behind that fence reports `submitted`; and C's INVALIDATE of `object`
/// stands in the history ahead of the fence.
fn ahead_of_the_fence(
    world: &World,
    (c, d): (Tenure, Tenure),
    object: u8,
    (noted, submitted): (u64, u64),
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
    assert!(
        noted < floor && floor + 1 == submitted,
        "C reports its pass's commands ahead of D's fence and the held write behind it: {noted}, {floor}, {submitted}"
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
    assert!(
        at < steps.events_at_fence,
        "C's INVALIDATE precedes D's fence"
    );
}

/// What a run leaves for its test to judge.
struct Ran {
    /// The object the root drew for C's INVALIDATE.
    object: u8,
    /// The objects D served, ascending.
    served: Vec<u8>,
    /// The history's verdict ([`World::judged`]).
    judged: Result<Vec<Preserved>, Verdict>,
}

/// Runs the procedure under `root` with `window` between D's takeover write and its preempt. It asserts each
/// step's premises and, for a window that holds C's commands, the readings of step 6 ([`published`],
/// [`ahead_of_the_fence`]); for every window, that the store committed the takeover's write alone since step 2,
/// that the record names the seeded checkpoint and that the named slot's units keep their bytes of step 2.
fn run(root: u64, window: Window) -> Ran {
    let _rooted = Rooted(root);
    let drawn = Drawn::from(root);
    let mut world = World::new(OBJECTS, false);
    let seeded = world.a.named;
    let served = serve_taken(&mut world, c_host(), |world, c, _| {
        assert_eq!(c.read_all(world).len(), usize::from(OBJECTS));
        world.designate_fresh();
        // The capture's helpers run on this thread, so a pass takes the same turns in every run.
        let _inline = Inline::set();
        let mut deposed = Deposed::over(world, c, drawn.ceiling);
        let noted = deposed.open(world);
        let mut held = None;
        let taken = takeover_around(world, d_host(), |world| {
            let moved = world.record_version() == noted.version + 1;
            assert!(
                moved && !deposed.c.deposed(),
                "the window lies behind the takeover's write and ahead of its preempt"
            );
            if window != Window::Empty {
                held = Some(deposed.commands(world, drawn));
            }
        });
        let taken = taken.expect("D's takeover");
        assert!(deposed.c.deposed(), "D's preempt removed C's registration");
        let (sent, submitted) = (deposed.sent.take(), accepted(deposed.c));
        deposed.fenced(world, window);
        drop(held);
        let d = tenure_of(taken.session().get());
        let served = serve(world, taken, Source::Named, |world, d, outcome| {
            assert_eq!(outcome, MetadataOutcome::Open, "D's warm load opens");
            assert_eq!(d.restores, Some(seeded), "D loads from the named slot");
            d.read_all(world)
        });
        if window == Window::Empty {
            let idle = Captures {
                refused: Some(0),
                abandoned: Some(0),
            };
            assert!(
                sent.is_empty() && deposed.duties.captures() == idle,
                "C sent no request in an empty window"
            );
        } else {
            assert!(world.missed(drawn.object), "the invalidated object misses");
            published(world, &deposed, &noted, (&sent, drawn.object));
            let counts = (noted.accepted, submitted);
            ahead_of_the_fence(world, (deposed.c.tenure, d), drawn.object, counts);
        }
        let record = (world.record_version(), world.checkpoint_named());
        assert_eq!(
            record,
            (noted.version + 1, Some(seeded)),
            "the store committed the takeover's write alone and the record names the seeded checkpoint"
        );
        assert!(
            slot_bytes(world, seeded.slot) == noted.slot,
            "the named slot's units keep their bytes of step 2"
        );
        served
    });
    let judged = world.judged();
    Ran {
        object: drawn.object,
        served,
        judged,
    }
}

/// The accounts of a passing run: each tenure's activation number with its retained members and the members it
/// served.
fn accounts(root: u64, judged: Result<Vec<Preserved>, Verdict>) -> Vec<(u64, u32, u32)> {
    let accounts = judged.unwrap_or_else(|verdict| panic!("root {root}: {verdict:?}"));
    (accounts.iter())
        .map(|account| (account.tenure.a, account.members, account.served))
        .collect()
}

/// The witness of `run-deposedWrites`. Under each pinned root C invalidates one object, runs its own capture pass
/// and submits a fill between D's takeover write and D's preempt. [`run`] asserts that the pass's Publish was sent
/// at the version D's takeover moved and committed nothing, that the named slot's units kept their bytes while
/// the pass wrote its own, and that the held write ended at the fence with no byte moved. D then recovers the
/// named cut less the invalidated object and serves it whole, and the history passes with C's four members and
/// D's three served.
#[test]
fn a_deposed_tenures_commands_ahead_of_its_successors_fence_change_nothing_a_recovery_reads() {
    let objects: BTreeSet<u8> = ROOTS.iter().map(|&root| Drawn::from(root).object).collect();
    assert_eq!(
        objects.len(),
        ROOTS.len(),
        "each pinned root draws its own object"
    );
    for root in ROOTS {
        let ran = run(root, Window::Fenced);
        let retained: Vec<u8> = (1..=OBJECTS).filter(|&n| n != ran.object).collect();
        assert_eq!(
            ran.served, retained,
            "root {root}: D serves the named cut less the invalidated object"
        );
        assert_eq!(
            accounts(root, ran.judged),
            [(10, 4, 4), (12, 3, 3)],
            "root {root}"
        );
    }
}

/// The sibling: the same procedure with no command of C in the window. D serves all four objects, C sent no
/// request after its open, whose two shard-record writes committed, and the history passes with both tenures'
/// four members served.
#[test]
fn a_takeover_whose_window_holds_no_deposed_command_serves_every_object() {
    for root in ROOTS {
        let ran = run(root, Window::Empty);
        assert_eq!(ran.served, [1, 2, 3, 4], "root {root}");
        assert_eq!(
            accounts(root, ran.judged),
            [(10, 4, 4), (12, 4, 4)],
            "root {root}"
        );
    }
}

/// The control: the same history with the harness's Reservation Conflict script cleared for the held write. The
/// device executes C's write behind D's fence, [`run`] asserts that the media changed, and the judgment fails the
/// ownership monitor's rule for a deposed tenure's command accepted after its successor's fence. Under the
/// script the write completes with Reservation Conflict and the history passes.
#[test]
fn control_a_held_write_that_lands_behind_the_fence_fails_one_owner_at_a_time() {
    let rule = "a deposed tenure's medium command, accepted after its successor's fence, succeeded";
    for root in ROOTS {
        let ran = run(root, Window::Unfenced);
        assert_eq!(
            violated(ran.judged),
            (Obligation::Restart, rule),
            "root {root}"
        );
    }
}
