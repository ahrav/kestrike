use super::*;
use crate::failover::records::{EventKind, Record, VolumeRecord};

const LOSS: usize = 200;
const AFTER: usize = BEHIND - LOSS + 1;

const TAKEOVER_STOPS: [&str; 10] = [
    "store shard",
    "device start",
    "device ready",
    "device host id",
    "device report",
    "device register",
    "device takeover preempt",
    "device report",
    "store page 0",
    "store page 1",
];

fn fences(cell: &Cell, number: u32) -> Vec<Option<(u64, u64)>> {
    let page = |page: u16| {
        let key = Key::Page(shard(number), page);
        let item = cell.store().0.borrow().current(&key).cloned()?;
        let page = CoveragePage::decode(&item.value).ok()?;
        Some((page.fence >> 32, page.fence & 0xffff_ffff))
    };
    (0..2).map(page).collect()
}

fn heir(ends: Option<usize>) -> Case {
    Case {
        loses: [Some(LOSS), None],
        heir_ends: ends,
        owner_drops: true,
        ..runs(None)
    }
}

impl Start {
    pub(in super::super) fn owner_drops(&mut self) {
        let first = self.road.script.first;
        let cell = &self.road.lab.cell;
        let serves = !self.dark && self.process != Process::Unstarted;
        let mut client = owner(cell.store());
        for number in 1..=cell.fixture.shards {
            let record = cell.shard(number);
            let live = !self.road.lab.dead.contains(&record.owner.get());
            let disk = self.disks.get(&record.active);
            let read = client.read::<VolumeRecord>(Key::Volume(record.active));
            let read = read.unwrap();
            let held = read.value();
            let ended = |attach: u32| {
                (held.event(attach)).is_some_and(|event| event.kind == EventKind::Ended)
            };
            let registered = |pair: &Pair| {
                let rows = disk.into_iter().flat_map(|disk| disk.entries.iter());
                rows.clone().any(|entry| entry.pair.key == pair.key)
            };
            let named = |host: Host| host == record.owner || record.standby == Some(host);
            let faithful = number == first && self.host.is_some();
            let drops = |host: Host, pair: &Pair, attach: u32| match faithful {
                true => ended(attach) && serves && live && !registered(pair) && !named(host),
                false => ended(attach),
            };
            let pairs = held.pairs.iter();
            if pairs
                .clone()
                .any(|pair| drops(pair.host, &pair.pair, pair.attach))
            {
                let mut next = held.clone();
                next.pairs
                    .retain(|pair| !drops(pair.host, &pair.pair, pair.attach));
                client.replace(&read, next).unwrap();
            }
        }
    }

    pub(in super::super) fn sealed(&self) -> bool {
        let first = self.road.script.first;
        let cell = &self.road.lab.cell;
        let record = cell.shard(first);
        let session = (record.generation.get(), 2 * u64::from(record.attempts));
        fences(cell, first)
            .iter()
            .all(|fence| *fence == Some(session))
    }

    pub(super) fn flat(&self) -> BTreeMap<String, usize> {
        let shown = &self.road.shown[&self.road.script.first];
        let mut flat = BTreeMap::new();
        let groups = [
            ("row", &shown.rows),
            ("step", &self.steps),
            ("signal", &self.signals),
            ("class", &self.classes),
        ];
        for (group, counts) in groups {
            for (label, count) in counts {
                flat.insert(format!("{group} {label}"), *count);
            }
        }
        flat.insert("overdue".to_owned(), shown.overdue);
        flat.insert("unit held".to_owned(), self.units);
        for (host, count) in &self.road.lab.unwell {
            flat.insert(format!("unhealthy reports of host {host}"), *count);
        }
        for (host, count) in &self.road.lab.missing {
            flat.insert(format!("missing-producer reports of host {host}"), *count);
        }
        flat
    }

    fn since(&self, part: &str) -> usize {
        let flat = self.flat();
        let counts = flat.iter().filter(|(label, _)| label.contains(part));
        counts
            .map(|(label, count)| count - self.mark.get(label).copied().unwrap_or(0))
            .sum()
    }

    fn table(&self) -> String {
        let record = self.record();
        let Some(disk) = self.disks.get(&record.active) else {
            return "no device".to_owned();
        };
        let rows: Vec<String> = (disk.entries.iter())
            .map(|entry| match entry.holder {
                true => format!("host {} holds", entry.cntlid),
                false => format!("host {}", entry.cntlid),
            })
            .collect();
        format!("type {} [{}]", disk.rtype, rows.join(", "))
    }

