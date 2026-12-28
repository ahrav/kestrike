use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::super::super::replay_control;
use super::starts::leaked;
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Event {
    Call(Act),
    Detached(bool),
    Leave(bool),
    Arrive(bool, &'static str),
    Reboot(Option<&'static str>, Option<&'static str>),
    Cut(bool, usize),
    Slip(bool, bool),
}

const PLACES: [&str; 3] = [X, Y, Z];

type Held = Option<(&'static str, String, String)>;
type Named = Option<(String, bool)>;
type Key = ([Held; 2], [Named; 2]);

struct Live {
    host: Host,
    at: [Option<&'static str>; 2],
    boots: usize,
}

struct Graph {
    cuts: bool,
    slips: bool,
    sets: [Holds; 2],
    boots: Vec<&'static str>,
    names: [bool; 2],
    one: bool,
}

struct Edge {
    from: usize,
    to: usize,
    event: Event,
    line: String,
    foreign: Vec<(String, String)>,
}

fn slot(sets: [Holds; 2], b: bool) -> Device {
    match sets[usize::from(b)].disk {
        Some(_) => Device::DiskOf(b),
        None => Device::EniOf(b),
    }
}

fn interface_leaves(world: &World, b: bool, bdf: &str) {
    let host = &world.fixture.host;
    let on_vfio = world.driver(bdf).as_deref() == Some("vfio-pci");
    strip_eni(&world.fixture, if b { "ens7" } else { ENI_NETDEV }, bdf);
    if on_vfio {
        fs::remove_file(world.group_node(bdf)).unwrap();
        let group = format!("class/vfio/noiommu-{}", group_of(bdf));
        fs::remove_dir_all(host.sys.join(group)).unwrap();
    }
}

fn layout(sets: [Holds; 2], at: [Option<&'static str>; 2]) -> Layout {
    let mut layout: Layout = vec![(slot(sets, false), at[0]), (slot(sets, true), at[1])];
    for device in [Device::Root, Device::Primary] {
        layout.push((device, Some(recorded(device))));
    }
    layout
}

impl Graph {
    fn start(&self) -> Live {
        let at = [Some(X), Some(Y)];
        let mut host = Host::new(self.sets, &layout(self.sets, at), self.boots[0], false);
        host.names = self.names;
        host.one = self.one;
        Live { host, at, boots: 0 }
    }

    fn step(&self, mut live: Live, event: Event) -> (Live, String, Vec<(String, String)>) {
        let (mut line, mut writes) = (String::new(), Vec::new());
        match event {
            Event::Call(act) => {
                let (said, status, wrote) = live.host.act(act);
                line = format!("{said} {status}");
                writes = wrote;
            }
            Event::Detached(b) => {
                let binder = live.host.world.tool(owner(b));
                let others: Vec<PathBuf> = (self.names[usize::from(b)])
                    .then(|| live.host.world.dir(owner(!b)))
                    .into_iter()
                    .collect();
                let ended = binder
                    .release_expecting(&others, live.host.bound_volume(b), true)
                    .0;
                line = match ended {
                    Ok(Released::Cleared { .. }) => "cleared 0".to_owned(),
                    Ok(released) => format!("{released:?} 0"),
                    Err(error) => format!("{error} 1"),
                };
                writes = binder.kernel.writes.take();
            }
            Event::Slip(b, earlier) => {
                let names = std::mem::replace(&mut live.host.names, [false, false]);
                let act = if earlier { Act::Unit(b) } else { Act::Bind(b) };
                let (said, status, wrote) = live.host.act(act);
                live.host.names = names;
                line = format!("{said} {status}");
                writes = wrote;
            }
            Event::Leave(b) => {
                let at = live.at[usize::from(b)].take().unwrap();
                match slot(self.sets, b) {
                    Device::DiskOf(_) => live.host.world.leave(at),
                    _ => interface_leaves(&live.host.world, b, at),
                }
            }
            Event::Arrive(b, at) => {
                live.host.place(slot(self.sets, b), at);
                live.at[usize::from(b)] = Some(at);
            }
            Event::Cut(b, n) => {
                let at = live.at[usize::from(b)].unwrap();
                let stood = key(&live).0[usize::from(!b)].clone();
                let written = [
                    leaked(format!("{at}/driver_override=vfio-pci")),
                    leaked(format!("nvme/unbind={at}")),
                    leaked(format!("vfio-pci/bind={at}")),
                ];
                let ahead = (n == 6).then(|| {
                    replay_control::ahead_of("republish", || std::panic::panic_any("killed"))
                });
                let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    live.host.act_with(Act::Unit(b), |binder| match n {
                        0..=2 => {
                            let die: Box<dyn FnOnce()> =
                                Box::new(|| std::panic::panic_any("killed"));
                            binder.kernel.after_write.replace(Some((written[n], die)));
                        }
                        3..=5 => {
                            binder.kernel.fail.replace(Some(written[n - 3]));
                        }
                        _ => {
                            binder.kernel.fail.replace(Some(written[1]));
                        }
                    })
                }));
                drop(ahead);
                line = match ended {
                    Ok((said, status, _)) => format!("{said} {status}"),
                    Err(_) => "killed".to_owned(),
                };
                if key(&live).0[usize::from(!b)] != stood {
                    writes.push((format!("{stood:?}"), "changed".to_owned()));
                }
            }
            Event::Reboot(a, b) => {
                let records = live.host.world.records();
                let boots = live.boots + 1;
                let walk = Walk {
                    sets: self.sets,
                    records,
                    layout: layout(self.sets, [a, b]),
                    replaced: false,
                    boot: self.boots[boots],
                };
                let mut host = walk.host();
                host.names = self.names;
                host.one = self.one;
                live = Live {
                    host,
                    at: [a, b],
                    boots,
                };
            }
        }
        (live, line, writes)
    }

    fn replay(&self, path: &[Event]) -> Live {
        path.iter()
            .fold(self.start(), |live, &event| self.step(live, event).0)
    }

    fn events(&self, live: &Live) -> Vec<Event> {
        let mut events = Vec::new();
        for b in [false, true] {
            events.extend([Act::Unit(b), Act::Bind(b), Act::Release(b)].map(Event::Call));
            if self.sets[usize::from(b)].disk.is_some() {
                events.push(Event::Detached(b));
            }
            match live.at[usize::from(b)] {
                Some(_) => events.push(Event::Leave(b)),
                None => events.extend(
                    (PLACES.into_iter())
                        .filter(|at| !live.at.contains(&Some(at)))
                        .map(|at| Event::Arrive(b, at)),
                ),
            }
        }
        for b in [false, true] {
            if self.slips {
                events.extend([false, true].map(|earlier| Event::Slip(b, earlier)));
            }
            if self.cuts && live.at[usize::from(b)].is_some() {
                events.extend((0..7).map(|n| Event::Cut(b, n)));
            }
        }
        let places = || PLACES.into_iter().map(Some).chain([None]);
        for a in places() {
            for b in places().filter(|b| b.is_none() || *b != a) {
                events.push(Event::Reboot(a, b));
            }
        }
        events
    }
}

fn key(live: &Live) -> Key {
    let world = &live.host.world;
    let held = live.at.map(|at| {
        at.map(|bdf| {
            let driver = world.driver(bdf).unwrap_or_else(|| "none".to_owned());
            let stated = world.fixture.host.driver_override(bdf).flatten();
            (bdf, driver, stated.unwrap_or_default())
        })
    });
    let named = [false, true].map(|b| {
        live.host.record(b).map(|record| {
            let disk = record.nvme.map(|nvme| nvme.bdf);
            let named = disk.or(record.eni.map(|eni| eni.eni.bdf));
            (named.unwrap(), record.boot == live.host.boot)
        })
    });
    (held, named)
}

fn whole(key: &Key, one: bool) -> [bool; 2] {
    [0, 1].map(|b| {
        let (Some((at, driver, _)), Some((bdf, now))) =
            (&key.0[if one { 0 } else { b }], &key.1[b])
        else {
            return false;
        };
        *now && at == bdf && driver == "vfio-pci"
    })
}

fn explored(graph: &Graph) -> (Vec<(Key, Vec<Event>)>, Vec<Edge>) {
    let mut states = vec![(key(&graph.start()), Vec::new())];
    let mut seen = HashMap::from([(states[0].0.clone(), 0)]);
    let mut edges = Vec::new();
    let mut level = 0..1;
    while !level.is_empty() {
        let next = AtomicUsize::new(level.start);
        let found = Mutex::new(Vec::new());
        let threads = std::thread::available_parallelism().unwrap().get();
        std::thread::scope(|scope| {
            for _ in 0..threads {
                scope.spawn(|| {
                    loop {
                        let from = next.fetch_add(1, Ordering::Relaxed);
                        if from >= level.end {
                            return;
                        }
                        let path: &[Event] = &states[from].1;
                        for event in graph.events(&graph.replay(path)) {
                            let live = graph.replay(path);
                            let stood = live.at;
                            let (live, line, writes) = graph.step(live, event);
                            let caller = match event {
                                Event::Call(
                                    Act::Unit(b) | Act::Alone(b) | Act::Bind(b) | Act::Release(b),
                                )
                                | Event::Detached(b)
                                | Event::Slip(b, _) => Some(b),
                                _ => None,
                            };
                            let other = caller.and_then(|b| stood[usize::from(!b || graph.one)]);
                            let foreign = (writes.into_iter())
                                .filter(|(path, value)| {
                                    value == "changed"
                                        || other
                                            .is_some_and(|bdf| path.contains(bdf) || value == bdf)
                                })
                                .collect();
                            let entry = (from, event, key(&live), line, foreign);
                            found.lock().unwrap().push(entry);
                        }
                    }
                });
            }
        });
        let start = states.len();
        for (from, event, key, line, foreign) in found.into_inner().unwrap() {
            let to = *seen.entry(key.clone()).or_insert_with(|| {
                let mut path: Vec<Event> = states[from].1.clone();
                path.push(event);
                states.push((key, path));
                states.len() - 1
            });
            edges.push(Edge {
                from,
                to,
                event,
                line,
                foreign,
            });
        }
        level = start..states.len();
    }
    (states, edges)
}

fn settles(count: usize, edges: &[Edge], done: &[bool], acts: impl Fn(Event) -> bool) -> Vec<bool> {
    let mut reach: Vec<bool> = done.to_vec();
    assert_eq!(reach.len(), count);
    loop {
        let mut moved = false;
        for edge in edges.iter().filter(|edge| acts(edge.event)) {
            if reach[edge.to] && !reach[edge.from] {
                reach[edge.from] = true;
                moved = true;
            }
        }
        if !moved {
            return reach;
        }
    }
}

fn walked_whole(sets: [Holds; 2], names: [bool; 2], one: bool, cuts: bool) {
    let boots = (0..64)
        .map(|n| leaked(format!("6f2a9a1c-0000-4000-8000-0000000001{n:02x}")))
        .collect();
    let graph = Graph {
        cuts: cuts && !one,
        slips: cuts && one,
        sets,
        boots,
        names,
        one,
    };
    let (states, edges) = explored(&graph);
    let head = format!("{sets:?} names {names:?} one volume {one}");
    println!(
        "GRAPH | {head} | states {} | edges {}",
        states.len(),
        edges.len()
    );
    let mut moved: BTreeMap<String, (usize, String)> = BTreeMap::new();
    for edge in edges.iter().filter(|edge| !edge.foreign.is_empty()) {
        let kinds: Vec<String> = (edge.foreign.iter())
            .map(|(path, value)| {
                let last = path.rsplit('/').take(2).collect::<Vec<_>>();
                let place = if path.contains("devices/") {
                    last[0]
                } else {
                    path
                };
                let value = if value.contains(':') {
                    "<address>"
                } else {
                    value.trim()
                };
                format!("{place}={value}")
            })
            .collect();
        let what = format!("{:?} {} {kinds:?}", edge.event, edge.line);
        let from = format!("{:?} by {:?}", states[edge.from].0, states[edge.from].1);
        moved.entry(what).or_insert((0, from)).0 += 1;
    }
    for (what, (count, from)) in &moved {
        println!("FOREIGN | {head} | {count} | {what} | first {from}");
    }
    let attached = |key: &Key| [0, 1].map(|b| key.0[b].is_some());
    let done: Vec<bool> = (states.iter())
        .map(|(key, _)| {
            let (whole, attached) = (whole(key, one), attached(key));
            match one {
                true => !attached[0] || whole[0] || whole[1],
                false => (0..2).all(|b| whole[b] || !attached[b]),
            }
        })
        .collect();
    let call = |event: Event| matches!(event, Event::Call(_) | Event::Detached(_));
    let units = |event: Event| matches!(event, Event::Call(Act::Unit(_)));
    let by_calls = settles(states.len(), &edges, &done, call);
    let by_units = settles(states.len(), &edges, &done, units);
    let behind_a_reboot: Vec<bool> = (states.iter())
        .map(|((held, named), _)| {
            (named.iter()).all(|record| record.as_ref().is_none_or(|(_, now)| !now))
                && named.iter().any(Option::is_some)
                && (held.iter()).all(|at| {
                    at.as_ref()
                        .is_none_or(|(_, driver, _)| driver != "vfio-pci")
                })
        })
        .collect();
    let every_record: Vec<bool> = (states.iter().zip(&behind_a_reboot))
        .map(|(((held, named), _), behind)| {
            *behind
                && match one {
                    true => held[0].is_some(),
                    false => (0..2).all(|b| held[b].is_none() || named[b].is_some()),
                }
        })
        .collect();
    for (name, reach) in [("calls", &by_calls), ("units", &by_units)] {
        let count = |of: &dyn Fn(usize) -> bool| {
            let all: Vec<usize> = (0..states.len()).filter(|&i| of(i)).collect();
            let stuck = all.iter().filter(|&&i| !reach[i]).count();
            format!("{stuck} of {}", all.len())
        };
        println!(
            "STUCK | {head} | by {name} | {} states | {} behind a reboot | {} there with a record for each attached",
            count(&|_| true),
            count(&|i| behind_a_reboot[i]),
            count(&|i| every_record[i]),
        );
        for i in (0..states.len()).filter(|&i| !reach[i] && (every_record[i] || name == "calls")) {
            println!(
                "STATE | {head} | by {name} | {:?} | {:?}",
                states[i].0, states[i].1
            );
        }
    }
    let mut stood = 0;
    for edge in edges
        .iter()
        .filter(|edge| !matches!(edge.event, Event::Reboot(..)))
    {
        let caller = match edge.event {
            Event::Call(Act::Unit(b) | Act::Alone(b) | Act::Bind(b) | Act::Release(b))
            | Event::Detached(b)
            | Event::Cut(b, _)
            | Event::Slip(b, _) => b,
            _ => continue,
        };
        let other = usize::from(one || !caller);
        let (from, to) = (&states[edge.from].0.0[other], &states[edge.to].0.0[other]);
        let moved = from != to;
        stood += usize::from(!moved);
        if moved && names != [false, false] {
            panic!("{head}: {:?} moved {from:?} to {to:?}", edge.event);
        }
    }
    println!(
        "STOOD | {head} | {stood} acts left the other device's driver and override as they were"
    );
    let cleared =
        |(path, value): &(String, String)| path.ends_with("/driver_override") && value == "\n";
    if names == [true, true] {
        for edge in &edges {
            let (from, foreign) = (&states[edge.from].0, &edge.foreign);
            assert!(
                foreign.iter().all(cleared),
                "{from:?} {:?}: {foreign:?}",
                edge.event
            );
        }
    }
}

#[test]
fn two_owners_through_every_order_of_acts_moves_and_reboots() {
    for sets in [[EBS, EBS], [EBS, NVME]] {
        walked_whole(sets, [true, true], false, false);
    }
}

#[test]
fn two_owners_who_do_not_name_each_other_through_every_order() {
    for names in [[true, false], [false, true], [false, false]] {
        walked_whole([EBS, EBS], names, false, false);
    }
}

#[test]
fn one_volume_and_two_directories_through_every_order() {
    walked_whole([EBS, EBS], [true, true], true, false);
}

#[test]
fn owners_of_interfaces_through_every_order() {
    for sets in [[ENI_ALONE, ENI_ALONE], [EBS, ENI_ALONE]] {
        walked_whole(sets, [true, true], false, false);
    }
}

#[test]
fn two_owners_with_killed_and_failed_runs_through_every_order() {
    let reported = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| ()));
    walked_whole([EBS, EBS], [true, true], false, true);
    std::panic::set_hook(reported);
}

#[test]
fn one_volume_and_two_directories_with_a_bind_that_leaves_the_other_out() {
    walked_whole([EBS, EBS], [true, true], true, true);
}
