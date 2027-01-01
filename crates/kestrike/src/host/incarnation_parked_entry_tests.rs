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
/// behind the hook from that authority, and the park publishes its entry under the phase `Parked`. The case
/// holds each parked status and each sealed entry of such a park to a serving state other than `Serving`, for
/// each of the three exits that park.
#[test]
fn a_tenure_its_hook_parks_while_its_authority_serves_publishes_no_entry_that_reads_serving() {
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
        let entries = behind.iter().flat_map(|(_, sealed)| sealed);
        let named = entries.filter(|entry| serves_under_a_park_or_a_hold(entry));
        (row, serve, named.count())
    });
    assert_eq!(
        read,
        [("retire", 0, 0), ("refused", 0, 0), ("retired", 0, 0)],
        "for each exit of the hook: the parked statuses and sealed entries that read `Serving`, of ten, and \
         the sealed entries the comparison names, of six"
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
