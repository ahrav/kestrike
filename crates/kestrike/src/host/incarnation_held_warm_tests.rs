//! HELD-WARM-PARK of `host::fallback`, driven through whole incarnations: starts of the warm volume's owner
//! whose warm load ends short of `Live` over the same checkpoint, one after another on one store, one
//! reservation table and one medium. Each start runs its own Report, bump, Preempt-and-Abort, second Report and
//! page fences ahead of its load, and the cases count them from the store's history and the table's log.

use super::standby::{nominated, witness_of};
use super::unheld_park::{sealed, watched};
use super::*;
use crate::failover::report::{Metadata, VolumeEntry, held_tenure};
use crate::failover::takeover::tests::fence_owner;
use crate::host::Inbound;
use crate::host::fallback::{HELD_WARM_ENDS, Held as Hold, PLANT, Plant};
use crate::storage::DeviceStatus;
use crate::storage::RECOVERY_PANIC;
use crate::storage::device::sim::{Fault, Stage};
use crate::storage::warm_sim::{COLLIDED, SPAWN_REFUSED, row_unit};

/// The count of the bound, as a number: a warm bring-up that ends short of `Live` parks where its record counts
/// five attempts or more past its manifest.
const COUNT: u32 = 5;

/// The view periods a parked start waits through before its caller's stop: four.
const PERIODS: u32 = 4;

/// A decision planted in the cold fallback for a control's whole history, and taken out when the guard drops.
struct PlantedFallback;

impl PlantedFallback {
    fn new(plant: Plant) -> Self {
        PLANT.with(|cell| cell.set(Some(plant)));
        Self
    }
}

impl Drop for PlantedFallback {
    fn drop(&mut self) {
        PLANT.with(|cell| cell.set(None));
    }
}

/// The entry the host agent seals for a process that entered no tenure (`Agent::began_short`), where `status`
/// is a `Starting` status with no entry that carries the label `held` of the process's last end: that phase,
/// that label and nothing else observed. `None` for every other status.
fn began_short(status: &Status) -> Option<VolumeEntry> {
    let began = (status.phase, status.ended, status.entry.is_none())
        == (Phase::Starting, Some(Label::Held), true);
    began.then(|| VolumeEntry {
        phase: Some(Phase::Starting),
        ended: Some(Label::Held),
        ..VolumeEntry::unobserved(status.volume, status.shard)
    })
}

/// What ends a start's warm load short of `Live`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ends {
    /// Every slot job of the load panics: the load ends `MetadataFailed` ahead of its stage's account, with
    /// nothing to report.
    SlotJob,
    /// The load's marks fold as collided: the load ends `Collided` behind its stage's account, with no refusal.
    Collides,
    /// The first worker of the load's marks does not start: the load ends `MetadataFailed` behind its stage's
    /// account, with no refusal.
    Unspawned,
    /// The device fails each read of the checkpoint's first slot unit: the load ends `Unreadable`.
    Read,
    /// The recovery clock's one reading is untrusted: the load ends `Unrestorable` for the clock.
    Clock,
    /// The bring-up's first turn unwinds.
    Unwinds,
}

/// Clears the load's three plants on return and on unwind.
struct LoadPlants;

impl Drop for LoadPlants {
    fn drop(&mut self) {
        RECOVERY_PANIC.with(|panic| panic.set(false));
        COLLIDED.with(|collided| collided.set(false));
        SPAWN_REFUSED.with(|refused| refused.set(false));
    }
}

/// Fails each read of `unit` that the device holds ready at a reading of the turn clock.
fn failing(unit: u32) -> Reading<'static> {
    let status = Fault::Status(DeviceStatus::Nvme(0x02 << 1));
    Box::new(move |_, control, _| {
        let ready = control.ready(Stage::Execute);
        let candidates = control.candidates(Stage::Execute);
        for (token, candidate) in ready.into_iter().zip(candidates) {
            let [.., op, _, _, high, mid, low] = candidate.0;
            if op == 0 && u32::from_be_bytes([0, high, mid, low]) == unit {
                let _ = control.try_fault(token, status);
            }
        }
    })
}

/// One start's drive whose warm load ends as `ends` states, and whose park, where one runs, waits [`PERIODS`]
/// view periods. The load's plant, where `ends` names one, stands while the returned value lives.
fn drive_of<'d>(world: &World, ends: Ends, drive: Drive<'d>) -> (Drive<'d>, LoadPlants) {
    let drive = Drive {
        park_periods: PERIODS,
        ..drive
    };
    RECOVERY_PANIC.with(|panic| panic.set(ends == Ends::SlotJob));
    COLLIDED.with(|collided| collided.set(ends == Ends::Collides));
    SPAWN_REFUSED.with(|refused| refused.set(ends == Ends::Unspawned));
    let drive = match ends {
        Ends::SlotJob | Ends::Collides | Ends::Unspawned => drive,
        Ends::Clock => Drive {
            untrusted: true,
            ..drive
        },
        Ends::Unwinds => Drive {
            reading: Box::new(|reading, _, _| {
                if reading == 2 {
                    std::panic::resume_unwind(Box::new("the turn clock unwound"));
                }
            }),
            ..drive
        },
        Ends::Read => {
            let named = shard_now(&world.store).checkpoint.expect("a checkpoint");
            Drive {
                reading: failing(row_unit(named, 0)),
                ..drive
            }
        }
    };
    (drive, LoadPlants)
}

/// What the store and the reservation table hold of the starts so far: `E`, the commits of each coverage page,
/// and the table's Preempt-and-Abort commands.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Spent {
    attempts: u32,
    fences: Vec<usize>,
    preempts: usize,
}

