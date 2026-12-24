use super::*;
use crate::failover::records::{EventKind, Record, VolumeRecord};
use crate::failover::serving::State;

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
        let dies = self.case.heir_dies && self.takeovers == 1;
        if dies && self.road.tick == self.write_tick + 1 {
            self.road.end(heir);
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

impl Start {
    pub(super) fn deposed_turn(&mut self) {
        if self.case.nominates.is_none() || self.learned.is_some() {
            return;
        }
        let first = self.road.script.first;
        let named = self.host.unwrap_or(0);
        let tick = self.road.tick;
        let record = self.road.lab.cell.shard(first);
        let disk = self.disks.get(&record.active);
        let mut rows = disk.into_iter().flat_map(|disk| disk.entries.iter());
        let holds = rows.any(|entry| entry.holder && u64::from(entry.cntlid) == named);
        let after = self.case.learns;
        let reads = after.is_some_and(|after| tick >= self.write_tick + after);
        let how = match (reads, holds) {
            (_, false) => Some("a deposing status of the device"),
            (true, true) => Some("its read of the shard record"),
            (false, true) => None,
        };
        let lab = &mut self.road.lab;
        self.stale = how.is_none();
        match how {
            Some(how) => {
                self.learned = Some((tick, how));
                lab.deposed = None;
            }
            None => {
                let generation = record.generation.get();
                let mut held = entry("vol-0a", first, generation, self.old_attempts);
                held.volume = record.active;
                held.phase = Some(Phase::Serving);
                held.serving = Some(State::Serving);
                lab.wrong = named;
                lab.deposed = Some(held);
            }
        }
    }

    pub(in super::super) fn tick_line(&mut self) {
        if self.write_tick == 0 {
            self.ticks.clear();
        }
        self.stale_ticks += usize::from(self.stale);
        let first = self.road.script.first;
        let record = self.record();
        let named = self.host.unwrap_or(0);
        let lab = &self.road.lab;
        let row = lab.rows.iter().find(|(number, _)| *number == first);
        let row = row.map_or("no row", |(_, label)| label.as_str());
        let stale = lab.part.as_ref().map_or(0, |part| part.stale_serving);
        let gone = lab.dead.contains(&named);
        let first_owner = match (self.stale, record.owner.get() == named, gone) {
            (true, ..) => format!("serves at E {}", self.old_attempts),
            (false, _, true) => "has ended".to_owned(),
            (false, true, false) => "is the record's owner".to_owned(),
            (false, false, false) => "waits".to_owned(),
        };
        let serves = match (self.served_since.is_some(), self.stale) {
            (true, true) => "two hosts".to_owned(),
            (true, false) => format!("host {}", record.owner.get()),
            (false, true) => format!("host {named} below the record's tenure"),
            (false, false) => "nobody".to_owned(),
        };
        let line = format!(
            "{}: record owner {} E {} standby {:?} | device {} | host {named} {first_owner} | successor {:?} {:?} | serves: {serves} | row {row} | stale-serving {stale}",
            self.behind(Some(self.road.tick)),
            record.owner.get(),
            record.attempts,
            record.standby.map(Host::get),
            self.table(),
            self.heir,
            self.heir_process
        );
        self.ticks.push(line);
    }

    fn show_ticks(&self, count: usize) {
        for line in self.ticks.iter().take(count) {
            println!("   TICK {line}");
        }
        println!(
            "   the first owner learns: {:?}; ticks on which it serves below the record's tenure: {}",
            self.learned
                .map(|(tick, how)| (self.behind(Some(tick)), how)),
            self.stale_ticks
        );
    }
}

impl Start {
    fn reads(&self, tick: usize, part: &str) -> bool {
        let head = format!("tick {tick}:");
        let mut lines = self.ticks.iter();
        lines.any(|line| line.starts_with(&head) && line.contains(part))
    }

    fn tick_summary(&self, name: &str) -> String {
        let learned = self
            .learned
            .map(|(tick, how)| (self.behind(Some(tick)), how));
        format!(
            "{name} | learns {learned:?} | ticks it serves below the record's tenure {} | stale-serving ticks {} | serves {} | standby {} | at the end owner {} E {} standby {:?} | device {} | takeovers {}",
            self.stale_ticks,
            self.since("signal zones.stale_serving"),
            self.served(),
            self.covered(),
            self.record().owner.get(),
            self.record().attempts,
            self.record().standby.map(Host::get),
            self.table(),
            self.taken
                .iter()
                .map(|line| line.split("; effects").next().unwrap_or_default())
                .collect::<Vec<_>>()
                .join(" ; ")
        )
    }
}

#[test]
fn a_takeover_over_an_owner_that_lives_tick_by_tick() {
    let mut rows = Vec::new();
    for learns in [Some(0), Some(3), None] {
        let reads = match learns {
            Some(after) => format!("the first owner reads the record {after} ticks later"),
            None => "the first owner does not read the record".to_owned(),
        };
        let lives = |ends| Case {
            learns,
            ..alive(ends)
        };
        rows.push((format!("twin, no end, {reads}"), lives(None)));
        for stop in [1, 6, 7, 9] {
            rows.push((format!("stop {stop}, {reads}"), lives(Some(stop))));
            let lost = Case {
                loses: [None, Some(LOSS + 1)],
                ..lives(Some(stop))
            };
            rows.push((
                format!("stop {stop}, the successor's host ends, {reads}"),
                lost,
            ));
            let late = Case {
                heir_waits: 30,
                ..lives(Some(stop))
            };
            rows.push((
                format!("stop {stop}, the next start 30 ticks late, {reads}"),
                late,
            ));
        }
    }
    let mut lines = Vec::new();
    for (name, plain) in rows {
        let run = Start::run(plain);
        println!("== {name}");
        run.show_ticks(16);
        run.show_heir();
        lines.push(run.tick_summary(&name));
    }
    for line in lines {
        println!("LINE {line}");
    }
}

#[test]
fn an_owner_that_lives_through_a_half_done_takeover_holds_the_device_alone_until_a_preempt_of_its_key()
 {
    const READ: &str = "its read of the shard record";
    const DEVICE: &str = "a deposing status of the device";
    for learns in [Some(0), Some(3), None] {
        for stop in [1, 6, 7, 9] {
            for (dies, waits) in [(false, 0), (true, 0), (false, 30)] {
                let run = Start::run(Case {
                    learns,
                    heir_dies: dies,
                    heir_waits: waits,
                    ..alive(Some(stop))
                });
                let one = |line: &String| line.matches(" holds").count() == 1;
                assert!(run.ticks.iter().all(one), "{:?}", run.ticks);
                let two = |line: &String| line.contains("serves: two hosts");
                assert!(!run.ticks.iter().any(two), "{:?}", run.ticks);
                assert_eq!(run.late, 0);
                assert_ne!(run.served(), "never");
                assert_ne!(run.covered(), "never");
                let (at, how) = run.learned.unwrap();
                let at = run.behind(Some(at));
                let away = dies || waits > 0;
                let expected = match (stop < 7, learns, away) {
                    (false, ..) => ("tick 268", DEVICE, 0),
                    (true, Some(0), _) => ("tick 268", READ, 0),
                    (true, _, false) => ("tick 269", DEVICE, 1),
                    (true, Some(_), true) => ("tick 271", READ, 3),
                    (true, None, true) if dies => ("tick 278", DEVICE, 10),
                    (true, None, true) => ("tick 275", DEVICE, 7),
                };
                assert_eq!((at.as_str(), how, run.stale_ticks), expected);
                let paged = run.since("signal zones.stale_serving");
                assert_eq!(paged, run.stale_ticks.saturating_sub(4));
                let owner = match (away, stop < 7, learns) {
                    (false, ..) => 1,
                    (true, true, Some(0)) | (true, false, _) => 2,
                    (true, true, _) => 6,
                };
                assert_eq!(run.record().owner, host(owner));
            }
        }
    }
}

fn parked(ends: Option<usize>) -> Case {
    Case {
        heir_ends: ends,
        owner_drops: true,
        ..runs(Some(12))
    }
}

#[test]
fn a_takeover_that_ends_in_the_other_states_and_zones_in_one_table() {
    let mut rows: Vec<(String, Case)> = Vec::new();
    rows.push((
        "state 2, twin, the takeover does not end".to_owned(),
        parked(None),
    ));
    for stop in [1, 6, 7, 9] {
        rows.push((format!("state 2, stop {stop}"), parked(Some(stop))));
        let lost = Case {
            heir_dies: true,
            ..parked(Some(stop))
        };
        rows.push((
            format!("state 2, stop {stop}, the successor's host ends"),
            lost,
        ));
        let cured = Case {
            forgets: true,
            ..lost
        };
        let name = format!("state 2, stop {stop}, a marker behind an end reads as none");
        rows.push((name, cured));
    }
    for stop in [1, 6, 7] {
        let large = Case {
            size: LARGE,
            ..heir(Some(stop))
        };
        rows.push((format!("30 hosts and 72 shards, stop {stop}"), large));
        let lost = Case {
            heir_dies: true,
            ..large
        };
        let name = format!("30 hosts and 72 shards, stop {stop}, the successor's host ends");
        rows.push((name, lost));
    }
    for (waits, name) in [
        (
            90,
            "stop 1, the next start 90 ticks late, and the new owner's host ends at tick 300",
        ),
        (
            6,
            "stop 1, the next start 6 ticks late, and the new owner's host ends at tick 300",
        ),
    ] {
        let plain = Case {
            heir_waits: waits,
            loses: [Some(LOSS), Some(232)],
            ..heir(Some(1))
        };
        rows.push((name.to_owned(), plain));
    }
    for stop in [1, 7] {
        let plain = Case {
            owner_drops: false,
            heir_dies: true,
            ..heir(Some(stop))
        };
        let name = format!("the cell's stand-in drop, stop {stop}, the successor's host ends");
        rows.push((name, plain));
    }
    let mut lines = Vec::new();
    for (name, plain) in rows {
        let run = Start::run(plain);
        run.show(&name);
        run.show_heir();
        run.show_ticks(12);
        let unowned = (300..360).filter(|tick| run.reads(*tick, "row Protected, None"));
        println!(
            "   ticks 300 to 359 on which the row reads Protected with no blocker: {}",
            unowned.count()
        );
        lines.push(run.heir_line(&name));
    }
    for stop in [1, 6, 7] {
        for dies in [false, true] {
            let plain = Case {
                heir_dies: dies,
                ..heir(Some(stop))
            };
            let run = Start::created(plain, (4, 5));
            let name = format!("a new shard, stop {stop}, the successor's host ends: {dies}");
            run.show(&name);
            run.show_heir();
            lines.push(run.heir_line(&name));
        }
    }
    for line in lines {
        println!("LINE {line}");
    }
}

#[test]
fn a_takeover_over_an_owner_parked_on_a_marker_meets_the_marker_when_the_successor_s_host_ends() {
    let twin = Start::run(parked(None));
    assert_eq!(twin.tried("takeover by host 1 over host 2: completed"), 1);
    assert_eq!(
        (twin.served(), twin.covered()),
        ("tick 77".into(), "tick 79".into())
    );
    for stop in [1, 6, 7, 9] {
        let ended = Start::run(parked(Some(stop)));
        assert_eq!(ended.tried(COMPLETED), 1);
        assert_eq!(
            (ended.served(), ended.covered()),
            ("tick 78".into(), "tick 80".into())
        );
        assert_eq!(ended.record().standby, Some(host(2)));
        let lost = Start::run(Case {
            heir_dies: true,
            ..parked(Some(stop))
        });
        let refused =
            "takeover by host 2 over host 1: refused Local(Retained), a restart is next false";
        assert_eq!(lost.tried(refused), RUN_TICKS - 84);
        assert_eq!(
            (lost.served(), lost.covered()),
            ("never".into(), "tick 85".into())
        );
        assert_eq!(lost.since("row Protected, None"), RUN_TICKS - 85);
        assert_eq!(lost.since("signal zones.classes.blocked"), 0);
        let cured = Start::run(Case {
            forgets: true,
            heir_dies: true,
            ..parked(Some(stop))
        });
        assert!(cured.taken.is_empty(), "{:?}", cured.taken);
        assert_eq!(
            (cured.served(), cured.covered()),
            ("tick 69".into(), "tick 73".into())
        );
    }
}

#[test]
fn the_large_zone_and_a_new_shard_meet_the_same_rows() {
    for stop in [1, 6, 7] {
        let large = Case {
            size: LARGE,
            ..heir(Some(stop))
        };
        let ended = Start::run(large);
        assert_eq!((ended.tried(COMPLETED), ended.late), (1, 0));
        assert_eq!(
            (ended.served(), ended.covered()),
            ("tick 269".into(), "tick 273".into())
        );
        let lost = Start::run(Case {
            heir_dies: true,
            ..large
        });
        assert_eq!((lost.tried(": completed"), lost.late), (1, 0));
        assert_eq!(
            (lost.served(), lost.covered()),
            ("tick 278".into(), "tick 282".into())
        );
        let born = Start::created(heir(Some(stop)), (4, 5));
        assert_eq!((born.tried(COMPLETED), born.late), (1, 0));
        assert_eq!(
            (born.served(), born.covered()),
            ("tick 201".into(), "tick 205".into())
        );
        let orphan = Case {
            heir_dies: true,
            ..heir(Some(stop))
        };
        let orphan = Start::created(orphan, (4, 5));
        assert_eq!((orphan.tried(": completed"), orphan.late), (1, 0));
        assert_eq!(
            (orphan.served(), orphan.covered()),
            ("tick 210".into(), "tick 214".into())
        );
    }
}

#[test]
fn the_cell_s_stand_in_drop_turns_the_lost_owner_s_key_into_an_unrecorded_holder() {
    let plain = Case {
        owner_drops: false,
        heir_dies: true,
        ..heir(Some(1))
    };
    let dropped = Start::run(plain);
    dropped.show("the cell's stand-in drop, stop 1, the successor's host ends");
    dropped.show_heir();
    let takeover = "refused Holder(Unrecorded), a restart is next true";
    let restart = "heir restart: refused NotHolding(ForeignHolder), parks with a request to retire";
    assert_eq!((dropped.tried(takeover), dropped.tried(restart)), (70, 70));
    assert_eq!(
        (dropped.served(), dropped.record().attempts),
        ("never".into(), 72)
    );
    assert_eq!(dropped.table(), "type 2 [host 2 holds]");
    let kept = Start::run(Case {
        owner_drops: true,
        ..plain
    });
    assert_eq!(
        (kept.served(), kept.record().attempts),
        ("tick 278".into(), 3)
    );
}