    pub(super) fn heir_turn(&mut self, _: usize) {
        let Some(heir) = self.heir else {
            return;
        };
        let tick = self.road.tick;
        let back = |(_, until): &(u64, usize)| tick > *until;
        for (host, _) in self.away.iter().copied().filter(back) {
            self.road.lab.quiet.retain(|(quiet, _)| *quiet != host);
        }
        self.away.retain(|waits| !back(waits));
        let first = self.road.script.first;
        let owner = self.road.lab.cell.shard(first).owner.get();
        if owner != heir {
            if self.heir_process != Process::Deposed {
                self.heir_process = Process::Deposed;
                self.road.lab.quiet.retain(|(host, _)| *host != heir);
            }
            return;
        }
        if self.road.lab.dead.contains(&heir) {
            self.dark = true;
            return;
        }
        if self.heir_process == Process::Ended && self.road.tick > self.heir_tick {
            let ends = self.case.heir_again.filter(|_| self.heir_starts.is_empty());
            self.heir_begin(ends);
        }
        self.dark = self.heir_process != Process::Serving;
    }

    fn heir_begin(&mut self, ends: Option<usize>) {
        let first = self.road.script.first;
        let record = self.road.lab.cell.shard(first);
        let heir = record.owner.get();
        let before = self.table();
        let (end, life) = self.sequence(ends);
        self.late += life.late.get();
        let (label, process) = outcome(&end, ends, record.active);
        let effects = life.trace.borrow().join(", ");
        let at = self.behind(Some(self.road.tick));
        if self.heir_starts.len() < 6 {
            self.tables.push(format!(
                "{at}, the start of host {heir} finds the device {before} and leaves it {}",
                self.table()
            ));
        }
        self.heir_starts
            .push(format!("{at} host {heir}: {label}; effects: {effects}"));
        *self.attempts.entry(format!("heir {label}")).or_default() += 1;
        self.heir_process = process;
        self.heir_tick = self.road.tick;
        let lab = &mut self.road.lab;
        lab.quiet.retain(|(host, _)| *host != heir);
        if process != Process::Serving {
            lab.quiet.push((heir, first));
            lab.starting.push((heir, first));
        }
    }
}

impl Start {
    fn show_heir(&self) {
        let first = self.road.script.first;
        let record = self.record();
        let stops: Vec<String> = (self.heir_stops.iter().enumerate())
            .map(|(at, name)| format!("{} {name}", at + 1))
            .collect();
        println!("   effects of the takeover: {}", stops.join(", "));
        for line in self.heir_starts.iter().take(5) {
            println!("   a start behind a takeover that did not complete: {line}");
        }
        for line in &self.tables {
            println!("   {line}");
        }
        println!(
            "   starts of host {:?} behind its takeover {}; its process at the end {:?}; effects issued behind an end {}",
            self.heir,
            self.heir_starts.len(),
            self.heir_process,
            self.late
        );
        println!(
            "   at the end: owner {} E {} standby {:?}; device {}; fences of pages 0 and 1 {:?}; an owner that serves with both pages at its session since {}",
            record.owner.get(),
            record.attempts,
            record.standby.map(Host::get),
            self.table(),
            fences(&self.road.lab.cell, first),
            self.behind(self.served_since)
        );
        let flat = self.flat();
        for (label, count) in &flat {
            let behind = count - self.mark.get(label).copied().unwrap_or(0);
            if behind > 0 {
                println!("   from the takeover's tick on {behind:>4} x {label}");
            }
        }
    }

    fn heir_line(&self, name: &str) -> String {
        let record = self.record();
        let start = |at: usize| {
            let line = self
                .heir_starts
                .get(at)
                .map_or("none", |line| line.as_str());
            line.split("; effects")
                .next()
                .unwrap_or_default()
                .to_owned()
        };
        format!(
            "{name} | second start: {} | third start: {} | starts {} | serves {} | owner {} | standby {} | at the end owner {} E {} standby {:?} | device {} | fences {:?} | late {} | takeovers {}",
            start(0),
            start(1),
            self.heir_starts.len(),
            self.behind(self.served_since),
            self.owned(),
            self.covered(),
            record.owner.get(),
            record.attempts,
            record.standby.map(Host::get),
            self.table(),
            fences(&self.road.lab.cell, self.road.script.first),
            self.late,
            self.taken.join(" ; ")
        )
    }
}

#[test]
fn a_takeover_that_ends_behind_each_effect_in_one_table() {
    let twin = Start::run(heir(None));
    twin.show("twin, the takeover does not end");
    twin.show_heir();
    let mut lines = vec![twin.heir_line("twin")];
    for behind in 1..=twin.heir_stops.len() {
        let ended = Start::run(heir(Some(behind)));
        let name = format!(
            "the takeover ends behind effect {behind}, {}",
            twin.heir_stops[behind - 1]
        );
        ended.show(&name);
        ended.show_heir();
        lines.push(ended.heir_line(&name));
    }
    for line in lines {
        println!("LINE {line}");
    }
}

