use std::collections::BTreeMap;

use super::*;

const SECOND: u64 = super::super::observe::S;
const TICKS: usize = 60;
const STAGED: usize = 4;
const NONE: [usize; 0] = [];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Event {
    Nothing,
    NewLoop,
    UnitRestart,
    Gap(u64),
    OwnerQuiet(usize),
    StandbyQuiet(usize),
    OwnerUnhealthy(Option<usize>),
    OwnerLost,
}

struct Told {
    named: Vec<Option<Host>>,
    slots: Vec<Option<Host>>,
    rows: Vec<String>,
    steps: Vec<(usize, &'static str, Host)>,
}

impl Told {
    fn names(&self, host: Host) -> Vec<usize> {
        let ticks = 0..self.named.len();
        ticks
            .filter(|&tick| self.named[tick] == Some(host))
            .collect()
    }

    fn holds(&self, host: Host) -> Vec<usize> {
        let ticks = 0..self.slots.len();
        ticks
            .filter(|&tick| self.slots[tick] == Some(host))
            .collect()
    }

    fn labels(&self, ticks: &[usize]) -> BTreeMap<String, usize> {
        let mut labels = BTreeMap::new();
        for &tick in ticks {
            *labels.entry(self.rows[tick].clone()).or_default() += 1;
        }
        labels
    }