/// The warm volume with its record at the `E` of the tenure that captured its checkpoint, the state a capture
/// leaves, so the record counts no attempt past its manifest. The fixtures' record stands three attempts past
/// it: the checkpoint's session is of attempt 1 and the record's `E` is 4. The suffix block fails its check when
/// `damaged`.
fn captured(damaged: bool) -> World {
    let world = World::warm(damaged);
    let named = shard_now(&world.store).checkpoint.expect("a checkpoint");
    assert_eq!(named.session as u32, 2, "the session of attempt 1");
    rewrite(&world.store, |record| ShardRecord {
        attempts: 1,
        ..record
    });
    world
}

fn spent(world: &World) -> Spent {
    let record = shard_now(&world.store);
    let store = world.store.0.borrow();
    let pages = 0..record.pages.get();
    Spent {
        attempts: record.attempts,
        fences: pages
            .map(|page| store.commit_count(&Key::Page(shard(), page)))
            .collect(),
        preempts: (commands(&world.registry).iter())
            .filter(|command| **command == "preempt")
            .count(),
    }
}

/// `spent` behind one more start: one bump, one fence of every coverage page and one Preempt-and-Abort.
fn one_more(spent: &Spent) -> Spent {
    Spent {
        attempts: spent.attempts + 1,
        fences: spent.fences.iter().map(|fences| fences + 1).collect(),
        preempts: spent.preempts + 1,
    }
}

/// The store requests of `periods` view periods of a park: one role read a period, the volume's record and the
/// shard's.
fn role_reads(periods: u32) -> Vec<Request> {
    let pair = [
        Request::Read(Key::Volume(inputs().holder().volume)),
        Request::Read(Key::Shard(shard())),
    ];
    (0..periods).flat_map(|_| pair.clone()).collect()
}

/// The exit of a start whose warm load ended as `ends` states over `record`, with no park decided, and the code
/// of its refused open.
fn short_of_live(ends: Ends, record: &ShardRecord) -> (Exit, &'static str) {
    let held = Exit::Held {
        recovery: Target::of(record),
    };
    match ends {
        Ends::Unwinds => (Exit::Rerun(Rerun::Unwound), "Exit::Rerun"),
        Ends::SlotJob | Ends::Unspawned => (held, "MetadataOutcome::MetadataFailed"),
        Ends::Collides => (held, "MetadataOutcome::Collided"),
        Ends::Read => (held, "LoadRefusal::Unreadable"),
        Ends::Clock => (held, "LoadRefusal::Unrestorable"),
    }
}

/// The refused open of a bring-up that unwound keeps the unwinding as its typed cause, under the count and at it,
/// where the exit is the park's.
fn assert_unwinding_kept(ends: Ends, open: &Opening) {
    if ends == Ends::Unwinds {
        let unwound = Cause::Exit(Exit::Rerun(Rerun::Unwound));
        assert_eq!(*open, Opening::Refused(unwound));
    }
}

/// The lines among `sink`, the bytes an incarnation's sink took, that say a park at the bound began
/// (`Composition::sink`).
fn park_lines(sink: &[u8]) -> Vec<&str> {
    let lines = std::str::from_utf8(sink).expect("the sink's lines are text");
    let parks = lines.split_inclusive('\n');
    parks
        .filter(|line| line.starts_with("line=held-warm-park "))
        .collect()
}

/// The store requests of a park of [`PERIODS`] view periods behind a start whose warm load ended as `ends`
/// states: one role read a period, and none behind a turn that unwound, whose store cycle nobody proved.
fn park_requests(ends: Ends) -> Vec<Request> {
    match ends {
        Ends::Unwinds => Vec::new(),
        _ => role_reads(PERIODS),
    }
}

/// The line a park at the bound says on the sink of `ran`'s incarnation, written by hand from the shard, the
/// volume and the run the case composed it with; `unproven` for the park behind a turn that unwound.
fn park_line(ran: &Ran, unproven: bool) -> String {
    let cycle = if unproven { " cycle=unproven" } else { "" };
    format!(
        "line=held-warm-park shard={} volume={} pid={} incarnation={}{cycle}\n",
        shard().get(),
        ran.volume.as_str(),
        run(2).0,
        ran.numbered.get()
    )
}

/// The keys a start writes ahead of its caller's stop where its fallback asks for no drop: the shard record, once
/// for the bump, and every coverage page, once for its fence.
fn own_writes(record: &ShardRecord) -> Vec<Key> {
    let pages = 0..record.pages.get();
    std::iter::once(Key::Shard(shard()))
        .chain(pages.map(|page| Key::Page(shard(), page)))
        .collect()
}

/// `starts` starts of the owner over `world` whose warm load ends as `ends` states, each held to what a start
/// under the count leaves: the bring-up's own exit and no park, the record changed by the start's bump alone,
/// and one more of each thing a start spends. A start that ends otherwise than its bring-up did refuses the
/// history with its number.
fn try_held_starts(world: &World, link: &Link, ends: Ends, starts: u32) -> Result<(), String> {
    for start in 1..=starts {
        let (read, before) = (shard_now(&world.store), spent(world));
        let (drive, _plant) = drive_of(world, ends, Drive::plain());
        let ran = incarnation(world, link, drive);
        let ending = ran.ending.expect("a restart role runs its sequence");
        let record = shard_now(&world.store);
        let bumped = ShardRecord {
            attempts: read.attempts + 1,
            ..read
        };
        assert_eq!(record, bumped, "{ends:?}: start {start}");
        let (exit, code) = short_of_live(ends, &record);
        if (&ending.exit, &ending.left) != (&exit, &None) {
            let (ended, left) = (&ending.exit, &ending.left);
            return Err(format!(
                "{ends:?}: start {start} is under the count and ended {ended:?}, its park {left:?}"
            ));
        }
        assert_eq!(first_word(&ending.open), code, "{ends:?}: start {start}");
        assert_unwinding_kept(ends, &ending.open);
        assert_eq!(park_lines(&ran.lines.1), [""; 0], "{ends:?}: start {start}");
        assert_eq!(spent(world), one_more(&before), "{ends:?}: start {start}");
    }
    Ok(())
}