impl Start {
    pub(super) fn succeed(&mut self, by: u64, ended: bool) {
        let first = self.road.script.first;
        let tick = self.road.tick;
        if let Some(earlier) = self.heir.filter(|earlier| *earlier != by) {
            match self.heir_process == Process::Ended && self.heir_tick >= tick {
                true => self.away.push((earlier, self.heir_tick)),
                false => self.road.lab.quiet.retain(|(host, _)| *host != earlier),
            }
        }
        let waits = match self.takeovers {
            1 => self.case.heir_waits,
            _ => 0,
        };
        self.heir = Some(by);
        self.heir_tick = tick + waits;
        self.road.lab.quiet.retain(|(host, _)| *host != by);
        self.heir_process = Process::Serving;
        if ended {
            self.heir_process = Process::Ended;
            self.road.lab.quiet.push((by, first));
        }
    }
}

#[test]
fn a_takeover_that_ends_and_what_follows_in_one_table() {
    let mut rows: Vec<(String, Case)> = Vec::new();
    for stop in [1, 6, 7, 10] {
        for again in 1..=10 {
            let name = format!("stop {stop}, the restart ends behind its effect {again}");
            let plain = Case {
                heir_again: Some(again),
                ..heir(Some(stop))
            };
            rows.push((name, plain));
        }
    }
    for stop in [1, 6, 7, 9] {
        for waits in [1, 2, 3, 4, 5, 6, 8, 30, 90] {
            let name = format!("stop {stop}, the next start comes {waits} ticks later");
            let plain = Case {
                heir_waits: waits,
                ..heir(Some(stop))
            };
            rows.push((name, plain));
        }
    }
    for stop in 1..=10 {
        let name = format!("stop {stop}, the successor's host ends on the next tick");
        let plain = Case {
            loses: [Some(LOSS), Some(LOSS + 1)],
            ..heir(Some(stop))
        };
        rows.push((name, plain));
    }
    let mut lines = Vec::new();
    for (name, plain) in rows {
        let run = Start::run(plain);
        run.show(&name);
        run.show_heir();
        lines.push(run.heir_line(&name));
    }
    for line in lines {
        println!("LINE {line}");
    }
}

impl Start {
    fn ends_as(&self, owner: u64, attempts: u32, standby: u64, device: &str) {
        let record = self.record();
        assert_eq!(
            (record.owner, record.attempts, record.standby),
            (host(owner), attempts, Some(host(standby)))
        );
        let session = Some((4, 2 * u64::from(attempts)));
        let pages = fences(&self.road.lab.cell, self.road.script.first);
        assert_eq!(pages, [session, session]);
        assert_eq!((self.table().as_str(), self.late), (device, 0));
        assert_eq!(self.since("overdue"), 0);
    }

    fn start_of(&self, at: usize) -> &str {
        self.heir_starts
            .get(at)
            .map_or("none", |line| line.as_str())
    }
}

const COMPLETED: &str = "heir restart: completed";

#[test]
fn a_takeover_that_ends_behind_any_effect_is_completed_by_the_successor_s_restart() {
    let twin = Start::run(heir(None));
    assert_eq!(twin.heir_stops, TAKEOVER_STOPS);
    assert_eq!(twin.tried("takeover by host 1 over host 2: completed"), 1);
    assert_eq!(
        (twin.served(), twin.covered(), twin.heir_starts.len()),
        ("tick 68".into(), "tick 272".into(), 0)
    );
    twin.ends_as(1, 2, 6, "type 2 [host 1 holds]");
    for behind in 1..=TAKEOVER_STOPS.len() {
        let ended = Start::run(heir(Some(behind)));
        ended.show("the takeover ends behind one of its effects");
        ended.show_heir();
        assert_eq!(ended.heir_stops, TAKEOVER_STOPS[..behind]);
        assert_eq!((ended.heir_starts.len(), ended.tried(COMPLETED)), (1, 1));
        assert_eq!(
            (ended.served(), ended.covered()),
            ("tick 269".into(), "tick 273".into())
        );
        ended.ends_as(1, 3, 6, "type 2 [host 1 holds]");
        let arm = match behind {
            1..=5 => "store shard, device register, device lineage preempt",
            6 => "store shard, device lineage preempt",
            _ => "store shard, device self preempt",
        };
        assert!(ended.start_of(0).contains(arm), "{}", ended.start_of(0));
        let found = match behind {
            1..=5 => "finds the device type 2 [host 2 holds]",
            6 => "finds the device type 2 [host 2 holds, host 1]",
            _ => "finds the device type 2 [host 1 holds]",
        };
        assert!(ended.tables[0].contains(found), "{}", ended.tables[0]);
        assert_eq!(ended.since("unhealthy reports"), 0);
        assert_eq!(ended.since("row Protected"), AFTER - 6);
    }
}

