//! HELD-WARM-PARK of `host::fallback`, driven through whole incarnations: starts of the warm volume's owner
//! whose warm load ends short of `Live` over the same checkpoint, one after another on one store, one
//! reservation table and one medium. Each start runs its own Report, bump, Preempt-and-Abort, second Report and
//! page fences ahead of its load, and the cases count them from the store's history and the table's log.

use super::*;
use crate::host::fallback::Held as Hold;
use crate::storage::DeviceStatus;
use crate::storage::RECOVERY_PANIC;
use crate::storage::device::sim::{Fault, Stage};
use crate::storage::warm_sim::row_unit;

/// The count of the bound, as a number: a warm bring-up that ends short of `Live` parks where its record counts
/// five attempts or more past its manifest.
const COUNT: u32 = 5;

/// The view periods a parked start waits through before its caller's stop: four.
const PERIODS: u32 = 4;

/// What ends a start's warm load short of `Live`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ends {
    /// Every slot job of the load panics: the load ends `MetadataFailed` with no refusal to report.
    SlotJob,
    /// The device fails each read of the checkpoint's first slot unit: the load ends `Unreadable`.
    Read,
    /// The recovery clock's one reading is untrusted: the load ends `Unrestorable` for the clock.
    Clock,
    /// The bring-up's first turn unwinds.
    Unwinds,
}

/// Clears the slot-job plant on return and on unwind.
struct SlotJobs;

impl Drop for SlotJobs {
    fn drop(&mut self) {
        RECOVERY_PANIC.with(|panic| panic.set(false));
    }
}

/// Fails each read of `unit` that the device holds ready at a reading of the turn clock.
fn failing(unit: u32) -> Reading {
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
/// view periods; `None` is a start with no fault. The slot-job plant stands while the returned value lives.
fn drive_of<'d>(world: &World, ends: Option<Ends>, drive: Drive<'d>) -> (Drive<'d>, SlotJobs) {
    let drive = Drive {
        park_periods: PERIODS,
        ..drive
    };
    RECOVERY_PANIC.with(|panic| panic.set(ends == Some(Ends::SlotJob)));
    let drive = match ends {
        None | Some(Ends::SlotJob) => drive,
        Some(Ends::Clock) => Drive {
            untrusted: true,
            ..drive
        },
        Some(Ends::Unwinds) => Drive {
            reading: Box::new(|reading, _, _| {
                if reading == 2 {
                    std::panic::resume_unwind(Box::new("the turn clock unwound"));
                }
            }),
            ..drive
        },
        Some(Ends::Read) => {
            let named = shard_now(&world.store).checkpoint.expect("a checkpoint");
            Drive {
                reading: failing(row_unit(named, 0)),
                ..drive
            }
        }
    };
    (drive, SlotJobs)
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
        Ends::SlotJob => (held, "MetadataOutcome::MetadataFailed"),
        Ends::Read => (held, "LoadRefusal::Unreadable"),
        Ends::Clock => (held, "LoadRefusal::Unrestorable"),
    }
}

/// `starts` starts of the owner over `world` whose warm load ends as `ends` states, each held to what a start
/// under the count leaves: the bring-up's own exit and no park, the record changed by the start's bump alone,
/// and one more of each thing a start spends.
fn held_starts(world: &World, link: &Link, ends: Ends, starts: u32) {
    for start in 1..=starts {
        let (read, before) = (shard_now(&world.store), spent(world));
        let (drive, _plant) = drive_of(world, Some(ends), Drive::plain());
        let ran = incarnation(world, link, drive);
        let ending = ran.ending.expect("a restart role runs its sequence");
        let record = shard_now(&world.store);
        let bumped = ShardRecord {
            attempts: read.attempts + 1,
            ..read
        };
        assert_eq!(record, bumped, "{ends:?}: start {start}");
        let (exit, code) = short_of_live(ends, &record);
        assert_eq!(
            (ending.exit, ending.left, &first_word(&ending.open)[..]),
            (exit, None, code),
            "{ends:?}: start {start} is under the count and ends its process"
        );
        assert_eq!(spent(world), one_more(&before), "{ends:?}: start {start}");
    }
}

/// The start at the count: one more start of the owner over `world` whose warm load ends as `ends` states, behind
/// `COUNT - 1` such starts or more. It is held to the park: the exit parks, the refused open keeps the code of
/// the load's end,
/// the caller's stop takes the driver ahead of the wait, the park ends at the caller's stop request behind
/// [`PERIODS`] view periods whose store requests are role reads alone, and behind the park the record, the
/// coverage pages and the reservation table stand as the start's own sequence left them.
fn parked_start(world: &World, link: &Link, ends: Ends, drive: Drive<'_>) -> Ran {
    let (read, before) = (shard_now(&world.store), spent(world));
    let (drive, _plant) = drive_of(world, Some(ends), drive);
    let ran = incarnation(world, link, drive);
    let ending = ran
        .ending
        .as_ref()
        .expect("a restart role runs its sequence");
    let record = shard_now(&world.store);
    assert!(
        ending.exit.parks(),
        "{ends:?}: the start at the count ended {:?}, which ends its process",
        ending.exit
    );
    let code = short_of_live(ends, &record).1;
    assert_eq!(
        (ending.left.clone(), &first_word(&ending.open)[..]),
        (Some(Exit::Stopped), code),
        "{ends:?}"
    );
    assert_eq!(ran.custody, Some(Handed::Driver), "{ends:?}: no device");
    let bumped = ShardRecord {
        attempts: read.attempts + 1,
        ..read
    };
    assert_eq!(record, bumped, "{ends:?}: the record names the checkpoint");
    assert_eq!(spent(world), one_more(&before), "{ends:?}");
    ran
}

/// The failing history of HELD-WARM-PARK. A planted slot-job panic ends the owner's warm load short of `Live` at
/// start after start over one checkpoint. The starts under the count end their process, as every held warm end
/// did before the bound: each spends one epoch, one fence of every coverage page and one Preempt-and-Abort. The
/// start that brings the record's figure to the count parks: the record still names the checkpoint at that
/// start's `E`, and through four view periods of the park the store takes one role read a period and no write,
/// so `E` and every coverage page stand where the start's own sequence left them. A fallback that reruns every
/// held warm end leaves that start's exit `Held` and fails here.
#[test]
fn a_warm_load_held_at_every_start_parks_at_the_count_and_spends_nothing_through_the_park() {
    let (world, link) = (captured(false), Link::default());
    let seed = shard_now(&world.store);
    held_starts(&world, &link, Ends::SlotJob, COUNT - 1);
    let at_stop = Rc::new(RefCell::new(None));
    let (seen, store) = (Rc::clone(&at_stop), world.store.clone());
    let commits = move || {
        let store = store.0.borrow();
        let pages = 0..seed.pages.get();
        let fences: Vec<usize> = pages
            .map(|page| store.commit_count(&Key::Page(shard(), page)))
            .collect();
        (store.commit_count(&Key::Shard(shard())), fences)
    };
    let reads = commits.clone();
    let drive = Drive {
        stopping: Box::new(move || *seen.borrow_mut() = Some(reads())),
        ..Drive::plain()
    };
    let ran = parked_start(&world, &link, Ends::SlotJob, drive);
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
    assert_eq!(
        at_stop.take(),
        Some(commits()),
        "the shard record and every coverage page hold the versions they held at the stop"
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
        let (drive, _plant) = drive_of(&world, None, Drive::plain());
        let ran = incarnation(&world, &link, drive);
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
