//! These cases run an incarnation to an end that publishes a status in the phase `Parked` or `Held`, with its
//! host's agent on the link, and read the owner's entry in each report the agent seals behind it. The roads
//! that the tree's own programs take publish no entry that reads `Serving` under a park or a hold. A served
//! tenure that its duties or its owner's state end withdraws its authority ahead of the park. A park with no
//! served tenure behind it carries no entry, an entry with no serving state, or the state of an authority that
//! did not serve, `Recovering` or `Withdrawn`. A held status carries no serving state. One road publishes such
//! an entry: the hook that `incarnate` takes from its caller can return an exit that parks on a serving turn,
//! and the park then keeps that turn's entry with the state `Serving`, since a parked status keeps the entry
//! of the tenure that ended with the serving state its last turn left ([`VolumeEntry::in_service`] states the
//! rule). The hook of each caller of `incarnate` in the tree returns one exit alone, a fault, which parks
//! nothing. A reader that asks for present service reads [`VolumeEntry::in_service`], which reads the phase
//! ahead of the serving state and is false for each entry of a park or a hold.

use super::unheld_park::{Turns, sealed, watched};
use super::*;
use crate::failover::attachments::{ControlPlane, Unlisted};
use crate::failover::report::VolumeEntry;
use crate::host::agent::tests::serves_under_a_park_or_a_hold;

/// One turn of the host's agent over an incarnation's link: the statuses it took of the cell, and the entries
/// of the owner's shard in the report it sealed behind them, as a report's reader decodes them.
type Read = (Vec<Status>, Vec<VolumeEntry>);

/// What the agent read in each of its turns, in order.
fn read(turns: &Turns) -> Vec<Read> {
    let took: Vec<Vec<Status>> = (turns.borrow().iter())
        .map(|turn| turn.took.clone())
        .collect();
    took.into_iter().zip(sealed(turns)).collect()
}

/// The phase a reading stands under and the serving state of its entry: a status's own phase over the entry it
/// carries, and a sealed entry's phase, which the agent laid over it.
type Reading = (Option<Phase>, Option<State>);

/// The reading of each status the agent took in `turns` that carries an entry.
fn taken(turns: &[Read]) -> Vec<Reading> {
    let statuses = turns.iter().flat_map(|(took, _)| took);
    statuses
        .filter_map(|status| Some((Some(status.phase), status.entry?.serving)))
        .collect()
}

/// The reading of each entry of the owner's shard in the reports of `turns`.
fn reported(turns: &[Read]) -> Vec<Reading> {
    let entries = turns.iter().flat_map(|(_, sealed)| sealed);
    entries.map(|entry| (entry.phase, entry.serving)).collect()
}

/// The control plane's listing of the owner's volume: the owner's own attachment, and a foreign one beside it
/// once `foreign` is set.
struct Listing {
    own: String,
    foreign: Arc<AtomicBool>,
}

impl ControlPlane for Listing {
    fn attachments(&mut self, _: &VolumeId) -> Result<Vec<String>, Unlisted> {
        let foreign = self.foreign.load(Ordering::Acquire);
        let beside = foreign.then(|| "i-0foreign".to_owned());
        Ok(std::iter::once(self.own.clone()).chain(beside).collect())
    }
}

/// What ends a served tenure once its host's agent has sealed the serving owner's entry.
enum End {
    /// The control plane lists a foreign attachment on the volume, which the duties' poll judges.
    Listing,
    /// The caller's hook applies these events to the authority and returns no exit, so the owner's state names
    /// the turn's exit.
    Events(Vec<Event>),
    /// The caller's hook returns the exit this gives for the `(g, owner, E)` the shard record held ahead of the
    /// incarnation.
    Hook(fn(Target) -> Exit),
}

/// A warm restart that served and ended, as its host's agent read it.
struct Served {
    ending: Ending<Recorder, MemLog, (), ()>,
    turns: Vec<Read>,
}

