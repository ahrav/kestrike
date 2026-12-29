//! The walks of [`model`] on the owner: the shortest one to each wrong read of each set of rules, and walks drawn by
//! lot, with every answer of the owner held to the model's.

use super::model::{self, Event, Found, Kind as Read, Rules, State, Step};
use super::sets;
use super::{Answer, Kind, OperationId, Outcome, Status, Zone, kind_of, zone};
use crate::storage::seeded::SplitMix64;

/// The life of a walk's objects: longer than any walk, and an [`Event::End`] runs the clock past it.
const LIFE_MS: u32 = 10_000;

struct Walker {
    state: State,
    puts: [Option<OperationId>; 2],
    gets: u64,
    hits: u64,
    /// The hits of a value that the store does not hold, behind the service's repair or not.
    wrong: u64,
}

fn refused(fenced: bool) -> Answer {
    let status = if fenced {
        Status::Contended
    } else {
        Status::InProgress
    };
    Answer::Ended(Outcome::Failed, Some(status))
}

impl Zone<'_, '_> {
    fn walk(&mut self, walker: &mut Walker, rules: Rules, event: Event) {
        let before = walker.state;
        let (state, answer, _) = before.next(rules, event).expect("the event can come");
        let what = format!("{event:?} at {} us", self.now());
        let name = |name: u8| u32::from(name) + 1;
        match event {
            Event::Answer(p) => {
                let save = before.processes[usize::from(p)].save.expect("a save");
                assert!(matches!(save.step, Step::Owing | Step::Fencing));
                let high = save.high(rules).expect("a purge");
                self.purge(p.into(), name(save.name(rules)), high.into());
            }
            Event::Sweep => {
                for (at, high) in before.swept_names(rules) {
                    self.purge(0, name(at), high.into());
                }
            }
            Event::Get(p) => {
                let at = before.asked(rules, p.into()).expect("a name");
                let expected = match answer.expect("a get answers") {
                    0 => Answer::Miss,
                    value => Answer::Value(value.into()),
                };
                assert_eq!(self.get(p.into(), name(at)), expected, "{what} {before:?}");
                walker.gets += 1;
                walker.hits += u64::from(expected != Answer::Miss);
                walker.wrong += u64::from(before.read(rules, p.into()).is_some());
            }
            Event::Put(p) => {
                let at = usize::from(p);
                let fill = before.processes[at].fill.expect("a fill");
                let put = self.put(at, name(fill.name), fill.version.into(), fill.value.into());
                if state.processes[at].fill.is_some() {
                    walker.puts[at] = Some(put);
                    for _ in 0..1_000 {
                        if self.keeps(at) {
                            break;
                        }
                        self.round();
                    }
                    assert!(self.keeps(at), "the owner grants the put: {what}");
                } else {
                    let fence = before.names[usize::from(fill.name)].fence;
                    assert_eq!(self.end(at, put), refused(fill.version <= fence), "{what}");
                }
            }
            Event::Publish(p) => {
                let at = usize::from(p);
                let fill = before.processes[at].fill.expect("a fill");
                let put = walker.puts[at].take().expect("a put");
                let taken = fill.version > before.names[usize::from(fill.name)].fence;
                let expected = if taken { Answer::Done } else { refused(true) };
                assert_eq!(self.land(at, put), expected, "{what} {before:?}");
                self.hosts[at].gate = &[Kind::PutData];
            }
            Event::End(_) => {
                self.ahead_ns += (u64::from(LIFE_MS) + 1_000) * 1_000_000;
                self.rounds(2);
            }
            Event::Save(_)
            | Event::Commit(_)
            | Event::Raise(_)
            | Event::Learn(_)
            | Event::Backup
            | Event::Back
            | Event::WaitOver => {}
        }
        walker.state = state;
    }

    fn keeps(&self, host: usize) -> bool {
        (self.hosts[host].kept.iter()).any(|frame| kind_of(frame) == Some(Kind::PutData))
    }
}

/// Whether the owner can play `event`: a life ends by the clock, which ends the life of every object and of every
/// put on the way.
fn plays(walker: &Walker, event: Event) -> bool {
    let state = &walker.state;
    let sent = |process: &model::Process| process.fill.is_some_and(|fill| fill.sent);
    !matches!(event, Event::End(_))
        || !state.processes.iter().any(sent)
            && state.names.iter().filter(|slot| slot.value != 0).count() == 1
}