fn held_starts(world: &World, link: &Link, ends: Ends, starts: u32) {
    try_held_starts(world, link, ends, starts).unwrap_or_else(|refused| panic!("{refused}"));
}

/// The start at the count: one more start of the owner over `world` whose warm load ends as `ends` states, behind
/// `COUNT - 1` such starts or more. It is held to the park: the exit parks, at the tenure of the start's own
/// bump, the refused open keeps the code of the load's end,
/// the caller's stop takes the driver ahead of the wait, the sink takes the park's one line behind that stop and
/// ahead of the park's first period, naming the shard, the volume and the run and, behind a turn that unwound,
/// the cycle that nobody proved, the park ends at the caller's stop request behind
/// [`PERIODS`] view periods whose store requests are role reads alone, and behind the park the record, the
/// coverage pages and the reservation table stand as the start's own sequence left them. The writes ahead of the
/// stop are that sequence's alone, so the count's decision writes nothing, a value equal to the stored one
/// included. A start whose exit ends its process refuses the history.
fn try_parked_start(
    world: &World,
    link: &Link,
    ends: Ends,
    drive: Drive<'_>,
) -> Result<Ran, String> {
    let (read, before) = (shard_now(&world.store), spent(world));
    let (drive, _plant) = drive_of(world, ends, drive);
    let ran = incarnation(world, link, drive);
    let ending = ran
        .ending
        .as_ref()
        .expect("a restart role runs its sequence");
    let record = shard_now(&world.store);
    if !ending.exit.parks() {
        let ended = &ending.exit;
        return Err(format!(
            "{ends:?}: the start at the count ended {ended:?}, which ends its process"
        ));
    }
    assert_eq!(
        ending.exit,
        Exit::Refused(Refusal::WarmLoad(Target::of(&record))),
        "{ends:?}: the park names the tenure of the start's own bump"
    );
    let code = short_of_live(ends, &record).1;
    assert_eq!(
        (ending.left.clone(), &first_word(&ending.open)[..]),
        (Some(Exit::Stopped), code),
        "{ends:?}"
    );
    assert_eq!(ran.custody, Some(Handed::Driver), "{ends:?}: no device");
    assert_unwinding_kept(ends, &ending.open);
    let line = park_line(&ran, ends == Ends::Unwinds);
    assert_eq!(park_lines(&ran.lines.1), [&line[..]], "{ends:?}");
    let place = |name: &str| ran.order.iter().position(|entry| *entry == name);
    let said = ran.order.iter().rposition(|entry| *entry == "sink");
    let said = said.expect("a call of the sink");
    assert!(
        place("stop").is_some_and(|stop| stop < said)
            && place("park").is_none_or(|park| said < park),
        "{ends:?}: the line stands behind the stop and ahead of the park's first period: {:?}",
        ran.order
    );
    let mut written: Vec<Key> = (ran.before_stop.iter())
        .filter_map(|request| match request {
            Request::Write(key, _) => Some(*key),
            Request::Read(_) | Request::Device(_) => None,
        })
        .collect();
    written.sort();
    let mut own = own_writes(&record);
    own.sort();
    assert_eq!(written, own, "{ends:?}: the writes ahead of the stop");
    let bumped = ShardRecord {
        attempts: read.attempts + 1,
        ..read
    };
    assert_eq!(record, bumped, "{ends:?}: the record names the checkpoint");
    assert_eq!(spent(world), one_more(&before), "{ends:?}");
    Ok(ran)
}

fn parked_start(world: &World, link: &Link, ends: Ends, drive: Drive<'_>) -> Ran {
    try_parked_start(world, link, ends, drive).unwrap_or_else(|refused| panic!("{refused}"))
}

/// Control of the failing history. Under a fallback that judges no count, the fifth start ends held as each start
/// under the count does, and the history is refused by the rule of the park.
#[test]
fn control_a_fallback_that_judges_no_count_ends_the_process_of_the_start_at_the_count() {
    let _planted = PlantedFallback::new(Plant::JudgesNoCount);
    let (world, link) = (captured(false), Link::default());
    held_starts(&world, &link, Ends::SlotJob, COUNT - 1);
    let parked = try_parked_start(&world, &link, Ends::SlotJob, Drive::plain());
    let refused = parked
        .err()
        .expect("the plant reruns the start at the count");
    assert!(
        refused.starts_with("SlotJob: the start at the count ended Held {"),
        "{refused}"
    );
}

/// Control of the histories under the count. Under a fallback that parks one attempt under the bound, the fourth
/// held end parks, so no fifth start follows four held ends by itself, and the history is refused at that start.
#[test]
fn control_a_fallback_that_parks_one_attempt_early_parks_a_start_under_the_count() {
    let _planted = PlantedFallback::new(Plant::ParksOneEarly);
    let (world, link) = (captured(false), Link::default());
    let refused = try_held_starts(&world, &link, Ends::SlotJob, COUNT - 1)
        .expect_err("the plant parks the fourth start");
    assert!(
        refused.starts_with("SlotJob: start 4 is under the count and ended Refused(WarmLoad("),
        "{refused}"
    );
}