impl Served {
    /// The agent's turns ahead of the first one that took a parked status, and its turns from that one on.
    fn around_the_park(&self) -> (&[Read], &[Read]) {
        let parked = |(took, _): &Read| took.iter().any(|status| status.phase == Phase::Parked);
        let first = self.turns.iter().position(parked);
        self.turns
            .split_at(first.expect("the agent took a parked status"))
    }
}

/// Runs a warm restart to `Live` with its host's agent on the link, and ends the tenure by `end` once the agent
/// has taken, and so sealed, a status of the serving owner whose entry reads `Serving`. The duties publish a
/// status each three turns. The agent turns in each serving turn whose cell holds a status, in each of the
/// park's four calls, and twice behind the incarnation's end.
fn served(end: End) -> Served {
    let world = World::warm(false);
    let link: &'static Link = Box::leak(Box::default());
    let holder = *inputs().holder();
    let (turn, turns) = watched(holder.host, &world.store, link);
    let turn: Rc<RefCell<Box<dyn FnMut()>>> = Rc::new(RefCell::new(Box::new(turn)));
    let (turning, took) = (Rc::clone(&turn), Rc::clone(&turns));
    let sealed_serving = Cell::new(false);
    // One agent turn over the cell's status, and whether the agent has sealed a serving entry of the owner.
    let serves = move || {
        if link.status.waiting() {
            (turning.borrow_mut())();
            let took = took.borrow();
            let last = took.last().expect("the turn that just ran");
            let serving = |status: &Status| {
                let entry = status.entry.filter(|_| status.phase == Phase::Serving);
                entry.is_some_and(|entry| entry.serving == Some(State::Serving))
            };
            sealed_serving.set(sealed_serving.get() || last.took.iter().any(serving));
        }
        sealed_serving.get()
    };
    let listed = Arc::new(AtomicBool::new(false));
    let listing = Listing {
        own: holder.instance.as_str().to_owned(),
        foreign: Arc::clone(&listed),
    };
    let target = Target::of(&shard_now(&world.store));
    let mut ended = false;
    // The turn in which the agent first holds the serving entry ends the tenure's service, once.
    let mut once = move || serves() && !std::mem::replace(&mut ended, true);
    let mut hooked: Option<Box<dyn FnMut(Open) -> Option<Exit>>> = None;
    let mut applying = None;
    match end {
        End::Listing => {
            hooked = Some(Box::new(move |_| {
                if once() {
                    listed.store(true, Ordering::Release);
                }
                None
            }));
        }
        End::Events(events) => {
            let applies: Applying = Box::new(move |_, _| match once() {
                true => events.clone(),
                false => Vec::new(),
            });
            applying = Some(applies);
        }
        End::Hook(exit) => hooked = Some(Box::new(move |_| once().then(|| exit(target)))),
    }
    let parking = Rc::clone(&turn);
    let mut park = move || (parking.borrow_mut())();
    let drive = Drive {
        hooked,
        applying,
        serving: Serving {
            plane: Some(Plane(Box::new(listing))),
            status_us: Some(300),
            ..linked()
        },
        park: &mut park,
        park_calls: 2,
        ..Drive::plain()
    };
    let ran = incarnation(&world, link, drive);
    for _ in 0..2 {
        (turn.borrow_mut())();
    }
    Served {
        ending: ran.ending.expect("a restart role runs its sequence"),
        turns: read(&turns),
    }
}

/// The park's four publications as the agent took them, and the six reports it sealed from the first of them
/// on: four in the park's calls and two behind the incarnation's end, which carry the parked status while its
/// receipt is fresh.
const PARK: (usize, usize) = (4, 6);

