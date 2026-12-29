//! The walks of [`model`] on the owner: the shortest one to each wrong answer of each set of rules, and walks drawn by
//! lot, with every answer of the owner held to the model's.

use super::model::{self, Event, Found, Rules, State, Step, Way};
use super::sets;
use super::{Answer, FENCED, Kind, OperationId, Outcome, Status, Zone, kind_of, zone};
use crate::storage::seeded::SplitMix64;

/// The life of a walk's objects: longer than any walk, and an [`Event::End`] runs the clock past it.
const LIFE_MS: u32 = 10_000;

struct Walker {
    state: State,
    puts: [Option<OperationId>; 2],
    gets: u64,
    hits: u64,
    /// The hits of a thing that the store does not hold.
    wrong: u64,
}

fn name(slot: u8) -> u32 {
    u32::from(slot) + 1
}

impl Zone<'_, '_> {
    fn walk(&mut self, walker: &mut Walker, rules: Rules, event: Event) {
        let before = walker.state;
        let state = before.next(rules, event).expect("the event can come");
        let what = format!("{event:?} at {} us, {rules:?}", self.now());
        match event {
            Event::Answer(p) => {
                let save = before.processes[usize::from(p)].save.expect("a save");
                for (slot, low, high) in save.owes(rules.of(p.into())) {
                    self.purge_from(p.into(), name(slot), low, high);
                }
            }
            Event::Own(p) => {
                let save = before.processes[usize::from(p)].save.expect("a save");
                assert_eq!(save.step, Step::Putting);
                // Every other put of this process on the way is one that a purge revoked, so its bytes change nothing.
                self.hosts[usize::from(p)].gate = &[];
                let version = u8::try_from(save.at).expect("a version that stands");
                let expected = if before.slots[0].refuses(version) {
                    FENCED
                } else {
                    Answer::Done
                };
                let ended = self.fill(p.into(), name(0), version.into(), save.made.into());
                assert_eq!(ended, expected, "{what}");
                self.hosts[usize::from(p)].gate = &[Kind::PutData];
            }
            Event::Get(p) | Event::GetFails(p) => {
                for (slot, value) in before.asked(rules) {
                    let expected = match value {
                        0 => Answer::Miss,
                        value => Answer::Value(value.into()),
                    };
                    assert_eq!(
                        self.get(p.into(), name(slot)),
                        expected,
                        "{what} {before:?}"
                    );
                }
                walker.gets += 1;
                walker.hits += u64::from(before.answer(rules) != 0);
                walker.wrong += u64::from(before.wrong(rules).is_some());
            }
            Event::Put(p) => {
                let at = usize::from(p);
                let fill = before.processes[at].fill.expect("a fill");
                let put = self.put(at, name(fill.slot), fill.version.into(), fill.value.into());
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
                    let expected = if before.slots[usize::from(fill.slot)].refuses(fill.version) {
                        FENCED
                    } else {
                        Answer::Ended(Outcome::Failed, Some(Status::InProgress))
                    };
                    assert_eq!(self.end(at, put), expected, "{what}");
                }
            }
            Event::Publish(p) => {
                let at = usize::from(p);
                let fill = before.processes[at].fill.expect("a fill");
                let put = walker.puts[at].take().expect("a put");
                let expected = if before.slots[usize::from(fill.slot)].refuses(fill.version) {
                    FENCED
                } else {
                    Answer::Done
                };
                assert_eq!(self.land(at, put), expected, "{what} {before:?}");
                self.hosts[at].gate = &[Kind::PutData];
            }
            Event::Again(p) => {
                let fill = before.processes[usize::from(p)].fill.expect("a fill");
                if before.row.value != 0 {
                    self.purge_from(p.into(), name(fill.slot), 0, 0);
                }
            }
            Event::End(_) => {
                self.ahead_ns += (u64::from(LIFE_MS) + 1_000) * 1_000_000;
                self.rounds(2);
            }
            Event::Save(_)
            | Event::Delete(_)
            | Event::Commit(_)
            | Event::Fail(_)
            | Event::Other
            | Event::Forget => {}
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
    let sent = |process: &model::Process| process.fill.is_some_and(|fill| fill.way == Way::Sent);
    !matches!(event, Event::End(_))
        || !state.processes.iter().any(sent)
            && state.slots.iter().filter(|slot| slot.value != 0).count() == 1
}

/// Runs `walk`, or `steps` events drawn from `seed`, and then a get of each process that can send one.
fn walked(rules: Rules, walk: Option<&[Event]>, (seed, steps): (u64, usize)) -> Walker {
    let mut end = None;
    let mut draws = SplitMix64::new(seed);
    let events = model::events();
    zone(0x0D09, |zone| {
        zone.life_ms = LIFE_MS;
        for host in &mut zone.hosts {
            host.gate = &[Kind::PutData];
        }
        let mut walker = Walker {
            state: State::first(rules),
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
pub(super) fn spread<T: Send>(count: u64, job: impl Fn(u64) -> T + Sync) -> Vec<T> {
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

/// The shortest walks of `found` on the owner: which wrong answer or refused fill each ends with, and its length.
fn shortest(rules: Rules, found: &Found) -> Vec<(usize, usize)> {
    let mut ran = Vec::new();
    for (kind, walk) in found.walks.iter().enumerate() {
        let Some(walk) = walk else { continue };
        let end = walked(rules, Some(walk), (0, 0));
        if kind < 4 {
            assert_eq!(
                end.state.wrong(rules).map(|wrong| wrong as usize),
                Some(kind)
            );
            assert!(end.wrong > 0, "{rules:?} {walk:?}");
        } else {
            // The get misses, the process fills with the store's row, and the owner refuses it.
            let mut walk = walk.clone();
            let mut state = end.state;
            for event in [Event::Get(0), Event::Put(0)] {
                match state.next(rules, event) {
                    Some(next) => state = next,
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
fn outside_rows_of_a_marker_for_an_absent_row() {
    let number = |name: &str, or: u64| std::env::var(name).map_or(or, |n| n.parse().unwrap());
    let (walks, saves) = (number("ABSENT_WALKS", 4), number("ABSENT_SAVES", 2));
    let jobs = sets::sets();
    let rows = spread(jobs.len() as u64, |at| {
        let (name, rules) = jobs[at as usize];
        let rules = Rules {
            saves: saves as u8,
            ..rules
        };
        let found = model::explore(rules);
        let ran = shortest(rules, &found);
        let (mut gets, mut hits, mut wrong) = (0, 0, 0);
        for seed in 0..walks {
            let wide = Rules { saves: 5, ..rules };
            let end = walked(wide, None, (at << 32 | seed, 40));
            (gets, hits, wrong) = (gets + end.gets, hits + end.hits, wrong + end.wrong);
        }
        format!(
            "ABSENT {name} | {:?} | absent={} deleted={} old={} failed={} shut={} of stands={} unmarked={} of gone={} between={} saving={} changes={} states={} walks_on_the_owner={ran:?} drawn={walks} gets={gets} hits={hits} wrong={wrong}",
            rules.order,
            found.wrong[0],
            found.wrong[1],
            found.wrong[2],
            found.wrong[3],
            found.shut,
            found.stands,
            found.unmarked,
            found.gone,
            found.between,
            found.saving,
            found.changes,
            found.states,
        )
    });
    for row in rows {
        println!("{row}");
    }
}
