use super::*;
use crate::host::several::{self, Ground};

const MODULE: &str = "host::incarnation::tests::owner_body::range_tenure";

struct Run {
    sim: Sim,
    over: Over,
    held: Vec<usize>,
    said: Vec<String>,
    beside: Beside,
}

#[derive(Debug, Clone, Copy, Default)]
struct Beside {
    ended: Option<(u32, u64)>,
    asked: Option<(u32, u64)>,
    stopped: bool,
    /// The clock at the two ends of the span of a late run.
    span: Option<(u64, u64)>,
}

impl Fault {
    fn place(self) -> At {
        match self {
            Self::Close => At::Volume,
            Self::Teardown => At::Owner,
            Self::Release | Self::Shutdown => At::Unwound,
            Self::Drain | Self::Table => At::Driver,
            Self::PortStop => At::Port,
            Self::PortGone => At::Unported,
        }
    }

    fn ahead_of_live(self) -> bool {
        matches!(self, Self::Close | Self::Release | Self::Table)
    }

    fn loses_the_port(self) -> bool {
        matches!(self, Self::PortStop | Self::PortGone)
    }
}

/// How many turns of the loop the span of a late run lasts. A clock that nothing held would step at each of them,
/// a backoff in every ten.
const LATE: u32 = 1_000;

/// Runs the loop over owner 0's `fault`. Where `late` is set, the thread of owner 0's body stands in
/// `Rig::ended` from its end to the end of the run's span, `LATE` turns of the loop. The span begins where owner
/// 0's end is told, the thread of owner 1's body has ended, and the loop has had a turn behind that thread's end,
/// in which it joined the thread: from there the loop counts owner 1's backoff, and only the clock holds its next
/// start back. The run keeps the clock's value at both ends of the span.
fn run(fault: Fault, comes: Comes, late: bool) -> Run {
    let sim = Sim::new(1 << 40);
    sim.renews.store(true, Ordering::Release);
    sim.ranges[0].stays.store(late, Ordering::Release);
    let (mut returned, mut from, mut waited) = (false, None, 0);
    let stick = Act::Stick(fault, comes);
    let tenures = if fault.ahead_of_live() { 2 } else { 1 };
    match fault.ahead_of_live() {
        true => sim.act(0, &[Act::Serve, stick]),
        false => sim.act(0, &[stick]),
    }
    let mut beside = Beside::default();
    let mut told = false;
    let mut script = || {
        let own = |range: &Range| {
            let turns = range.turns.load(Ordering::Acquire);
            (turns, range.window_ends.load(Ordering::Acquire))
        };
        let (own, ends) = (own(&sim.ranges[1]), |owner: usize| {
            sim.ranges[owner].ends.load(Ordering::Acquire)
        });
        if !told && fault.ahead_of_live() && sim.turns(0) >= 3 && sim.turns(1) >= 3 {
            told = true;
            sim.ranges[0].word.store(true, Ordering::Release);
        }
        if beside.ended.is_none() && ends(0) == tenures {
            beside.ended = Some(own);
        }
        if late && beside.span.is_none() {
            if let Some(from) = from {
                waited += 1;
                if waited == LATE {
                    beside.span = Some((from, sim.now()));
                    sim.ranges[0].stays.store(false, Ordering::Release);
                }
            } else if returned {
                // The loop had a turn behind the script's reading of the thread's end, and joined the thread
                // in it.
                from = Some(sim.now());
            } else {
                let thread = sim.ranges[1].thread.lock().unwrap();
                let ended = thread
                    .as_ref()
                    .is_none_or(|lives| lives.strong_count() == 0);
                returned = ends(0) == tenures && ends(1) > 0 && ended;
            }
        }
        let from = beside.ended.filter(|_| beside.asked.is_none());
        if from.is_some_and(|(turns, window)| own.0 > turns + 10 && own.1 > window) {
            beside.asked = Some(own);
            sim.ranges[1].word.store(true, Ordering::Release);
        }
        let again = beside.asked.is_some_and(|_| sim.began(1) == 2);
        let back = comes == Comes::Never || sim.began(0) == tenures as usize + 1;
        if again && back && sim.count(&Line::Served(1)) == 2 {
            beside.stopped = true;
            sim.stop.store(true, Ordering::Release);
        }
    };
    let lines = Mutex::new(Vec::new());
    let said = |line: String| lines.lock().unwrap().push(line);
    let ran = looped(&sim, &mut script, |owners| {
        let ran = several::bodies(owners, &Rig(&sim), Ground::Iommu, &said);
        ran.unwrap_or_else(|refused| panic!("a time namespace the cores admit: {refused:?}"))
    });
    Run {
        over: ran.over,
        held: ran.held,
        sim,
        said: lines.into_inner().unwrap(),
        beside,
    }
}