/// A served tenure reaches an exit that parks by two roads of the tree's own code, and each withdraws the
/// authority ahead of the exit: the duties' poll, which retires the tenure for a foreign attachment, and the
/// owner's state, which names the request once its authority holds a flip request. The hook applies the
/// event that leaves the authority so here, withdrawn or withdrawn and closed. On each road the agent seals
/// the serving owner's entry under the phase `Serving` first. Each status the park publishes, the first and
/// each one published again, and each report sealed from then on, carries that tenure's entry under the phase
/// `Parked` with the state the authority ended in, and none reads `Serving`.
#[test]
fn a_served_tenure_that_parks_publishes_the_entry_of_an_authority_that_withdrew_or_closed() {
    let withdraw = Event::Withdraw(Withdrawal::ForceDetach);
    let rows = [
        ("the duties' poll", End::Listing, State::Withdrawn),
        (
            "an event of the hook",
            End::Events(vec![withdraw]),
            State::Withdrawn,
        ),
        (
            "a withdrawal and a close of the hook",
            End::Events(vec![withdraw, Event::Close]),
            State::Closed,
        ),
    ];
    for (row, end, state) in rows {
        let served = served(end);
        let ending = &served.ending;
        let exit = &ending.exit;
        assert!(matches!(exit, Exit::Retire(_)), "{row}: {exit:?}");
        assert_eq!(ending.left, Some(Exit::Stopped), "{row}");
        let (ahead, behind) = served.around_the_park();
        let serving = (Some(Phase::Serving), Some(State::Serving));
        assert!(
            reported(ahead).contains(&serving),
            "{row}: a report ahead of the park holds the serving owner's entry: {:?}",
            reported(ahead)
        );
        let (taken, reported) = (taken(behind), reported(behind));
        for (step, (phase, serving)) in taken.iter().chain(&reported).enumerate() {
            assert_eq!(*phase, Some(Phase::Parked), "{row}: step {step}");
            assert_ne!(*serving, Some(State::Serving), "{row}: step {step}");
        }
        let parked = (Some(Phase::Parked), Some(state));
        assert_eq!(taken, vec![parked; PARK.0], "{row}: each parked status");
        assert_eq!(reported, vec![parked; PARK.1], "{row}: each report");
        let entries = behind.iter().flat_map(|(_, sealed)| sealed);
        let named = entries.filter(|entry| serves_under_a_park_or_a_hold(entry));
        assert_eq!(named.count(), 0, "{row}: an entry serves under the park");
    }
}

/// The third road of a served tenure to an exit that parks is the hook `incarnate` takes from its caller: the
/// hook returns the exit on a serving turn, with the authority as it stands. The turn's ending status is built
/// behind the hook from that authority, and the park publishes its entry under the phase `Parked` with the
/// serving state that turn left, `Serving`. A parked status keeps the entry of the tenure that ended, as the
/// text of [`VolumeEntry::in_service`] states the rule, and
/// `a_tenure_its_hook_ends_parks_on_the_status_of_that_turn_behind_the_hook` of `incarnation_tests.rs` asserts
/// that entry on the parked status of this road. This case reads what the road publishes and what a reader
/// takes from it, for each of the three exits that park. Each of the park's four statuses and each of the six
/// entries sealed behind them reads the phase `Parked`, and all ten carry the state `Serving`, so the comparison
/// names each of the six sealed entries. None of the six is in service by [`VolumeEntry::in_service`], which
/// reads the phase ahead of the serving state: a reader that asks present service by it takes no service from
/// this park.
#[test]
fn a_tenure_its_hook_parks_while_its_authority_serves_keeps_serving_under_the_phase_parked_and_is_not_in_service()
 {
    type Parks = fn(Target) -> Exit;
    let retire: Parks = Exit::Retire;
    let refused: Parks = |_| Exit::Refused(Refusal::Restart(restart::Check::Named));
    let retired: Parks = |_| Exit::Retired;
    let rows = [
        ("retire", retire),
        ("refused", refused),
        ("retired", retired),
    ];
    let read = rows.map(|(row, exit)| {
        let served = served(End::Hook(exit));
        let ending = &served.ending;
        assert!(ending.exit.parks(), "{row}: {:?}", ending.exit);
        assert_eq!(ending.left, Some(Exit::Stopped), "{row}");
        let (ahead, behind) = served.around_the_park();
        let serving = (Some(Phase::Serving), Some(State::Serving));
        assert!(
            reported(ahead).contains(&serving),
            "{row}: a report ahead of the park holds the serving owner's entry: {:?}",
            reported(ahead)
        );
        let (taken, reported) = (taken(behind), reported(behind));
        assert_eq!((taken.len(), reported.len()), PARK, "{row}");
        for (step, (phase, _)) in taken.iter().chain(&reported).enumerate() {
            assert_eq!(*phase, Some(Phase::Parked), "{row}: step {step}");
        }
        let serves = |(_, serving): &&Reading| *serving == Some(State::Serving);
        let serve = taken.iter().chain(&reported).filter(serves).count();
        let entries = || behind.iter().flat_map(|(_, sealed)| sealed);
        let named = entries().filter(|entry| serves_under_a_park_or_a_hold(entry));
        let in_service = entries().filter(|entry| entry.in_service());
        (row, serve, named.count(), in_service.count())
    });
    assert_eq!(
        read,
        [
            ("retire", 10, 6, 0),
            ("refused", 10, 6, 0),
            ("retired", 10, 6, 0)
        ],
        "for each exit of the hook: the parked statuses and sealed entries that read `Serving`, of ten; the \
         sealed entries the comparison names, of six; and the sealed entries in service, of six"
    );
}

