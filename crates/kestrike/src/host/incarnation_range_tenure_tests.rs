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

fn run(fault: Fault, comes: Comes) -> Run {
    let sim = Sim::new(1 << 40);
    sim.renews.store(true, Ordering::Release);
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
        let run = run(fault, Comes::Never);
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
        let run = run(fault, Comes::Behind);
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