/// The failing history of HELD-WARM-PARK. A planted slot-job panic ends the owner's warm load short of `Live` at
/// start after start over one checkpoint. The starts under the count end their process: each spends one epoch, one
/// fence of every coverage page and one Preempt-and-Abort. The
/// start that brings the record's figure to the count parks: the record still names the checkpoint at that
/// start's `E`, and through four view periods of the park the store takes one role read a period and no write,
/// so `E` and every coverage page stand where the start's own sequence left them. A fallback that reruns every
/// held warm end leaves that start's exit `Held` and fails here.
#[test]
fn a_warm_load_held_at_every_start_parks_at_the_count_and_spends_nothing_through_the_park() {
    let (world, link) = (captured(false), Link::default());
    let seed = shard_now(&world.store);
    assert_eq!(
        (seed.attempts_past_manifest(), HELD_WARM_ENDS),
        (0, COUNT),
        "premise: the record counts nothing past its manifest, and the fallback judges by the count stated here"
    );
    held_starts(&world, &link, Ends::SlotJob, COUNT - 1);
    let ran = parked_start(&world, &link, Ends::SlotJob, Drive::plain());
    let parked = ShardRecord {
        attempts: seed.attempts + COUNT,
        ..seed
    };
    assert_eq!(shard_now(&world.store), parked);
    let periods = ran.events.iter().filter(|event| **event == "park");
    assert_eq!(periods.count(), PERIODS as usize, "{:?}", ran.events);
    assert_eq!(
        ran.recorder.take(),
        role_reads(PERIODS),
        "behind the stop the park issues one role read a view period and nothing else"
    );
    let ending = ran.ending.expect("the parked start's end");
    assert_eq!(
        ending.fallback,
        Some(Fell::Back(Fallback::Held(Hold::Outcome))),
        "the fallback's own verdict stands ahead of the count"
    );
}

/// The controls of the bound, which hold with it and without it. A cause that clears under the count leaves the
/// next start to load the same checkpoint warm to `Live` and serve: three held ends and a fourth start with the
/// slot-job plant off, with a device that reads whole again and with a recovery clock that reads trusted again,
/// and four held ends with the plant off at the fifth start, the start whose figure is the count. Each history
/// spends one epoch, one fence of every page and one Preempt-and-Abort a start, the last start among them.
#[test]
fn a_cause_that_clears_under_the_count_loads_the_same_checkpoint_warm_at_the_next_start() {
    for (ends, held) in [
        (Ends::SlotJob, 3),
        (Ends::SlotJob, COUNT - 1),
        (Ends::Read, 3),
        (Ends::Clock, 3),
    ] {
        let (world, link) = (captured(false), Link::default());
        let (seed, mut expected) = (shard_now(&world.store), spent(&world));
        held_starts(&world, &link, ends, held);
        let ran = incarnation(&world, &link, Drive::plain());
        let ending = ran.ending.expect("a restart role runs its sequence");
        let Opening::Warm(generation, epoch) = ending.open else {
            panic!(
                "{ends:?}: the open behind {held} held ends ended {:?}",
                ending.open
            );
        };
        let record = shard_now(&world.store);
        let served = ShardRecord {
            attempts: seed.attempts + held + 1,
            ..seed
        };
        assert_eq!(record, served, "{ends:?}: the same checkpoint");
        assert_eq!(
            (generation, epoch.get()),
            (record.generation, 2 * record.attempts)
        );
        assert_eq!(
            (ending.exit, ending.left),
            (Exit::Stopped, None),
            "{ends:?}"
        );
        for _ in 0..=held {
            expected = one_more(&expected);
        }
        assert_eq!(
            spent(&world),
            expected,
            "{ends:?}: {held} held ends and one start"
        );
    }
}

/// One count judges every end of a warm bring-up short of `Live`. A device that fails a slot unit's read, a
/// recovery clock that reads untrusted and a turn that unwinds each end four starts with their process's end
/// and park the fifth, whatever the fallback came to ahead of the count: a hold on the load's cause, or nothing
/// for a turn that unwound, which takes no verdict. A decision that counted held exits alone would rerun the
/// unwound turn for ever. The park behind a held load reads its role once a view period; the park behind a turn
/// that unwound sends the store nothing, since a store call can stand behind that unwinding that no tally
/// counted. A park that read its role behind an unwound turn fails the last row.
#[test]
fn each_end_short_of_live_parks_at_the_count_whatever_the_fallback_s_verdict() {
    for (ends, fallen) in [
        (Ends::Read, Fallback::Held(Hold::Cause)),
        (Ends::Clock, Fallback::Held(Hold::Cause)),
        (Ends::Unwinds, Fallback::Kept),
    ] {
        let (world, link) = (captured(false), Link::default());
        held_starts(&world, &link, ends, COUNT - 1);
        let ran = parked_start(&world, &link, ends, Drive::plain());
        assert_eq!(ran.recorder.take(), park_requests(ends), "{ends:?}");
        let periods = ran.events.iter().filter(|event| **event == "park");
        assert_eq!(periods.count(), PERIODS as usize, "{ends:?}");
        let ending = ran.ending.expect("the parked start's end");
        assert_eq!(ending.fallback, Some(Fell::Back(fallen)), "{ends:?}");
    }
}

/// UNPROVEN-PARK-READS-NOTHING of `host::incarnation`. The fifth start's first turn unwinds, and its park's first
/// period rewrites the shard record as a takeover's write does: another host owns the shard at the next attempt.
/// The park of a held load ends at its next role read on such a record. This park reads no role: it waits
/// through its four view periods with no store request, ends stopped at the caller's stop request, and its line
/// on the sink, written behind the stop of its custody, ends ` cycle=unproven`. The refused open the caller was
/// told ahead of that stop names the unwinding. A park that read the role behind the unwinding would end
/// `Rerun::RoleChanged` at the second period and would show its read to the store.
#[test]
fn the_park_behind_a_turn_that_unwound_reads_no_role_and_ends_at_the_stop_request_alone() {
    let (world, link) = (captured(false), Link::default());
    held_starts(&world, &link, Ends::Unwinds, COUNT - 1);
    let mut taken = false;
    let mut takeover = || {
        if !std::mem::replace(&mut taken, true) {
            rewrite(&world.store, |record| ShardRecord {
                owner: c_host(),
                attempts: record.attempts + 1,
                standby: None,
                ..record
            });
        }
    };
    let drive = Drive {
        park: &mut takeover,
        ..Drive::plain()
    };
    let (drive, _plant) = drive_of(&world, Ends::Unwinds, drive);
    let ran = incarnation(&world, &link, drive);
    let line = park_line(&ran, true);
    let record = shard_now(&world.store);
    assert_eq!(record.owner, c_host(), "the takeover's write stands");
    let own = Target {
        owner: inputs().holder().host,
        attempts: record.attempts - 1,
        ..Target::of(&record)
    };
    let ending = ran.ending.expect("a restart role runs its sequence");
    let unwound = Cause::Exit(Exit::Rerun(Rerun::Unwound));
    assert_eq!(
        (ending.exit, ending.left, ending.open),
        (
            Exit::Refused(Refusal::WarmLoad(own)),
            Some(Exit::Stopped),
            Opening::Refused(unwound)
        )
    );
    assert_eq!(ran.recorder.take(), Vec::new(), "behind the stop");
    let periods = ran.events.iter().filter(|event| **event == "park");
    assert_eq!(periods.count(), PERIODS as usize, "{:?}", ran.events);
    assert_eq!(park_lines(&ran.lines.1), [&line[..]]);
}