/// The statuses of one warm restart that served and that its duties' poll then retired, as its host's agent
/// took them of the link's cell, in order: those of the serving owner, the one of the turn that ended the
/// tenure and those of its park. For the cases of other modules that need statuses an owner published.
pub(crate) fn statuses_of_a_retired_tenure() -> Vec<Status> {
    let served = served(End::Listing);
    let statuses = served.turns.iter().flat_map(|(took, _)| took);
    statuses.copied().collect()
}

/// An incarnation that ends with no tenure served, or behind duties that hold no status link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Road {
    /// A fresh acquisition whose connect refuses behind its bump asks to retire (`fresh_request_status`).
    FreshRequest,
    /// A bring-up over a volume of an earlier build's format asks to retire while its authority stands
    /// (`short_request_status`).
    ForeignFormat,
    /// A bring-up whose Report shows a foreign pair holding the reservation withdraws and asks to retire
    /// (`short_request_status`).
    WithdrawnRise,
    /// A restart that finds nobody holding the reservation is refused (`unheld_status`).
    Unheld,
    /// A restart over a shard record whose page cap lies below the empty coverage page is refused
    /// (`uncompletable_status`).
    PageCap,
    /// A role read that returns another shard's name on the owned, active volume reads the role retired, and
    /// the park publishes the `Starting` status as parked.
    NamedElsewhere,
    /// A tenure served under duties that hold no status link is retired by their poll, and the park publishes
    /// the `Starting` status as parked.
    NoLink,
    /// A restart whose bump ends with an unknown reply holds (`held_status`).
    BumpUnknown,
    /// A restart whose bump the client did not send holds (`held_status`).
    BumpUnsent,
    /// A restart whose first Report fails holds (`held_status`).
    FirstReport,
    /// A restart whose second reservation command fails holds behind its bump (`held_status`).
    SecondCommand,
    /// A bring-up whose warm load is refused holds. The shard record moves ahead of its fallback, so the
    /// fallback drops no checkpoint and the final status is handed over (`held_load_status`).
    RefusedLoad,
}