    fn protected(&self, ticks: &[usize]) -> usize {
        let label = format!("{PROTECTED:?}");
        self.labels(ticks).get(&label).copied().unwrap_or(0)
    }
}

fn latent(hosts: u64) -> (Cell, Host, Host) {
    let (mut cell, first, successor) = succeeding(hosts);
    cell.fixture.stopped.clear();
    cell.fixture.stopped.insert((successor.get(), 1));
    for at in 0..STAGED {
        let (survey, named, slot) = tick(&mut cell);
        let steps = kinds(&survey);
        assert!(steps.iter().all(|step| step.0 != "designate"), "{steps:?}");
        assert_eq!((named, slot), (Some(first), Some(successor)), "tick {at}");
    }
    assert!(cell.volume(1).enrolled(successor).is_some());
    (cell, first, successor)
}

fn settled(hosts: u64) -> (Cell, Host) {
    let mut cell = designated(hosts);
    let first = cell.shard(1).standby.unwrap();
    for _ in 0..31 {
        tick(&mut cell);
    }
    (cell, first)
}

fn follow(cell: &mut Cell, event: Event, ticks: usize) -> Told {
    let owner = cell.shard(1).owner.get();
    let standby = cell.shard(1).standby.unwrap().get();
    let mut told = Told {
        named: Vec::new(),
        slots: Vec::new(),
        rows: Vec::new(),
        steps: Vec::new(),
    };
    match event {
        Event::Nothing => {}
        Event::NewLoop => cell.restart(),
        Event::UnitRestart => {
            cell.now_us += 75 * SECOND;
            cell.restart();
        }
        Event::Gap(seconds) => cell.now_us += seconds * SECOND,
        Event::OwnerQuiet(_) => cell.silent.push(owner),
        Event::StandbyQuiet(_) => cell.silent.push(standby),
        Event::OwnerUnhealthy(_) => assert!(cell.fixture.unhealthy.insert(owner)),
        Event::OwnerLost => cell.lose(owner),
    }
    for at in 0..ticks {
        match event {
            Event::OwnerQuiet(quiet) if at == quiet => cell.silent.retain(|&n| n != owner),
            Event::StandbyQuiet(quiet) if at == quiet => cell.silent.retain(|&n| n != standby),
            Event::OwnerUnhealthy(Some(unwell)) if at == unwell => {
                assert!(cell.fixture.unhealthy.remove(&owner));
            }
            _ => {}
        }
        let (survey, named, slot) = tick(cell);
        told.named.push(named);
        told.slots.push(slot);
        told.rows.push(format!("{:?}", state_of(survey.plan(), 1)));
        let steps = kinds(&survey).into_iter();
        told.steps
            .extend(steps.map(|(kind, host)| (at, kind, host)));
    }
    told
}

fn show(name: &str, told: &Told, first: Host, successor: Option<Host>) {
    let on_successor = successor.map(|host| told.names(host)).unwrap_or_default();
    let back = on_successor.last().map(|last| last + 1);
    println!(
        "== {name}: ticks that end with the first standby named {}; with the successor named {:?}..{:?} ({} ticks); the successor holds the slot on {:?}; rows on those ticks {:?}; all rows {:?}; steps {:?}",
        told.names(first).len(),
        on_successor.first(),
        back,
        on_successor.len(),
        successor.map(|host| span(&told.holds(host))),
        told.labels(&on_successor),
        told.labels(&(0..told.named.len()).collect::<Vec<_>>()),
        told.steps,
    );
}

fn span(ticks: &[usize]) -> String {
    match (ticks.first(), ticks.last()) {
        (Some(first), Some(last)) => format!("{first}..={last} ({})", ticks.len()),
        _ => "none".to_owned(),
    }
}

fn staged(hosts: u64, event: Event) -> (Told, Host, Host) {
    let (mut cell, first, successor) = latent(hosts);
    let told = follow(&mut cell, event, TICKS);
    let name = format!("{hosts} hosts, a successor with no process, {event:?}");
    show(&name, &told, first, Some(successor));
    (told, first, successor)
}

const EVENTS: [(Event, Option<usize>); 15] = [
    (Event::Nothing, Some(8)),
    (Event::Gap(20), Some(6)),
    (Event::Gap(30), Some(5)),
    (Event::Gap(100), Some(0)),
    (Event::NewLoop, Some(11)),
    (Event::UnitRestart, Some(11)),
    (Event::OwnerQuiet(1), Some(8)),
    (Event::OwnerQuiet(3), Some(8)),
    (Event::OwnerQuiet(4), Some(8)),
    (Event::OwnerQuiet(6), Some(8)),
    (Event::StandbyQuiet(4), Some(14)),
    (Event::OwnerUnhealthy(Some(1)), Some(8)),
    (Event::OwnerUnhealthy(Some(3)), Some(8)),
    (Event::OwnerUnhealthy(None), Some(8)),
    (Event::OwnerLost, None),
];

#[test]
fn a_successor_with_no_process_takes_no_designation_through_each_event_and_yields_its_slot() {
    for hosts in [6, 12] {
        for (event, back) in EVENTS {
            let (told, first, successor) = staged(hosts, event);
            let told_of = format!("{hosts}: {event:?}");
            assert_eq!(told.names(first).len(), TICKS, "{told_of}");
            assert_eq!(told.names(successor), NONE, "{told_of}");
            let held: Vec<usize> = (0..back.unwrap_or(TICKS)).collect();
            assert_eq!(told.holds(successor), held, "{told_of}");
            let steps: Vec<_> = back.map(|at| (at, "reserve", first)).into_iter().collect();
            assert_eq!(told.steps, steps, "{told_of}");
            let behind: Vec<usize> = (back.map_or(TICKS, |at| at + 1)..TICKS).collect();
            assert_eq!(told.protected(&behind), behind.len(), "{told_of}");
        }
    }
}

#[test]
fn the_twin_with_no_successor_keeps_its_standby_through_each_event() {
    for hosts in [6, 12] {
        for (event, _) in EVENTS {
            let (mut twin, first) = settled(hosts);
            let told = follow(&mut twin, event, TICKS);
            show(
                &format!("{hosts} hosts, the twin, {event:?}"),
                &told,
                first,
                None,
            );
            assert_eq!(told.names(first).len(), TICKS, "{hosts}: {event:?}");
            assert_eq!(told.steps, [], "{hosts}: {event:?}");
        }
    }
}
