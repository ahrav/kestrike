use super::model::{self, Event, Found, Rules, State, Way};
use super::sets;
use super::{Answer, FENCED, Kind, OperationId, Outcome, Status, Zone, kind_of, zone};
use crate::storage::seeded::SplitMix64;

const LIFE_MS: u32 = 10_000;

struct Walker {
    state: State,
    puts: [Option<OperationId>; 2],
    gets: u64,
    hits: u64,
    wrong: u64,
}

fn name(slot: u8) -> u32 {
    u32::from(slot) + 1
}

impl Zone<'_, '_> {
    fn walk(&mut self, walker: &mut Walker, rules: &Rules, event: Event) {
        let before = walker.state;
        let state = before.next(rules, event).expect("the event can come");
        let what = format!("{event:?} at {} us, {rules:?}", self.now());
        match event {
            Event::Answer(p, list) => {
                let save = before.processes[usize::from(p)].save.expect("a save");
                let high = save.owed[usize::from(list)] - 1;
                self.purge_from(p.into(), name(list), 0, high.into());
            }
            Event::Pay(p, list) => {
                let high = before.store.debts[usize::from(list)] - 1;
                self.purge_from(p.into(), name(list), 0, high.into());
            }
            Event::Get(p, list) => {
                for (slot, value) in before.asked(rules, list) {
                    let expected = match value {
                        0 => Answer::Miss,
                        value => Answer::Value(value.into()),
                    };
                    assert_eq!(self.get(p.into(), name(slot)), expected, "{what}");
                }
                walker.gets += 1;
                walker.hits += u64::from(before.answer(rules, list).1 != 0);
                walker.wrong += u64::from(before.wrong_at(rules, list));
            }
            Event::Put(p) => {
                let at = usize::from(p);
                let fill = before.processes[at].fill.expect("a fill");
                let slot = before.slots[usize::from(fill.slot)];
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
                    let expected = if slot.refuses(fill.version) {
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
                let slot = before.slots[usize::from(fill.slot)];
                let put = walker.puts[at].take().expect("a put");
                let expected = if slot.refuses(fill.version) {
                    FENCED
                } else {
                    Answer::Done
                };
                assert_eq!(self.land(at, put), expected, "{what}");
                self.hosts[at].gate = &[Kind::PutData];
            }
            Event::End(_) => {
                self.ahead_ns += (u64::from(LIFE_MS) + 1_000) * 1_000_000;
                self.rounds(2);
            }
            Event::Save(..)
            | Event::Commit(_)
            | Event::Fail(_)
            | Event::Read(_)
            | Event::Other
            | Event::Tick
            | Event::Silent(_) => {}
        }
        walker.state = state;
    }

    fn keeps(&self, host: usize) -> bool {
        (self.hosts[host].kept.iter()).any(|frame| kind_of(frame) == Some(Kind::PutData))
    }
}

fn plays(walker: &Walker, event: Event) -> bool {
    let state = &walker.state;
    let sent = |process: &model::Process| process.fill.is_some_and(|fill| fill.way == Way::Sent);
    !matches!(event, Event::End(_))
        || !state.processes.iter().any(sent)
            && state.slots.iter().filter(|slot| slot.value != 0).count() == 1
}

fn walked(rules: &Rules, walk: Option<&[Event]>, (seed, steps): (u64, usize)) -> Walker {
    let mut end = None;
    let mut draws = SplitMix64::new(seed);
    let events = model::events();
    zone(0x0D09, |zone| {
        zone.life_ms = LIFE_MS;
        for host in &mut zone.hosts {
            host.gate = &[Kind::PutData];
        }
        let mut walker = Walker {
            state: State::first(*rules),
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
            for list in 0..rules.lists() {
                let state = walker.state;
                if state.next(rules, Event::Get(p, list)).is_some() {
                    zone.walk(&mut walker, rules, Event::Get(p, list));
                    walker.state = state;
                }
            }
        }
        end = Some(walker);
    });
    end.expect("the walk ran")
}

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

fn shortest(rules: &Rules, found: &Found) -> [usize; 2] {
    let mut ran = [0; 2];
    if let Some(walk) = &found.walks[0] {
        let end = walked(rules, Some(walk), (0, 0));
        assert!(
            end.state.wrong(rules) && end.wrong > 0,
            "{rules:?} {walk:?}"
        );
        ran[0] = walk.len();
    }
    if let Some(walk) = &found.walks[1] {
        let mut walk = walk.clone();
        let mut state = walked(rules, Some(&walk), (0, 0)).state;
        let shut = (0..rules.lists()).find(|list| state.shut_at(rules, *list));
        let list = shut.expect("a shut list");
        if state.slots[usize::from(list)].value == 0 {
            let reads = [Event::Read(0); 3];
            for event in [&[Event::Get(0, list)][..], &reads, &[Event::Put(0)]].concat() {
                if let Some(next) = state.next(rules, event) {
                    state = next;
                    walk.push(event);
                }
            }
            assert_eq!(walk.last(), Some(&Event::Put(0)));
            assert!(state.processes[0].fill.is_none(), "the fill is refused");
            walked(rules, Some(&walk), (0, 0));
        }
        ran[1] = walk.len();
    }
    ran
}

#[test]
fn outside_rows_of_a_list_of_two_rows() {
    let number = |name: &str, or: u64| std::env::var(name).map_or(or, |n| n.parse().unwrap());
    let (walks, saves) = (number("MANY_WALKS", 2), number("MANY_SAVES", 2));
    let most = number("MANY_STATES", 100_000) as usize;
    let jobs = sets::sets();
    let rows = spread(jobs.len() as u64, |at| {
        let (name, rules) = jobs[at as usize];
        let rules = Rules {
            saves: saves as u8,
            ..rules
        };
        let row = match model::explore(rules, most) {
            None => "not walked to its end".to_owned(),
            Some(found) => format!(
                "wrong={} shut={} of rest={} states={} on_the_owner={:?}",
                found.wrong,
                found.shut,
                found.rest,
                found.states,
                shortest(&rules, &found)
            ),
        };
        let (mut gets, mut hits, mut wrong) = (0, 0, 0);
        for seed in 0..walks {
            let wide = Rules { saves: 5, ..rules };
            let end = walked(&wide, None, (at << 32 | seed, 40));
            (gets, hits, wrong) = (gets + end.gets, hits + end.hits, wrong + end.wrong);
        }
        format!(
            "MANY {name} | {:?} | {row} | drawn={walks} gets={gets} hits={hits} wrong={wrong}",
            rules.order
        )
    });
    for row in rows {
        println!("{row}");
    }
}