/// A read fault that outlasts the count parks the owner with the checkpoint named, and the park ends at the
/// caller's stop, the operator's act on a record that names no standby. The process that follows runs a whole
/// next start, with its own bump, Preempt-and-Abort and page fences. Where the device reads whole by then, that
/// start loads the same checkpoint warm to `Live` and serves, at a figure above the count. Where the fault
/// lasts, the start's first held warm end parks at once: the figure stands above the count, so no further
/// rerun follows without the operator.
#[test]
fn the_start_behind_a_park_loads_warm_once_the_fault_cleared_and_parks_at_once_while_it_lasts() {
    for cleared in [true, false] {
        let (world, link) = (captured(false), Link::default());
        rewrite(&world.store, |record| ShardRecord {
            standby: None,
            ..record
        });
        let seed = shard_now(&world.store);
        held_starts(&world, &link, Ends::Read, COUNT - 1);
        let parked = parked_start(&world, &link, Ends::Read, Drive::plain());
        assert!(
            parked
                .ending
                .is_some_and(|ending| ending.left == Some(Exit::Stopped))
        );
        let next = ShardRecord {
            attempts: seed.attempts + COUNT + 1,
            ..seed
        };
        if !cleared {
            let again = parked_start(&world, &link, Ends::Read, Drive::plain());
            assert_eq!(again.recorder.take(), role_reads(PERIODS));
            assert_eq!(shard_now(&world.store), next, "the checkpoint stays named");
            continue;
        }
        let before = spent(&world);
        let ran = incarnation(&world, &link, Drive::plain());
        let ending = ran.ending.expect("a restart role runs its sequence");
        assert!(
            matches!(ending.open, Opening::Warm(..)),
            "the open behind the park ended {:?}",
            ending.open
        );
        assert_eq!((ending.exit, ending.left), (Exit::Stopped, None));
        assert_eq!(shard_now(&world.store), next, "the same checkpoint");
        assert_eq!(spent(&world), one_more(&before), "a whole next start");
    }
}

/// The fallback's verdict and its one drop stand ahead of the count. Over the warm volume whose suffix block
/// fails its check, four starts end held on the slot-job plant, and the fifth, with the plant off, refuses the
/// load for its saved state, a verdict of a drop. A drop that commits clears the checkpoint and the start ends
/// held, so the next start opens cold. A drop whose reply is lost, committed or not, is of unknown outcome: the
/// start ends held with no park, since the record may no longer name the checkpoint, and whether another start
/// follows is its supervisor's. No such start parks.
#[test]
fn at_the_count_a_drop_verdict_drops_and_a_drop_of_unknown_outcome_reruns_with_no_park() {
    use crate::storage::store::StoreError;
    for lost in [None, Some(false), Some(true)] {
        let (world, link) = (captured(true), Link::default());
        held_starts(&world, &link, Ends::SlotJob, COUNT - 1);
        let store = world.store.clone();
        let short: Box<dyn FnMut()> = Box::new(move || {
            if let Some(commit) = lost {
                store.schedule(Arm::Timeout { commit });
            }
        });
        let drive = Drive {
            short,
            ..Drive::plain()
        };
        let ran = incarnation(&world, &link, drive);
        let ending = ran.ending.expect("a restart role runs its sequence");
        let record = shard_now(&world.store);
        let held = Exit::Held {
            recovery: Target::of(&record),
        };
        assert_eq!(
            (ending.exit, ending.left),
            (held, None),
            "{lost:?}: no park"
        );
        assert_eq!(
            record.checkpoint.is_none(),
            lost != Some(false),
            "{lost:?}: the checkpoint is cleared exactly where the drop committed"
        );
        match (lost, ending.fallback) {
            (None, Some(Fell::Back(Fallback::Dropped(_))))
            | (Some(_), Some(Fell::Back(Fallback::Refused(StoreError::Unknown)))) => {}
            (_, fallen) => panic!("{lost:?}: the fallback came to {fallen:?}"),
        }
    }
}