fn stuck_end(run: &Run) -> (Vec<Stuck>, Option<String>) {
    let ends = run.sim.stuck.lock().unwrap();
    let mut own = ends
        .iter()
        .filter(|(owner, stuck, _)| *owner == 0 && !stuck.is_empty());
    let (_, stuck, holds) = own.next().expect("owner 0 ends stuck once").clone();
    assert!(own.next().is_none(), "owner 0 ends stuck once: {ends:?}");
    (stuck, holds)
}

fn parks_its_own_owner_alone(name: &str, fault: Fault) {
    crate::exact_child::run(&format!("{MODULE}::{name}"), DEADLINE, || {
        let run = run(fault, Comes::Never, false);
        let lines = run.sim.lines();
        let (stuck, holds) = stuck_end(&run);
        assert_eq!(
            stuck.iter().map(|stuck| stuck.place).collect::<Vec<_>>(),
            [fault.place()],
            "{stuck:?}"
        );
        let lost = fault.loses_the_port();
        let over = if lost { Over::Done } else { Over::Requested };
        assert_eq!((run.over, &run.held[..]), (over, &[0][..]), "{lines:?}");
        let tenures = if fault.ahead_of_live() { 2 } else { 1 };
        let (kept, .., unproven, undone) = ends(&lines, 0)[tenures - 1];
        assert!(unproven && !undone && kept.arena > 0, "{lines:?}");
        assert_eq!(
            (run.sim.began(0), run.sim.began(1)),
            (tenures, if lost { 1 } else { 2 }),
            "owner 0 starts no more, and owner 1 starts again where no port is lost: {lines:?}"
        );
        assert_eq!(
            ends(&lines, 1)[0],
            (Kept::default(), false, false, false, true),
            "owner 1 stops clean behind owner 0's end: {lines:?}"
        );
        assert_eq!(
            (run.beside.asked.is_some(), run.beside.stopped),
            (true, !lost),
            "owner 1 serves on and renews: {:?}",
            run.beside
        );
        let cause = stuck[0].to_string();
        let holds = holds.expect("an unproven end says what its owner holds");
        assert!(
            holds.starts_with(&format!("{} bytes of its arena", kept.arena))
                && holds.ends_with(&cause),
            "{holds}"
        );
        let last = several::still(0, 2, Some(holds), Ground::Iommu);
        assert_eq!(run.said.last(), Some(&last), "{:?}", run.said);
        let stays = several::stays(0, 2, lost, Ground::Iommu);
        assert_eq!(run.said.iter().filter(|line| **line == stays).count(), 1);
        assert_eq!(
            run.said
                .iter()
                .any(|line| *line == several::unstarted(1, 0)),
            lost,
            "{:?}",
            run.said
        );
        settled(&run.sim, &lines);
    });
}

fn starts_again_behind_the_holder_s_proof(name: &str, fault: Fault) {
    crate::exact_child::run(&format!("{MODULE}::{name}"), DEADLINE, || {
        let run = run(fault, Comes::Behind, false);
        let lines = run.sim.lines();
        let (stuck, holds) = stuck_end(&run);
        assert_eq!((stuck[0].place, holds), (fault.place(), None));
        assert_eq!((run.over, &run.held[..]), (Over::Requested, &[][..]));
        let tenures = if fault.ahead_of_live() { 2 } else { 1 };
        let (.., unproven, undone) = ends(&lines, 0)[tenures - 1];
        assert_eq!((unproven, undone), (false, true), "{lines:?}");
        assert_eq!(run.sim.began(0), tenures + 1, "{lines:?}");
        assert!(run.said.is_empty(), "{:?}", run.said);
        settled(&run.sim, &lines);
    });
}