/// Runs `walk`, or `steps` events drawn from `seed`, and then a get of each process that can send one.
fn walked(rules: Rules, walk: Option<&[Event]>, (seed, steps): (u64, usize)) -> Walker {
    let mut end = None;
    let mut draws = SplitMix64::new(seed);
    let events = model::events();
    zone(0x0C09, |zone| {
        zone.life_ms = LIFE_MS;
        for host in &mut zone.hosts {
            host.gate = &[Kind::PutData];
        }
        let mut walker = Walker {
            state: State::first(),
            puts: [None; 2],
            gets: 0,
            hits: 0,
            wrong: 0,
        };
        for step in 0..walk.map_or(steps, <[Event]>::len) {
            let event = match walk {
                Some(walk) => walk[step],
                None => {
                    let can = |event: &&Event| {
                        walker.state.next(rules, **event).is_some() && plays(&walker, **event)
                    };
                    let open: Vec<_> = events.iter().filter(can).collect();
                    let Some(count) = std::num::NonZeroU64::new(open.len() as u64) else {
                        break;
                    };
                    *open[(draws.next_u64() % count) as usize]
                }
            };
            zone.walk(&mut walker, rules, event);
        }
        for p in 0..2 {
            if walker.state.next(rules, Event::Get(p)).is_some() {
                let state = walker.state;
                zone.walk(&mut walker, rules, Event::Get(p));
                walker.state = state;
            }
        }
        end = Some(walker);
    });
    end.expect("the walk ran")
}

/// Runs `job` for each number below `count` on the host's processors, in order of the number.
fn spread<T: Send>(count: u64, job: impl Fn(u64) -> T + Sync) -> Vec<T> {
    let next = std::sync::atomic::AtomicU64::new(0);
    let rows = std::sync::Mutex::new(Vec::new());
    let workers = std::thread::available_parallelism().map_or(1, |count| count.get().min(24));
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let at = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if at >= count {
                        break;
                    }
                    let row = job(at);
                    rows.lock().expect("no worker panicked").push((at, row));
                }
            });
        }
    });
    let mut rows = rows.into_inner().expect("no worker panicked");
    rows.sort_by_key(|(at, _)| *at);
    rows.into_iter().map(|(_, row)| row).collect()
}

/// The shortest walks of `found` on the owner: which of a wrong read or a refused fill each ends with.
fn shortest(rules: Rules, found: &Found) -> Vec<(usize, usize)> {
    let mut ran = Vec::new();
    for (kind, walk) in found.walks.iter().enumerate() {
        let Some(walk) = walk else { continue };
        let end = walked(rules, Some(walk), (0, 0));
        if kind < 3 {
            let read = [Read::Old, Read::Lost, Read::Twin][kind];
            let reads = [0, 1].map(|at| end.state.read(rules, at));
            assert!(
                reads.contains(&Some(read)) && end.wrong > 0,
                "{rules:?} {walk:?}"
            );
        } else {
            // The get misses, the process fills with the store's row, and the owner refuses it.
            let mut walk = walk.clone();
            let mut state = end.state;
            for event in [Event::Get(0), Event::Put(0)] {
                match state.next(rules, event) {
                    Some((next, _, _)) => state = next,
                    None => break,
                }
                walk.push(event);
            }
            assert!(state.processes[0].fill.is_none(), "the fill is refused");
            walked(rules, Some(&walk), (0, 0));
        }
        ran.push((kind, walk.len()));
    }
    ran
}

/// Every set of rules: its counts, its shortest bad walks on the owner, and walks by lot.
#[test]
fn outside_rows_of_a_store_that_went_back() {
    let walks: u64 = std::env::var("STORE_WALKS").map_or(4, |walks| walks.parse().unwrap());
    let mut jobs = Vec::new();
    for split in [false, true] {
        for (name, rules) in sets::sets() {
            jobs.push((name, Rules { split, ..rules }));
        }
    }
    let rows = spread(jobs.len() as u64, |at| {
        let (name, rules) = jobs[at as usize];
        let found = model::explore(rules);
        let ran = shortest(rules, &found);
        let (mut gets, mut hits, mut wrong) = (0, 0, 0);
        for seed in 0..walks {
            let wide = Rules { saves: 3, ..rules };
            let end = walked(wide, None, (at << 32 | seed, 40));
            (gets, hits, wrong) = (gets + end.gets, hits + end.hits, wrong + end.wrong);
        }
        format!(
            "STORE {:?} {:?} split={} {name}: states={} rest={} old_lost_twin={:?} shut={} crossed={} walks_on_the_owner={ran:?} drawn={walks} gets={gets} hits={hits} wrong={wrong}",
            rules.recipe,
            rules.learn,
            rules.split,
            found.states,
            found.rest,
            found.reads,
            found.shut,
            found.crossed
        )
    });
    for row in rows {
        println!("{row}");
    }
}