#[test]
fn a_restart_behind_a_takeover_that_ends_at_any_of_its_own_effects_is_completed_by_the_third_start()
{
    for stop in [1, 6, 7, 10] {
        for again in 1..=10 {
            let ended = Start::run(Case {
                heir_again: Some(again),
                ..heir(Some(stop))
            });
            assert_eq!(ended.heir_starts.len(), 2);
            assert_eq!(ended.served(), "tick 270");
            let effects = if stop == 1 { 10 } else { 9 };
            let attempts = if again >= 5 { 4 } else { 3 };
            let whole = usize::from(again >= effects);
            assert_eq!(
                (ended.tried(COMPLETED), ended.tried("ended behind it")),
                (1 + whole, whole)
            );
            ended.ends_as(1, attempts, 6, "type 2 [host 1 holds]");
        }
    }
}

#[test]
fn the_loop_names_a_standby_under_a_successor_that_has_fenced_nothing_and_that_standby_takes_the_shard()
 {
    for stop in [1, 6, 7, 9] {
        for waits in 1..=5 {
            let late = Start::run(Case {
                heir_waits: waits,
                ..heir(Some(stop))
            });
            assert_eq!(late.tried(COMPLETED), 1);
            assert_eq!(late.served(), format!("tick {}", 269 + waits));
            let covered = if waits < 3 { "tick 273" } else { "tick 272" };
            assert_eq!(late.covered(), covered);
            late.ends_as(1, 3, 6, "type 2 [host 1 holds]");
        }
        let device = match stop {
            6 => "type 2 [host 1, host 6 holds]",
            _ => "type 2 [host 6 holds]",
        };
        for waits in [6, 30, 90] {
            let away = Start::run(Case {
                heir_waits: waits,
                ..heir(Some(stop))
            });
            away.show("the successor's next start comes late");
            away.show_heir();
            assert_eq!(away.tried("takeover by host 6 over host 1: completed"), 1);
            assert_eq!(
                (away.served(), away.covered()),
                ("tick 275".into(), "tick 277".into())
            );
            assert_eq!(away.since("unhealthy reports of host 1"), 1);
            away.ends_as(6, 3, 1, device);
        }
    }
    for stop in 1..=TAKEOVER_STOPS.len() {
        let lost = Start::run(Case {
            loses: [Some(LOSS), Some(LOSS + 1)],
            ..heir(Some(stop))
        });
        assert_eq!(lost.tried("takeover by host 6 over host 1: completed"), 1);
        assert_eq!(
            (lost.served(), lost.covered()),
            ("tick 278".into(), "tick 282".into())
        );
        let device = match stop {
            6 => "type 2 [host 1, host 6 holds]",
            _ => "type 2 [host 6 holds]",
        };
        lost.ends_as(6, 3, 5, device);
        assert_eq!(lost.made(), 1);
    }
}

impl Start {
    fn served(&self) -> String {
        self.behind(self.served_since)
    }
}

fn alive(ends: Option<usize>) -> Case {
    Case {
        loses: [None; 2],
        nominates: Some(LOSS),
        ..heir(ends)
    }
}

#[test]
fn a_takeover_over_an_owner_that_lives_in_one_table() {
    let mut rows = vec![("twin, the takeover does not end".to_owned(), alive(None))];
    for stop in 1..=TAKEOVER_STOPS.len() {
        let name = format!("stop {stop}, the first owner lives");
        rows.push((name, alive(Some(stop))));
    }
    for stop in 1..=TAKEOVER_STOPS.len() {
        let name = format!("stop {stop}, the first owner lives, the successor's host ends");
        let plain = Case {
            loses: [None, Some(LOSS + 1)],
            ..alive(Some(stop))
        };
        rows.push((name, plain));
    }
    for stop in 1..=TAKEOVER_STOPS.len() {
        let name = format!("stop {stop}, the first owner lives, the next start is 30 ticks late");
        let plain = Case {
            heir_waits: 30,
            ..alive(Some(stop))
        };
        rows.push((name, plain));
    }
    let mut lines = Vec::new();
    for (name, plain) in rows {
        let run = Start::run(plain);
        run.show(&name);
        run.show_heir();
        lines.push(run.heir_line(&name));
    }
    for line in lines {
        println!("LINE {line}");
    }
}