/// A drop at the count that the store refused, or that was never sent, leaves its start's end to the rerun. Over
/// the warm volume whose suffix block fails its check, with no standby named, four starts end held on the
/// slot-job plant, and the fifth, with the plant off, refuses the load for its saved state, a verdict of a drop.
/// Its clear does not commit: another writer clears the checkpoint behind the tenure's read, another write moves
/// the record's version and keeps its manifest, or the request is never sent. The start ends held with no park
/// and hands its held final status over, and the next start judges the record as it stands: with the checkpoint
/// cleared it opens cold, and with the manifest kept its own drop commits and the start behind it opens cold. A
/// fallback that parks every end whose drop did not commit parks the fifth start, and no start reads the record
/// again.
#[test]
fn at_the_count_a_drop_the_store_refused_or_never_took_reruns_and_the_next_start_judges_the_record()
{
    use crate::failover::records::Ancestry;
    use crate::storage::store::{Refusal as Denial, StoreError};
    let cold = |world: &World, row: &str| {
        let ran = incarnation(world, &Link::default(), Drive::plain());
        let ending = ran.ending.expect("a restart role runs its sequence");
        let open = ending.open;
        assert!(matches!(open, Opening::Cold(..)), "{row}: {open:?}");
    };
    for (row, denial) in [
        ("cleared", Denial::Condition),
        ("moved", Denial::Condition),
        ("unsent", Denial::Unsent),
    ] {
        let (world, link) = (captured(true), Link::default());
        rewrite(&world.store, |record| ShardRecord {
            standby: None,
            ..record
        });
        held_starts(&world, &link, Ends::SlotJob, COUNT - 1);
        let _ = link.status.take();
        let before = shard_now(&world.store);
        let store = world.store.clone();
        let short: Box<dyn FnMut()> = Box::new(move || match row {
            "cleared" => rewrite(&store, |record| ShardRecord {
                checkpoint: None,
                cut: 0,
                ancestry: Ancestry::default(),
                ..record
            }),
            "moved" => rewrite(&store, |record| record),
            _ => store.schedule(Arm::Unsent),
        });
        let drive = Drive {
            short,
            ..Drive::plain()
        };
        let ran = incarnation(&world, &link, drive);
        let ending = ran.ending.expect("a restart role runs its sequence");
        let record = shard_now(&world.store);
        let bumped = ShardRecord {
            attempts: before.attempts + 1,
            ..before
        };
        let kept = row != "cleared";
        assert_eq!(record == bumped, kept, "{row}: {record:?}");
        assert_eq!(record.checkpoint.is_some(), kept, "{row}");
        assert_eq!(Target::of(&record), Target::of(&bumped), "{row}");
        assert_eq!(bumped.attempts_past_manifest(), COUNT, "{row}: premise");
        let held = Exit::Held {
            recovery: Target::of(&record),
        };
        let refused = Fallback::Refused(StoreError::Refused(denial));
        assert_eq!(
            (ending.exit, ending.left, ending.fallback),
            (held, None, Some(Fell::Back(refused))),
            "{row}: no park"
        );
        assert!(ending.unpublished.is_none(), "{row}");
        let last = link.status.take().expect("the held final status");
        assert_eq!(
            (last.phase, last.ended, last.target),
            (Phase::Held, Some(Label::Held), Some(Target::of(&record))),
            "{row}"
        );
        let entry = last.entry.expect("the final status's entry");
        assert_eq!(
            (entry.metadata, entry.load_cause),
            (Some(Metadata::Unloadable), Some(LoadCause::Saved)),
            "{row}"
        );
        if kept {
            let ran = incarnation(&world, &link, Drive::plain());
            let ending = ran.ending.expect("a restart role runs its sequence");
            let record = shard_now(&world.store);
            let held = Exit::Held {
                recovery: Target::of(&record),
            };
            assert_eq!((ending.exit, ending.left), (held, None), "{row}");
            let fallen = ending.fallback;
            assert!(
                matches!(fallen, Some(Fell::Back(Fallback::Dropped(_)))),
                "{row}: {fallen:?}"
            );
            assert_eq!(record.checkpoint, None, "{row}: the next start's drop");
        }
        cold(&world, row);
    }
}