macro_rules! places {
    ($($parks:ident, $again:ident: $fault:ident;)*) => {$(
        #[test]
        fn $parks() {
            parks_its_own_owner_alone(stringify!($parks), Fault::$fault);
        }

        #[test]
        fn $again() {
            starts_again_behind_the_holder_s_proof(stringify!($again), Fault::$fault);
        }
    )*};
}

places! {
    a_volume_that_does_not_quiesce_parks_its_owner_beside_a_serving_one,
    a_volume_that_does_not_quiesce_and_drains_behind_its_drop_lets_its_owner_start_again: Close;
    a_volume_s_release_that_unwinds_parks_its_owner_beside_a_serving_one,
    a_volume_s_release_that_unwinds_and_drains_behind_its_drop_lets_its_owner_start_again: Release;
    an_owner_that_does_not_shut_down_parks_beside_a_serving_one,
    an_owner_that_does_not_shut_down_and_drains_behind_its_drop_starts_again: Teardown;
    an_owner_s_shutdown_that_unwinds_parks_it_beside_a_serving_one,
    an_owner_s_shutdown_that_unwinds_and_drains_behind_its_drop_lets_it_start_again: Shutdown;
    a_driver_whose_stop_stays_unproven_parks_its_owner_beside_a_serving_one,
    a_driver_whose_stop_stays_unproven_and_drains_behind_its_drop_lets_its_owner_start_again: Drain;
    a_fencer_s_table_that_keeps_a_command_parks_its_owner_beside_a_serving_one,
    a_fencer_s_table_that_keeps_a_command_and_drains_behind_its_drop_lets_its_owner_start_again: Table;
}

#[test]
fn a_port_whose_stop_stays_unproven_parks_its_owner_and_no_owner_starts_again() {
    parks_its_own_owner_alone(
        "a_port_whose_stop_stays_unproven_parks_its_owner_and_no_owner_starts_again",
        Fault::PortStop,
    );
}

#[test]
fn a_stop_that_hands_no_port_back_parks_its_owner_and_no_owner_starts_again() {
    parks_its_own_owner_alone(
        "a_stop_that_hands_no_port_back_parks_its_owner_and_no_owner_starts_again",
        Fault::PortGone,
    );
}

/// The loop learns of owner 0's lost port at the join of owner 0's thread. That thread stands between
/// `Rig::ended` and its return while owner 1 renews, is asked to stop and ends, while the loop joins owner 1's
/// thread, and from there through the run's span of `LATE` turns. The clock stands from owner 0's end to its
/// join, so it reads one value at both ends of the span, owner 1's backoff runs out on no step ahead of that
/// join, and the loop starts owner 1 no more. A fixture that lets an ended range leave the clock's count ahead of
/// the join steps through the span, and the clock differs at its ends: over such a fixture the case read that
/// difference beside one start of owner 1, and no second one. The span begins behind the loop's join of owner
/// 1's thread, so a thread of owner 1 that returns late takes no turn of it.
#[test]
fn an_owner_whose_thread_returns_late_behind_its_lost_port_holds_the_clock_and_no_owner_starts_again()
 {
    let name = "an_owner_whose_thread_returns_late_behind_its_lost_port_holds_the_clock_and_no_owner_starts_again";
    crate::exact_child::run(&format!("{MODULE}::{name}"), DEADLINE, || {
        let run = run(Fault::PortStop, Comes::Never, true);
        let lines = run.sim.lines();
        let stepped = run.beside.span.map(|(from, to)| to - from);
        assert_eq!(
            (run.sim.began(0), run.sim.began(1), stepped),
            (1, 1, Some(0)),
            "owner 1 starts once and the clock stands: the thread of owner 0's body, whose join tells the loop of \
             the lost port, had yet to return while the loop turned {LATE} times behind its join of owner 1's \
             thread: {lines:?}"
        );
        assert_eq!(
            (run.over, &run.held[..]),
            (Over::Done, &[0][..]),
            "{lines:?}"
        );
        settled(&run.sim, &lines);
    });
}