/// Runs the incarnation of `road` with its host's agent on the link: the agent turns in each of a park's four
/// calls and three times behind the incarnation's end.
fn unserved(road: Road) -> (Ending<Recorder, MemLog, (), ()>, Vec<Read>) {
    let warm = || World::warm(false);
    let bump = |arm| {
        let world = warm();
        for _ in 0..5 {
            world.store.schedule(Arm::Pass);
        }
        world.store.schedule(arm);
        world
    };
    let budget = |commands| {
        let world = warm();
        world.registry.borrow_mut().budget = Some(commands);
        world
    };
    let world = match road {
        Road::FreshRequest => World::fresh(),
        Road::ForeignFormat => {
            let world = warm();
            earlier_format(world.media.as_ref().expect("the warm volume's media"));
            world
        }
        Road::Unheld => unheld(),
        Road::PageCap => {
            let world = warm();
            rewrite(&world.store, |record| ShardRecord {
                page_cap: restart::tests::below_the_empty_page(),
                ..record
            });
            world
        }
        Road::NamedElsewhere => {
            let another = inputs().shard().get() + 1;
            let owned = ShardRecord {
                standby: Some(c_host()),
                ..fresh_tests::shard_record(0)
            };
            let stamped = VolumeRecord {
                shard: Some(crate::net::ownership::Shard::new(another).unwrap()),
                ..fresh_tests::volume_record()
            };
            World {
                store: fresh_tests::store(owned, stamped),
                ..World::fresh()
            }
        }
        Road::WithdrawnRise | Road::NoLink => warm(),
        Road::BumpUnknown => bump(Arm::Timeout { commit: false }),
        Road::BumpUnsent => bump(Arm::Unsent),
        Road::FirstReport => budget(0),
        Road::SecondCommand => budget(1),
        Road::RefusedLoad => World::warm(true),
    };
    let link: &'static Link = Box::leak(Box::default());
    let holder = *inputs().holder();
    let (turn, turns) = watched(holder.host, &world.store, link);
    let turn = Rc::new(RefCell::new(turn));
    let parking = Rc::clone(&turn);
    let mut park = move || (parking.borrow_mut())();
    let drive = Drive {
        park: &mut park,
        park_calls: 2,
        ..Drive::plain()
    };
    let (registry, store) = (world.registry.clone(), world.store.clone());
    let drive = match road {
        Road::FreshRequest => Drive {
            refused: Some(SpdkAttachError::Connect),
            ..drive
        },
        // The registrants change at the turn clock's second reading, which stands behind the restart's sequence
        // and ahead of the Report the bring-up's authority judges.
        Road::WithdrawnRise => Drive {
            reading: Box::new(move |reading, _, _| {
                if reading == 2 {
                    let held = vec![registrant(own(), 1, false), registrant(foreign(), 2, true)];
                    registry.borrow_mut().entries = held;
                }
            }),
            ..drive
        },
        Road::NoLink => Drive {
            hooked: Some(Box::new(|_| None)),
            serving: Serving {
                status_us: None,
                ..retiring()
            },
            ..drive
        },
        Road::RefusedLoad => Drive {
            short: Box::new(move || rewrite(&store, |record| record)),
            ..drive
        },
        _ => drive,
    };
    let ran = incarnation(&world, link, drive);
    for _ in 0..3 {
        (turn.borrow_mut())();
    }
    let ending = ran.ending.expect("the incarnation's end");
    (ending, read(&turns))
}