/// A stop request inside the warm bring-up of a start at the count ends through the park. The request withdraws
/// the bring-up's storage, the bring-up ends held as a withdrawn one does, the count parks that end as it parks
/// every other, and the park reads the stop request ahead of its first role read and ends stopped: the start
/// spends its own bump, Preempt-and-Abort and page fences, and the store takes no request behind the caller's
/// stop.
#[test]
fn a_stop_request_inside_a_warm_bring_up_at_the_count_ends_stopped_through_a_park_of_no_role_read()
{
    let (world, link) = (captured(false), Link::default());
    held_starts(&world, &link, Ends::SlotJob, COUNT - 1);
    let before = spent(&world);
    let drive = Drive {
        stop_at_connect: true,
        park_periods: PERIODS,
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    let line = park_line(&ran, false);
    assert_eq!(park_lines(&ran.lines.1), [&line[..]], "the park began");
    let ending = ran.ending.expect("a restart role runs its sequence");
    let parked = Exit::Refused(Refusal::WarmLoad(Target::of(&shard_now(&world.store))));
    assert_eq!((ending.exit, ending.left), (parked, Some(Exit::Stopped)));
    assert_eq!(ran.recorder.take(), [], "the park issues no role read");
    assert_eq!(spent(&world), one_more(&before));
}

/// A stop of the start's custody that is not proven runs no park at the count. The exit is the park's, since the
/// fallback decides it ahead of the stop, and nothing follows it: no park, no role read, and no line on the sink,
/// which would show a park behind a stop that nobody proved. A line written ahead of the stop's answer, or a
/// park that began behind a refused stop, fails here.
#[test]
fn a_stop_that_is_not_proven_at_the_count_runs_no_park_and_says_no_line() {
    let (world, link) = (captured(false), Link::default());
    held_starts(&world, &link, Ends::SlotJob, COUNT - 1);
    let before = spent(&world);
    let drive = Drive {
        unproven: true,
        ..Drive::plain()
    };
    let (drive, _plant) = drive_of(&world, Ends::SlotJob, drive);
    let ran = incarnation(&world, &link, drive);
    assert_eq!(park_lines(&ran.lines.1), [""; 0]);
    assert!(!ran.events.contains(&"park"), "{:?}", ran.events);
    let ending = ran.ending.expect("a restart role runs its sequence");
    let parked = Exit::Refused(Refusal::WarmLoad(Target::of(&shard_now(&world.store))));
    assert_eq!((ending.exit, ending.left), (parked, None));
    assert_eq!(ran.recorder.take(), [], "no request behind the stop");
    assert_eq!(spent(&world), one_more(&before));
}

/// A successor that takes the shard over holds on the same checkpoint and parks at its first held warm end. The
/// owner's fifth held end parks it, and its caller's stop ends that park. The named standby then takes the shard
/// over through its own incarnation,
/// whose takeover write adds one to the record's figure, and its warm load of the checkpoint ends on the same
/// slot-job plant. The figure the successor's tenure reads stands above the count, so its first end short of
/// `Live` parks it, behind its one takeover write and its page fences, and the record names the successor owner
/// with the checkpoint still named. A count kept by each host for itself would rerun the successor four times.
#[test]
fn a_successor_that_takes_the_shard_over_and_holds_on_the_same_checkpoint_parks_at_its_first_end() {
    let (world, link) = (captured(false), Link::default());
    let seed = shard_now(&world.store);
    assert_eq!(seed.standby, Some(c_host()), "premise: a standby is named");
    held_starts(&world, &link, Ends::SlotJob, COUNT - 1);
    let _ = parked_start(&world, &link, Ends::SlotJob, Drive::plain());
    let successor = World {
        standby: true,
        ..world
    };
    fence_owner(&successor.store);
    let (witness, link) = (witness_of(&successor.store), Link::default());
    let mut deliver = || {
        let _ = link.inbox.deliver(Inbound::Nominate(witness));
    };
    let before = spent(&successor);
    let (drive, _plant) = drive_of(&successor, Ends::SlotJob, nominated(&mut deliver));
    let ran = incarnation(&successor, &link, drive);
    let line = park_line(&ran, false);
    assert_eq!(
        park_lines(&ran.lines.1),
        [&line[..]],
        "the successor's park says its own line"
    );
    let ending = ran.ending.expect("a takeover's tenure ends");
    let record = shard_now(&successor.store);
    let taken = ShardRecord {
        owner: c_host(),
        standby: None,
        attempts: seed.attempts + COUNT + 1,
        ..seed
    };
    assert_eq!(
        record, taken,
        "the takeover's write, with the checkpoint named"
    );
    assert_eq!(
        (ending.exit, ending.left),
        (
            Exit::Refused(Refusal::WarmLoad(Target::of(&record))),
            Some(Exit::Stopped)
        ),
        "the successor's first held warm end parks"
    );
    assert_eq!(first_word(&ending.open), "MetadataOutcome::MetadataFailed");
    let after = spent(&successor);
    assert_eq!(
        (after.attempts, after.fences),
        (before.attempts + 1, one_more(&before).fences),
        "one takeover write and one fence of every page, and none through the park"
    );
}

/// What the host's agent reads through the park, for each class of end, with a standby named on another host
/// and with none. The agent turns once a status period inside the park, over the status the link's cell holds
/// and the shard record. Behind an end that handed a held final status over, a recovery clock that reads
/// untrusted, the agent takes that status at its first turn and nothing after it: the health bit reads false
/// from that turn to the last where the record names a standby, since a held status holds at any age, and true
/// where it names none; every report of the host carries the held entry whole, metadata `unloadable` with the
/// load's refusal and cause at the tenure of the start's own bump, since the agent's latch of a final held status
/// stands outside its freshness rule. Behind an end that handed nothing
/// over, a slot job that panicked and a turn that unwound, the agent takes the `Starting` status and nothing
/// after it, and no report carries an entry of the shard, save where that status carries the label `held`: there
/// every report carries the one entry the agent seals for a process that entered no tenure, the status's phase
/// and label and nothing else observed. Where a standby is named the bit then reads false once
/// the silence passes the restart grace, and from the first turn where that status carries the label `held` of
/// the process's last end, as a start behind a held one does; behind an unwound one it carries `rerun`, and the
/// grace runs. The park publishes nothing in either class.
#[test]
fn through_the_park_the_agent_reads_a_handed_over_hold_as_held_and_a_silent_end_as_silent() {
    const CALLS: u32 = 23;
    let turns_run = (CALLS * PERIODS) as usize;
    assert!(turns_run as u64 * STATUS_US > RESTART_GRACE_US.max(STALE_US));
    for (ends, standby, ended) in [
        (Ends::Clock, true, None),
        (Ends::Clock, false, None),
        (Ends::Clock, true, Some(Label::Held)),
        (Ends::SlotJob, true, None),
        (Ends::SlotJob, false, None),
        (Ends::SlotJob, true, Some(Label::Held)),
        (Ends::SlotJob, false, Some(Label::Held)),
        (Ends::Unwinds, true, None),
        (Ends::Unwinds, false, None),
        (Ends::Unwinds, true, Some(Label::Rerun)),
    ] {
        let row = format!("{ends:?}, a standby named {standby}, behind {ended:?}");
        let world = captured(false);
        let link: &'static Link = Box::leak(Box::default());
        rewrite(&world.store, |record| ShardRecord {
            standby: standby.then(c_host),
            ..record
        });
        held_starts(&world, link, ends, COUNT - 1);
        let holder = *inputs().holder();
        let (mut turn, turns) = watched(holder.host, &world.store, link);
        let drive = Drive {
            park: &mut turn,
            park_calls: CALLS,
            ended,
            ..Drive::plain()
        };
        let ran = parked_start(&world, link, ends, drive);
        assert!(
            ran.ending
                .is_some_and(|ending| ending.unpublished.is_none())
        );
        let target = Target::of(&shard_now(&world.store));
        let handed = ends == Ends::Clock;
        let reports = sealed(&turns);
        let turns = turns.borrow();
        assert_eq!(turns.len(), turns_run, "{row}");
        let first = &turns[0].took[..];
        let [took] = first else {
            panic!("{row}: the agent's first turn took {first:?}");
        };
        let label = if handed { Some(Label::Held) } else { ended };
        let phase = if handed { Phase::Held } else { Phase::Starting };
        assert_eq!(
            (took.phase, took.ended, took.run()),
            (phase, label, run(2)),
            "{row}"
        );
        assert_eq!(took.target, handed.then_some(target), "{row}");
        let held = took
            .entry
            .map(|entry| (entry.metadata, entry.load_refusal, entry.load_cause));
        let unloadable = (
            Some(Metadata::Unloadable),
            Some(LoadRefusal::Unrestorable),
            Some(LoadCause::Clock),
        );
        assert_eq!(held, handed.then_some(unloadable), "{row}");
        let shape = took
            .entry
            .map(|entry| (entry.phase, entry.ended, entry.tenure));
        let own = (Some(Phase::Held), Some(Label::Held), held_tenure(target));
        assert_eq!(shape, handed.then_some(own), "{row}");
        let sealed_entry: Vec<_> = took.entry.into_iter().chain(began_short(took)).collect();
        for (at, (turn, entries)) in turns.iter().zip(&reports).enumerate() {
            let age = at as u64 * STATUS_US;
            assert!(
                at == 0 || turn.took.is_empty(),
                "{row}: turn {at} took a status"
            );
            let silent = !handed && (ended == Some(Label::Held) || age > RESTART_GRACE_US);
            assert_eq!(
                turn.healthy,
                !(standby && (handed || silent)),
                "{row}: turn {at}"
            );
            assert_eq!(entries[..], sealed_entry[..], "{row}: report {at}");
        }
    }
}

/// What the host's agent reads through the park behind a warm load that ended `collided` or `metadata-failed`
/// behind its stage's account, with a standby named on another host and with none. Such a load names no
/// refusal, and its start hands a held final status over all the same, so the park is not silent: four starts
/// end held, the fifth parks, and the agent, which takes one status a turn here, takes the start's `Starting`
/// status at its first turn, the final status at its second and nothing after. The final status reads the
/// load's own label, no refusal, no cause and the account its stage recorded, and every report from that turn
/// on carries its entry; the report of the first turn carries none, or, where the `Starting` status carries the
/// label `held`, the agent's entry for a process that entered no tenure. The agent gives that status no row, so the health bit reads by the `Starting` status
/// ahead of it, as behind an end that handed nothing over: true inside the restart grace and, where a standby
/// is named, false once that status is older, or from the first turn where that status carries the label `held`
/// of the process's last end; the held status of a refused load turns the bit at its
/// first turn whatever that label. A fallback that parked such an end with its handed-over status dropped, or an owner that
/// reported no load behind the account, would seal no entry here.
#[test]
fn through_the_park_the_agent_reads_a_load_that_ended_behind_its_account_by_its_entry_and_its_starting_status()
 {
    const CALLS: u32 = 23;
    let turns_run = (CALLS * PERIODS) as usize;
    assert!(turns_run as u64 * STATUS_US > RESTART_GRACE_US.max(STALE_US));
    for (ends, label, standby, ended) in [
        (Ends::Collides, Metadata::Collided, true, None),
        (Ends::Collides, Metadata::Collided, false, None),
        (Ends::Collides, Metadata::Collided, true, Some(Label::Held)),
        (Ends::Collides, Metadata::Collided, false, Some(Label::Held)),
        (Ends::Unspawned, Metadata::MetadataFailed, true, None),
        (Ends::Unspawned, Metadata::MetadataFailed, false, None),
    ] {
        let row = format!("{ends:?}, a standby named {standby}, behind {ended:?}");
        let world = captured(false);
        let link: &'static Link = Box::leak(Box::default());
        rewrite(&world.store, |record| ShardRecord {
            standby: standby.then(c_host),
            ..record
        });
        held_starts(&world, link, ends, COUNT - 1);
        let holder = *inputs().holder();
        let (mut turn, turns) = watched(holder.host, &world.store, link);
        let drive = Drive {
            park: &mut turn,
            park_calls: CALLS,
            ended,
            ..Drive::plain()
        };
        let ran = parked_start(&world, link, ends, drive);
        let ending = ran.ending.expect("the parked start's end");
        assert_eq!(
            (ending.unpublished, ending.fallback),
            (None, Some(Fell::Back(Fallback::Held(Hold::Outcome)))),
            "{row}"
        );
        let target = Target::of(&shard_now(&world.store));
        let reports = sealed(&turns);
        let turns = turns.borrow();
        assert_eq!(turns.len(), turns_run, "{row}");
        let took: Vec<_> = turns.iter().map(|turn| &turn.took[..]).collect();
        let [[starting], [last], rest @ ..] = &took[..] else {
            panic!("{row}: the agent's first two turns took {:?}", &took[..2]);
        };
        assert!(rest.iter().all(|took| took.is_empty()), "{row}");
        assert_eq!(
            (starting.phase, starting.ended, starting.entry),
            (Phase::Starting, ended, None),
            "{row}"
        );
        assert_eq!(
            (last.phase, last.ended, last.target),
            (Phase::Held, Some(Label::Held), Some(target)),
            "{row}"
        );
        let entry = last.entry.expect("the final status's entry");
        assert!(entry.held_unrefused_load(), "{row}: {entry:?}");
        assert_eq!(
            (entry.metadata, entry.load_refusal, entry.load_cause),
            (Some(label), None, None),
            "{row}"
        );
        assert!(entry.retention.is_some(), "{row}: the account");
        assert_eq!(entry.tenure, held_tenure(target), "{row}");
        for (at, (turn, entries)) in turns.iter().zip(&reports).enumerate() {
            let age = at as u64 * STATUS_US;
            assert_eq!(
                turn.healthy,
                !(standby && (ended == Some(Label::Held) || age > RESTART_GRACE_US)),
                "{row}: turn {at}"
            );
            let expected = match at {
                0 => began_short(starting),
                _ => Some(entry),
            };
            assert_eq!(entries[..], expected.as_slice()[..], "{row}: report {at}");
        }
    }
}