/// A park with no served tenure behind it publishes the status its own end built, and a park behind duties
/// that hold no status link the `Starting` status as parked. Each end is driven here as the tree's code reaches
/// it. The request of a fresh acquisition and the two restart refusals carry an entry that no authority ever
/// stood behind, so it reads no serving state. The request of a bring-up carries the state of the authority in
/// its custody: `Recovering` where the authority stood over a volume of an earlier format, and `Withdrawn`
/// where a Report withdrew it. The park under another shard's name and the park behind unlinked duties carry
/// no entry, and no report holds one. Each of a park's four statuses has the phase `Parked`, and each entry
/// the agent took or sealed reads the phase `Parked` beside a serving state other than `Serving`.
#[test]
fn a_park_with_no_served_tenure_behind_it_publishes_no_entry_that_reads_serving() {
    type Exits = fn(&Exit) -> bool;
    let retire: Exits = |exit| matches!(exit, Exit::Retire(_));
    let refused: Exits = |exit| matches!(exit, Exit::Refused(Refusal::Restart(_)));
    let retired: Exits = |exit| *exit == Exit::Retired;
    // The four publications of a park, and the seven reports that carry an entry of them: four in the park's
    // calls and three behind the incarnation's end.
    let (publications, reports) = (4, 7);
    let rows = [
        (Road::FreshRequest, retire, Some(None)),
        (Road::ForeignFormat, retire, Some(Some(State::Recovering))),
        (Road::WithdrawnRise, retire, Some(Some(State::Withdrawn))),
        (Road::Unheld, refused, Some(None)),
        (Road::PageCap, refused, Some(None)),
        (Road::NamedElsewhere, retired, None),
        (Road::NoLink, retire, None),
    ];
    for (road, exits, entry) in rows {
        let (ending, turns) = unserved(road);
        assert!(exits(&ending.exit), "{road:?}: {:?}", ending.exit);
        assert_eq!(ending.left, Some(Exit::Stopped), "{road:?}");
        let statuses: Vec<&Status> = turns.iter().flat_map(|(took, _)| took).collect();
        assert_eq!(statuses.len(), publications, "{road:?}");
        for status in statuses {
            assert_eq!(status.phase, Phase::Parked, "{road:?}");
        }
        let (taken, reported) = (taken(&turns), reported(&turns));
        for (step, (phase, serving)) in taken.iter().chain(&reported).enumerate() {
            assert_eq!(*phase, Some(Phase::Parked), "{road:?}: step {step}");
            assert_ne!(*serving, Some(State::Serving), "{road:?}: step {step}");
        }
        let parked = entry.map(|state| (Some(Phase::Parked), state));
        let each = |count| parked.map_or(Vec::new(), |parked| vec![parked; count]);
        assert_eq!(taken, each(publications), "{road:?}: each parked status");
        assert_eq!(reported, each(reports), "{road:?}: each report");
        let entries = turns.iter().flat_map(|(_, sealed)| sealed);
        let named = entries.filter(|entry| serves_under_a_park_or_a_hold(entry));
        assert_eq!(named.count(), 0, "{road:?}: an entry serves under the park");
    }
}

/// An incarnation that ends held hands over one final status with the phase `Held`: a restart held behind its
/// bump or at a reservation command, whose status `held_status` builds, and a bring-up held on a refused warm
/// load, whose status `held_load_status` builds. Neither builder reads an authority, so the entry carries no
/// serving state. The agent takes that status behind the incarnation's end, and each report it seals from
/// then on holds the entry under the phase `Held` with no serving state.
#[test]
fn a_held_status_reaches_its_host_s_report_with_no_serving_state() {
    let rows = [
        (Road::BumpUnknown, false),
        (Road::BumpUnsent, false),
        (Road::FirstReport, false),
        (Road::SecondCommand, false),
        (Road::RefusedLoad, true),
    ];
    for (road, load) in rows {
        let (ending, turns) = unserved(road);
        let exit = &ending.exit;
        assert!(matches!(exit, Exit::Held { .. }), "{road:?}: {exit:?}");
        assert_eq!(ending.left, None, "{road:?}: a hold parks nothing");
        let statuses = turns.iter().flat_map(|(took, _)| took);
        let held: Vec<&Status> = statuses
            .filter(|status| status.phase == Phase::Held)
            .collect();
        assert_eq!(held.len(), 1, "{road:?}: the one final status");
        let entry = held[0].entry.expect("the final status carries its entry");
        assert_eq!(
            (entry.phase, entry.serving),
            (Some(Phase::Held), None),
            "{road:?}: the status's entry"
        );
        assert!(entry.held_shape().is_some(), "{road:?}: a held shape");
        assert_eq!(entry.held_load(), load, "{road:?}: the builder's shape");
        let reported = reported(&turns);
        assert!(reported.len() >= 2, "{road:?}: {reported:?}");
        for (step, reading) in reported.iter().enumerate() {
            let expected = (Some(Phase::Held), None);
            assert_eq!(*reading, expected, "{road:?}: report {step}");
        }
        let entries = turns.iter().flat_map(|(_, sealed)| sealed);
        let named = entries.filter(|entry| serves_under_a_park_or_a_hold(entry));
        assert_eq!(named.count(), 0, "{road:?}: an entry serves under the hold");
    }
}
