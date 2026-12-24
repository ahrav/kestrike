use super::*;
use crate::host::agent::forms;
use crate::host::duties::STATUS_US;
use crate::host::supervise::{
    BACKOFF_CAP_US, BACKOFF_US, Core, Event, Output, PUBLISH_TRIES, Policy, Terms, Unpublished,
};

const SECOND: u64 = 1_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fate {
    Ends,
    Mute,
    Serves,
    Loops,
    Flaps,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum First {
    Ends,
    Parks {
        until_us: Option<u64>,
        restarts: bool,
    },
    Rises {
        until_us: u64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Script {
    first: First,
    run_us: u64,
    launch_us: u64,
    stretch_us: u64,
    recover_us: u64,
    good_from_us: Option<u64>,
    mute: bool,
    bumps: bool,
    serve_us: Option<u64>,
}

impl Script {
    const LOOP: Self = Self {
        first: First::Ends,
        run_us: STEP,
        launch_us: 0,
        stretch_us: 2 * SECOND,
        recover_us: 3 * SECOND,
        good_from_us: None,
        mute: false,
        bumps: false,
        serve_us: None,
    };
}

#[derive(Debug, Clone, Copy)]
struct Child {
    incarnation: Incarnation,
    label: Option<Ended>,
    started_us: u64,
    fate: Fate,
    announced: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Act {
    None,
    Bump,
    Served,
}

pub(super) struct Proc {
    script: Script,
    core: Core,
    keeper: Unpublished,
    first: Incarnation,
    from_us: u64,
    began: bool,
    child: Option<Child>,
    wake_us: Option<u64>,
    newest: u64,
    pid: u32,
}

thread_local! {
    pub(super) static FLOOR_US: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

fn policy() -> Policy {
    let backoff_us = BACKOFF_US.max(FLOOR_US.get());
    let terms = Terms {
        backoff_us,
        cap_us: BACKOFF_CAP_US.max(backoff_us),
        run_behind_us: STATUS_US,
        start_us: STATUS_US,
        tries: PUBLISH_TRIES,
    };
    Policy::new(terms, None).unwrap()
}

impl Proc {
    fn new(script: Script, now: u64) -> Self {
        let mut core = Core::new(policy(), None);
        let Some(Output::Start { incarnation, .. }) = core.step(Event::Tick { now_us: now }) else {
            panic!("the first tick of an idle core starts its first child");
        };
        let serving = Event::Status {
            incarnation,
            phase: Phase::Serving,
        };
        assert_eq!(core.step(serving), None);
        Self {
            script,
            core,
            keeper: Unpublished::new(),
            first: incarnation,
            from_us: now,
            began: false,
            child: None,
            wake_us: None,
            newest: 0,
            pid: 1,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Draft {
    phase: Phase,
    run: Option<(u32, Incarnation)>,
    ended: Option<Ended>,
}

impl Proc {
    fn ended(&mut self, incarnation: Incarnation, now: u64, label: Option<Ended>) {
        let out = (self.keeper).end(&mut self.core, incarnation, now, label, None);
        let Some(Output::Wake { at_us }) = out else {
            panic!("an end of the running child starts a backoff: {out:?}");
        };
        self.wake_us = Some(at_us);
        self.child = None;
    }

    fn begin(&mut self, now: u64, drafts: &mut Vec<Draft>) -> bool {
        match self.script.first {
            First::Ends | First::Rises { .. } => self.ended(self.first, now, None),
            First::Parks { until_us, restarts } => {
                if until_us.is_none_or(|until| now < until) {
                    if (now - self.from_us).is_multiple_of(STATUS_US) {
                        drafts.push(Draft {
                            phase: Phase::Parked,
                            run: None,
                            ended: Some(Ended::Refused),
                        });
                    }
                    return false;
                }
                if restarts {
                    self.ended(self.first, now, Some(Ended::Rerun));
                }
            }
        }
        true
    }

    fn start(&mut self, now: u64) {
        match self.core.step(Event::Tick { now_us: now }) {
            Some(Output::Start { incarnation, ended }) => {
                let good = self.script.good_from_us.is_some_and(|from| now >= from);
                let fate = match (good, self.script.mute) {
                    (true, _) => Fate::Serves,
                    (false, true) => Fate::Mute,
                    (false, false) if self.script.serve_us.is_some() => Fate::Flaps,
                    (false, false) if self.script.bumps => Fate::Loops,
                    (false, false) => Fate::Ends,
                };
                self.child = Some(Child {
                    incarnation,
                    label: ended,
                    started_us: now,
                    fate,
                    announced: false,
                });
                self.wake_us = None;
                self.pid += 1;
            }
            Some(Output::Wake { at_us }) => self.wake_us = Some(at_us),
            other => panic!("a tick with no child running starts one or names the wake: {other:?}"),
        }
    }

    fn turn(&mut self, now: u64) -> (Vec<Draft>, Act) {
        let mut drafts = Vec::new();
        if let First::Rises { until_us } = self.script.first {
            let act = match now >= until_us {
                true => Act::Served,
                false => Act::None,
            };
            return (drafts, act);
        }
        if !self.began {
            self.began = self.begin(now, &mut drafts);
        }
        if self.began && self.child.is_none() && self.wake_us.is_some_and(|at| at <= now) {
            self.start(now);
        }
        let Some(mut child) = self.child else {
            return (drafts, Act::None);
        };
        let (run, label) = (Some((self.pid, child.incarnation)), child.label);
        let incarnation = child.incarnation;
        let announce_at = child.started_us + self.script.launch_us;
        let mut publish = |core: &mut Core, phase: Phase| {
            assert_eq!(core.step(Event::Status { incarnation, phase }), None);
            drafts.push(Draft {
                phase,
                run,
                ended: label,
            });
        };
        if !child.announced && child.fate != Fate::Mute && now >= announce_at {
            child.announced = true;
            self.newest = child.incarnation.get();
            publish(&mut self.core, Phase::Starting);
        }
        self.child = Some(child);
        let (recovers_at, serves_at) = (
            announce_at + self.script.stretch_us,
            announce_at + self.script.stretch_us + self.script.recover_us,
        );
        let act = match child.fate {
            Fate::Ends | Fate::Mute | Fate::Loops if now >= announce_at + self.script.run_us => {
                self.ended(child.incarnation, now, Some(Ended::Rerun));
                Act::None
            }
            Fate::Flaps if (self.script.serve_us).is_some_and(|run| now >= serves_at + run) => {
                self.ended(child.incarnation, now, None);
                Act::None
            }
            Fate::Flaps if now >= serves_at => {
                if (now - serves_at).is_multiple_of(STATUS_US) {
                    publish(&mut self.core, Phase::Serving);
                }
                Act::None
            }
            Fate::Serves if now >= serves_at => Act::Served,
            Fate::Serves | Fate::Loops | Fate::Flaps if now >= recovers_at => {
                if (now - recovers_at).is_multiple_of(STATUS_US) {
                    publish(&mut self.core, Phase::Recovering);
                }
                match now == recovers_at {
                    true => Act::Bump,
                    false => Act::None,
                }
            }
            _ => Act::None,
        };
        (drafts, act)
    }
}

impl Mesh {
    pub(super) fn outage(&self, now: u64) -> bool {
        (self.out).is_some_and(|(from, until)| from <= now && now < until)
    }

    fn settle(&mut self, at: (u64, u32), act: Act, gone: bool, now: u64) -> bool {
        let (_, shard_number) = at;
        match act {
            Act::None => false,
            Act::Bump => {
                assert!(!self.outage(now), "a bump commits while the store answers");
                let mut client = owner(self.lab.cell.store());
                let read = client.read::<ShardRecord>(Key::Shard(shard(shard_number)));
                client.bump(&read.unwrap()).unwrap();
                true
            }
            Act::Served => {
                let ended = self.procs.remove(&at).unwrap();
                let later = ended.newest.saturating_sub(u64::from(shard_number) + 1);
                let kept = self.later.entry(at).or_default();
                *kept = later.max(*kept);
                self.quiet.retain(|quiet| *quiet != at);
                if !gone {
                    self.seen.served.insert(at, now);
                }
                true
            }
        }
    }

    pub(super) fn scripted(&mut self, now: u64) -> BTreeMap<u64, Vec<Status>> {
        let keys: Vec<(u64, u32)> = self.procs.keys().copied().collect();
        let (mut changed, mut pending) = (false, Vec::new());
        for at in keys {
            let (number, shard_number) = at;
            let record = self.lab.cell.shard(shard_number);
            let gone = record.owner != host(number) || self.lab.dead.contains(&number);
            let (drafts, act) = match gone {
                true => (Vec::new(), Act::Served),
                false => self.procs.get_mut(&at).unwrap().turn(now),
            };
            if drafts.iter().any(|draft| draft.phase == Phase::Starting) {
                self.seen.starts.entry(at).or_default().push(now);
            }
            changed |= self.settle(at, act, gone, now);
            pending.extend(drafts.into_iter().map(|draft| (at, draft)));
        }
        if changed {
            self.refresh();
        }
        let mut out: BTreeMap<u64, Vec<Status>> = BTreeMap::new();
        for ((number, shard_number), draft) in pending {
            let record = self.lab.cell.shard(shard_number);
            let run = (draft.run).unwrap_or_else(|| self.run_of(number, shard_number));
            let entries = self.lab.entries(number).into_iter();
            let carries = matches!(
                draft.phase,
                Phase::Recovering | Phase::Parked | Phase::Serving
            );
            let entry = entries
                .filter(|entry| carries && entry.shard.get() == shard_number)
                .map(|entry| VolumeEntry {
                    phase: Some(draft.phase),
                    ..entry
                })
                .next();
            let tenure =
                entry.filter(|_| matches!(draft.phase, Phase::Recovering | Phase::Serving));
            let status = Status {
                tenure: tenure.and_then(|entry| entry.tenure),
                entry,
                ended: draft.ended,
                ..Status::idle(record.shard, record.active, run, draft.phase)
            };
            out.entry(number).or_default().push(status);
        }
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Form {
    name: &'static str,
    a: bool,
    b: u32,
    c: bool,
}

const fn form(name: &'static str, a: bool, b: u32, c: bool) -> Form {
    Form { name, a, b, c }
}

const FORMS: [Form; 8] = [
    form("main", false, 0, false),
    form("A", true, 0, false),
    form("B3", false, 3, false),
    form("B8", false, 8, false),
    form("C", false, 0, true),
    form("A+C", true, 0, true),
    form("B3+C", false, 3, true),
    form("B8+C", false, 8, true),
];

#[derive(Debug, Clone, Copy)]
struct Case {
    size: (u64, u32),
    owners: usize,
    script: Script,
    out_us: Option<(u64, u64)>,
    rising_us: Option<u64>,
    ticks: usize,
}

struct Played {
    mesh: Mesh,
    from: u64,
    scripted: Vec<(u64, u32)>,
}

impl Script {
    fn at(self, from: u64) -> Self {
        let first = match self.first {
            First::Parks { until_us, restarts } => First::Parks {
                until_us: until_us.map(|until| from + until),
                restarts,
            },
            First::Ends => First::Ends,
            First::Rises { until_us } => First::Rises {
                until_us: from + until_us,
            },
        };
        Self {
            first,
            good_from_us: self.good_from_us.map(|good| from + good),
            ..self
        }
    }
}

fn play(form: Form, case: &Case) -> Played {
    play_with(form, false, case)
}

fn play_with(form: Form, exact: bool, case: &Case) -> Played {
    forms::set(form.a, form.b, form.c);
    forms::set_exact(exact);
    let mut mesh = Mesh::settled(case.size);
    let from = mesh.lab.cell.now_us;
    let mut scripted: Vec<(u64, u32)> = Vec::new();
    for number in 1..=case.size.1 {
        let owner = mesh.lab.cell.shard(number).owner.get();
        let fresh = scripted.iter().all(|(host, _)| *host != owner);
        if case.owners == usize::MAX || (scripted.len() < case.owners && fresh) {
            scripted.push((owner, number));
        }
    }
    mesh.watched = scripted.iter().map(|(_, shard)| *shard).collect();
    mesh.out = case.out_us.map(|(start, end)| (from + start, from + end));
    mesh.rising_us = case.rising_us;
    for &at in &scripted {
        mesh.hush(at.0, at.1);
        (mesh.procs).insert(at, Proc::new(case.script.at(from), from));
    }
    mesh.run(case.ticks);
    forms::set(false, 0, false);
    Played {
        mesh,
        from,
        scripted,
    }
}

fn seconds(tenths: u64) -> String {
    format!("{}.{}", tenths / 10, tenths % 10)
}

impl Played {
    fn tenths(&self, at: u64) -> u64 {
        at.saturating_sub(self.from) / 100_000
    }

    fn hosts(&self) -> Vec<u64> {
        let mut hosts: Vec<u64> = self.scripted.iter().map(|(host, _)| *host).collect();
        hosts.dedup();
        hosts.sort_unstable();
        hosts.dedup();
        hosts
    }

    fn fell(&self) -> Vec<(u64, u64)> {
        let fell = |number: u64| {
            let changes = self.mesh.health(number, self.from).into_iter();
            changes
                .filter(|(_, healthy)| !healthy)
                .map(|(at, _)| at)
                .next()
        };
        let hosts = self.hosts().into_iter();
        hosts
            .filter_map(|number| Some((number, fell(number)?)))
            .collect()
    }

    fn moved(&self) -> Vec<(u32, u64, u64, u64)> {
        self.mesh.moves(self.from)
    }

    fn mask(&self, at_us: u64) -> u32 {
        let steps = self.mesh.seen.unwell.iter();
        steps
            .filter(|(at, _)| *at == at_us)
            .map(|(_, mask)| *mask)
            .next()
            .unwrap_or(0)
    }

    fn fewer_than(&self, main: &Self) -> Option<(u64, u32)> {
        let first = |played: &Self| played.mesh.seen.moves.first().map(|moved| moved.at_us);
        let until = [first(self), first(main)].into_iter().flatten().min();
        let steps = main.mesh.seen.unwell.iter();
        let same = steps.filter(|(at, _)| until.is_none_or(|until| *at < until));
        let lost = same.map(|&(at, mask)| (at, mask & !self.mask(at)));
        lost.filter(|(_, mask)| *mask != 0)
            .map(|(at, mask)| (main.tenths(at), mask))
            .next()
    }

    fn line(&self, form: Form, main: Option<&Self>) -> String {
        let seen = &self.mesh.seen;
        let fell = self.fell();
        let fell_at: Vec<String> = fell.iter().map(|(_, at)| seconds(*at)).collect();
        let named = seen.nominations.iter().filter(|(at, ..)| *at >= self.from);
        let named: Vec<String> = named
            .map(|(at, by, shard)| {
                format!(
                    "{} by host {by} for shard {shard}",
                    seconds(self.tenths(*at))
                )
            })
            .collect();
        let moved: Vec<String> = (self.moved().iter())
            .map(|(shard, from, to, at)| format!("shard {shard} {from}->{to} at {}", seconds(*at)))
            .collect();
        let served: Vec<String> = (seen.served.iter())
            .map(|((host, shard), at)| format!("{host}/{shard} at {}", seconds(self.tenths(*at))))
            .collect();
        let last = seen.unwell.last().map_or(0, |(_, mask)| *mask);
        let unwell: Vec<u32> = (1..32).filter(|bit| last & (1 << bit) != 0).collect();
        let clear = seen
            .unwell
            .iter()
            .rev()
            .take_while(|(_, mask)| *mask == 0)
            .last();
        let clear = clear.map(|(at, _)| seconds(self.tenths(*at)));
        let bare = (1..=self.mesh.lab.cell.fixture.shards)
            .filter(|number| !self.mesh.lab.covered(*number))
            .count();
        let ends: Vec<String> = (self.scripted.iter().take(3))
            .map(|(host, number)| {
                let record = self.mesh.lab.cell.shard(*number);
                let row = self.mesh.lab.rows.iter().find(|(shard, _)| shard == number);
                format!(
                    "shard {number} of host {host}: owner {} standby {:?} row {:?}",
                    record.owner.get(),
                    record.standby.map(|standby| standby.get()),
                    row.map(|(_, row)| row.as_str()).unwrap_or("none")
                )
            })
            .collect();
        let fewer = main.and_then(|main| self.fewer_than(main));
        format!(
            "   {:<5} bit false {} of {} hosts {:?} | named {:?} | refused in the outage {} | moved {:?} | serves again {:?} | \
             no host unwell from {:?} | end: unwell {:?}, shards with no live standby {bare}, {:?} | fewer than main {:?}",
            form.name,
            fell.len(),
            self.hosts().len(),
            fell_at.iter().take(4).collect::<Vec<_>>(),
            named.iter().take(3).collect::<Vec<_>>(),
            seen.out_refusals,
            moved.iter().take(4).collect::<Vec<_>>(),
            served.iter().take(3).collect::<Vec<_>>(),
            clear,
            unwell,
            ends,
            fewer,
        )
    }
}

fn table(name: &str, case: &Case, forms: &[Form]) -> Vec<Played> {
    println!("== {name}");
    let mut played: Vec<Played> = Vec::new();
    for &form in forms {
        let run = play(form, case);
        println!("{}", run.line(form, played.first()));
        played.push(run);
    }
    let starts = played[0]
        .scripted
        .first()
        .and_then(|at| played[0].mesh.seen.starts.get(at));
    let starts = starts.into_iter().flatten().take(12);
    let starts: Vec<String> = starts.map(|at| seconds(played[0].tenths(*at))).collect();
    println!("   the first scripted process publishes `Starting` at {starts:?} s");
    played
}

const SMALL: (u64, u32) = (6, 3);
const TAKEN_AT_64: [(u32, u64, u64, u64); 1] = [(1, 2, 1, 640)];

impl Played {
    fn rows(&self) -> String {
        let first = self.scripted.first();
        let rows = first
            .map(|(_, shard)| self.mesh.rows(*shard))
            .unwrap_or_default();
        let missing = first.and_then(|(host, _)| self.mesh.seen.missing_reports.get(host));
        let unhealthy = first.and_then(|(host, _)| self.mesh.seen.unhealthy_reports.get(host));
        format!(
            "rows {rows:?}, reports with a producer missing {:?}, sealed unhealthy {:?}",
            missing.copied().unwrap_or(0),
            unhealthy.copied().unwrap_or(0)
        )
    }

    fn fell_at(&self) -> Vec<u64> {
        self.fell().into_iter().map(|(_, at)| at).collect()
    }

    fn served_at(&self) -> Vec<u64> {
        let served = self.mesh.seen.served.values();
        served.map(|at| self.tenths(*at)).collect()
    }
}

fn one(script: Script, ticks: usize) -> Case {
    Case {
        size: SMALL,
        owners: 1,
        script,
        out_us: None,
        rising_us: None,
        ticks,
    }
}

fn parks(until_us: Option<u64>, restarts: bool) -> Script {
    Script {
        first: First::Parks { until_us, restarts },
        ..Script::LOOP
    }
}

fn shown(name: &str, case: &Case) -> Vec<Played> {
    let played = table(name, case, &FORMS);
    for (form, run) in FORMS.iter().zip(&played) {
        println!("   {:<5} {}", form.name, run.rows());
        assert_eq!(run.fewer_than(&played[0]), None, "{}", form.name);
    }
    played
}

fn pinned(played: &[Played], fell: [Option<u64>; 8], moved: [Option<u64>; 8]) {
    for (at, form) in FORMS.iter().enumerate() {
        let run = &played[at];
        assert_eq!(run.fell_at().first().copied(), fell[at], "{}", form.name);
        let taken = run.moved().first().map(|moved| moved.3);
        assert_eq!(taken, moved[at], "{}", form.name);
    }
}

#[test]
fn row_1_a_process_that_never_gets_past_starting() {
    let case = one(Script::LOOP, 60);
    let played = shown(
        "row 1: every start ends behind its `Starting` status",
        &case,
    );
    let fell = [None, Some(600), Some(655), Some(1040)];
    let moved = [None, Some(640), Some(700), Some(1080)];
    pinned(
        &played,
        [fell, fell].concat().try_into().unwrap(),
        [moved, moved].concat().try_into().unwrap(),
    );
    assert_eq!(played[1].moved(), TAKEN_AT_64);
}

#[test]
fn row_2_a_parked_row_whose_process_is_gone() {
    let case = one(parks(Some(30 * SECOND), false), 60);
    let played = shown(
        "row 2: a park publishes for 30 s, then its process is gone",
        &case,
    );
    let (none, fell, moved) = ([None; 4], [Some(895); 4], [Some(940); 4]);
    pinned(
        &played,
        [none, fell].concat().try_into().unwrap(),
        [none, moved].concat().try_into().unwrap(),
    );
}

#[test]
fn row_3_a_park_that_runs_and_publishes() {
    let case = one(parks(None, false), 60);
    let played = shown("row 3: a park publishes each second for 600 s", &case);
    pinned(&played, [None; 8], [None; 8]);
}

type Cell = (Option<u64>, Option<u64>, Option<u64>);

fn sweep(name: &str, launch_us: u64, halves: &[u64]) -> Vec<Vec<Cell>> {
    println!("== {name}");
    let mut cells: Vec<Vec<Cell>> = vec![Vec::new(); FORMS.len()];
    for &half in halves {
        let script = Script {
            stretch_us: half * STEP,
            launch_us,
            good_from_us: Some(0),
            ..Script::LOOP
        };
        let case = one(script, 30);
        let mut main: Option<Played> = None;
        for (at, form) in FORMS.iter().enumerate() {
            let run = play(*form, &case);
            let fewer = main.as_ref().and_then(|main| run.fewer_than(main));
            assert_eq!(fewer, None, "{} at {half} half seconds", form.name);
            let taken = run.moved().first().map(|moved| moved.3);
            let fell = run.fell_at().first().copied();
            cells[at].push((fell, taken, run.served_at().first().copied()));
            main = main.or(Some(run));
        }
    }
    let show = |at: &Option<u64>| at.map_or("-".to_owned(), seconds);
    for (form, row) in FORMS.iter().zip(&cells) {
        let line = halves.iter().zip(row).map(|(half, (fell, taken, served))| {
            format!(
                "{} s: false {} taken {} serves {}",
                seconds(half * 5),
                show(fell),
                show(taken),
                show(served)
            )
        });
        let line: Vec<String> = line.collect();
        println!("   {:<5} {}", form.name, line.join(" | "));
    }
    cells
}

#[test]
fn row_4_a_slow_but_good_start() {
    let near = sweep(
        "row 4a: a good start 1 s behind the end, by the time from `Starting` to its next status",
        0,
        &[20, 100, 118, 119, 120, 121, 122, 126, 128, 130, 132, 140],
    );
    assert_eq!(
        near[0][5],
        (None, None, Some(645)),
        "main: 60.5 s in `Starting`"
    );
    assert_eq!(near[0][6].0, Some(615), "main: 61 s in `Starting`");
    assert_eq!(
        near[1][2],
        (None, None, Some(630)),
        "form A: 59 s in `Starting`"
    );
    assert_eq!(near[1][3], (Some(600), None, Some(635)), "form A: 59.5 s");
    let far = sweep(
        "row 4b: the same behind a launch of 51.5 s, the start bound of a policy at the grace sum",
        103 * STEP,
        &[4, 15, 16, 20, 22, 23, 24, 26, 120, 121, 122],
    );
    assert_eq!(
        far[0][8],
        (None, None, Some(1155)),
        "main: 60 s in `Starting`"
    );
    assert_eq!(
        far[1][1],
        (None, None, Some(630)),
        "form A: 7.5 s in `Starting`"
    );
    assert_eq!(
        far[1][2],
        (Some(600), None, Some(635)),
        "form A: 8 s in `Starting`"
    );
    assert_eq!(
        far[1][8],
        (Some(600), Some(640), None),
        "form A: 60 s in `Starting`"
    );
    assert_eq!(
        far[2], far[0],
        "form B at 3 reads a first start as main does"
    );
    assert_eq!(
        far[3], far[0],
        "form B at 8 reads a first start as main does"
    );
}

#[test]
fn row_7_a_restart_s_park_that_publishes_nothing() {
    let silent = Script {
        run_us: 100_000 * SECOND,
        ..Script::LOOP
    };
    let played = shown(
        "row 7: one start publishes `Starting`, parks and publishes nothing more",
        &one(silent, 30),
    );
    let main = played[0].fell_at().first().copied();
    assert_eq!(
        main,
        Some(615),
        "main: the grace behind the `Starting` status"
    );
    for (form, run) in FORMS.iter().zip(&played) {
        let fell = run.fell_at().first().copied();
        assert!(fell <= main, "{}: {fell:?}", form.name);
        assert_eq!(run.moved().len(), 1, "{}", form.name);
    }
}

fn outage(size: (u64, u32), owners: usize, out_s: u64, ticks: usize) -> Case {
    let script = Script {
        good_from_us: Some(out_s * SECOND),
        ..Script::LOOP
    };
    Case {
        size,
        owners,
        script,
        out_us: Some((0, out_s * SECOND)),
        rising_us: None,
        ticks,
    }
}

#[test]
fn row_5_a_store_outage_longer_than_the_grace() {
    for (owners, count) in [(1, "one restarting owner"), (2, "two restarting owners")] {
        for (out_s, taken) in [
            (90, [None, Some(905), Some(905), None]),
            (120, [None, Some(1205), Some(1205), Some(1205)]),
        ] {
            let name =
                format!("row 5: the store is out for {out_s} s, {count}, 6 hosts and 3 shards");
            let played = shown(&name, &outage(SMALL, owners, out_s, 40));
            for (at, form) in FORMS.iter().enumerate() {
                let moved = played[at].moved();
                assert_eq!(
                    moved.first().map(|moved| moved.3),
                    taken[at % 4],
                    "{}",
                    form.name
                );
                let served = played[at].served_at().len();
                assert_eq!(moved.len() + served, owners, "{}", form.name);
            }
        }
    }
}

#[test]
fn row_5_three_restarting_owners_stand_under_the_brake() {
    for (out_s, back) in [(90, 995), (120, 1250)] {
        let name = format!(
            "row 5: the store is out for {out_s} s, three restarting owners, 6 hosts and 3 shards"
        );
        let played = shown(&name, &outage(SMALL, 3, out_s, 40));
        for (form, run) in FORMS.iter().zip(&played) {
            assert_eq!(run.moved(), [], "{}", form.name);
            assert_eq!(run.served_at(), [back; 3], "{}", form.name);
        }
        assert_eq!(played[1].fell_at(), [600; 3]);
    }
}

fn at_scale(owners: usize, count: &str) {
    let name = format!("row 5: the store is out for 120 s, {count}, 30 hosts and 72 shards");
    let case = outage(ZONE, owners, 120, 40);
    let played = table(&name, &case, &FORMS[..4]);
    for (form, run) in FORMS.iter().zip(&played) {
        println!("   {:<5} {}", form.name, run.rows());
        let repairs: usize = run.mesh.seen.repair_turns.values().sum();
        println!("   {:<5} turns with a repair demand {repairs}", form.name);
        assert_eq!(run.fewer_than(&played[0]), None, "{}", form.name);
        assert_eq!(run.moved(), [], "{}", form.name);
        assert!(
            run.served_at().iter().all(|at| *at == 1250),
            "{}",
            form.name
        );
        assert_eq!(run.served_at().len(), run.scripted.len(), "{}", form.name);
    }
    assert_eq!(played[1].fell_at().len(), played[1].hosts().len());
}

#[test]
fn row_5_at_scale_three_restarting_owners() {
    at_scale(3, "three restarting owners");
}

#[test]
fn row_5_at_scale_every_owner_restarts() {
    at_scale(usize::MAX, "every owner restarting");
}

#[test]
fn row_6_a_park_that_ends_and_leaves_its_last_parked_row() {
    let publishes = Script {
        good_from_us: Some(0),
        ..parks(Some(30 * SECOND), true)
    };
    let played = shown(
        "row 6a: the park ends at 30 s and the next start publishes and serves",
        &one(publishes, 30),
    );
    pinned(&played, [None; 8], [None; 8]);
    let mute = Script {
        mute: true,
        ..parks(Some(30 * SECOND), true)
    };
    let played = shown(
        "row 6b: the park ends at 30 s and every next start ends ahead of its first status",
        &one(mute, 60),
    );
    let (none, fell, moved) = ([None; 4], [Some(895); 4], [Some(940); 4]);
    pinned(
        &played,
        [none, fell].concat().try_into().unwrap(),
        [none, moved].concat().try_into().unwrap(),
    );
}

#[test]
fn row_1_with_starts_that_each_run_for_8_s() {
    let slow = Script {
        run_us: 8 * SECOND,
        ..Script::LOOP
    };
    let name = "row 1b: every start ends 8 s behind its `Starting` status";
    let played = shown(name, &one(slow, 60));
    let fell: Vec<Option<u64>> = (played.iter())
        .map(|run| run.fell_at().first().copied())
        .collect();
    assert_eq!(fell[0], None, "main");
    assert_eq!(fell[1], Some(600), "form A");
    assert!(fell[1] < fell[2] && fell[2] < fell[3], "{fell:?}");
}

impl Mesh {
    pub(super) fn rise(&mut self, by: u64, number: u32, now: u64) {
        let Some(rise_us) = self.rising_us else {
            return;
        };
        self.hush(by, number);
        let script = Script {
            first: First::Rises {
                until_us: now + rise_us,
            },
            ..Script::LOOP
        };
        (self.procs).insert((by, number), Proc::new(script, now));
    }
}

fn slow(start_s: u64) -> Case {
    let script = Script {
        stretch_us: start_s * SECOND,
        recover_us: STEP,
        good_from_us: Some(0),
        ..Script::LOOP
    };
    Case {
        rising_us: Some(start_s * SECOND),
        ..one(script, 60)
    }
}

#[test]
fn a_start_longer_than_the_grace_on_every_host_under_the_rule_as_it_stands() {
    println!(
        "== main: the owner's restart and every successor's bring-up take the same time to a first serving status"
    );
    let mut seen = Vec::new();
    for start_s in [50, 60, 62, 66, 70, 90] {
        let run = play(FORMS[0], &slow(start_s));
        let moves: Vec<String> = (run.moved().iter())
            .map(|(_, from, to, at)| format!("{from}->{to} at {}", seconds(*at)))
            .collect();
        let served: Vec<String> = (run.mesh.seen.served.iter())
            .map(|((host, _), at)| format!("host {host} at {}", seconds(run.tenths(*at))))
            .collect();
        let record = run.mesh.lab.cell.shard(1);
        println!(
            "   {start_s} s: {} takeovers {:?} | serves {served:?} | at 600 s: owner {}, attempts {}, a scripted process still rising {}",
            moves.len(),
            moves.iter().take(10).collect::<Vec<_>>(),
            record.owner.get(),
            record.attempts,
            !run.mesh.procs.is_empty()
        );
        seen.push((start_s, moves.len(), served.len()));
        println!(
            "      the shard's rows {:?} | reports sealed unhealthy {:?} | with a producer missing {:?}",
            run.mesh.rows(1),
            run.mesh.seen.unhealthy_reports,
            run.mesh.seen.missing_reports
        );
    }
    assert_eq!(seen[0], (50, 0, 1), "a start inside the grace serves");
    assert_eq!(seen[1], (60, 0, 1));
    assert_eq!(
        seen[2].1, 0,
        "62 s: declared for less than the detector needs"
    );
    let (_, moves, served) = seen[4];
    assert!(
        moves >= 8 && served == 0,
        "70 s: {moves} takeovers, {served} served"
    );
}

#[test]
fn row_5_at_scale_one_restarting_owner() {
    let name = "row 5: the store is out for 120 s, one restarting owner, 30 hosts and 72 shards";
    let played = table(name, &outage(ZONE, 1, 120, 40), &FORMS[..4]);
    for (form, run) in FORMS.iter().zip(&played) {
        let moved = run.moved();
        println!("   {:<5} every shard that moved: {moved:?}", form.name);
        assert_eq!(run.fewer_than(&played[0]), None, "{}", form.name);
    }
    assert_eq!(played[0].moved(), []);
}

#[test]
fn a_start_longer_than_the_grace_at_30_hosts_under_the_rule_as_it_stands() {
    println!(
        "== main, 30 hosts and 72 shards: one owner restarts, and every start takes the same time"
    );
    let mut seen = Vec::new();
    for start_s in [50, 70] {
        let case = Case {
            size: ZONE,
            ..slow(start_s)
        };
        let run = play(FORMS[0], &case);
        let moved = run.moved();
        let mut shards: Vec<u32> = moved.iter().map(|moved| moved.0).collect();
        shards.sort_unstable();
        shards.dedup();
        let first: Vec<String> = (moved.iter().take(12))
            .map(|(shard, from, to, at)| format!("{shard}: {from}->{to} at {}", seconds(*at)))
            .collect();
        let most = run
            .mesh
            .seen
            .unwell
            .iter()
            .map(|(_, mask)| mask.count_ones());
        let repairs: usize = run.mesh.seen.repair_turns.values().sum();
        println!(
            "   {start_s} s: {} takeovers of {} shards {shards:?} | first {first:?} | serving statuses behind a start {} | \
             starts still rising at 600 s {} | most hosts unhealthy at one step {:?} | turns with a repair demand {repairs}",
            moved.len(),
            shards.len(),
            run.mesh.seen.served.len(),
            run.mesh.procs.len(),
            most.max()
        );
        seen.push((moved.len(), shards.len(), run.mesh.procs.len()));
    }
    assert_eq!(seen[0], (0, 0, 0), "a start inside the grace serves");
    assert!(seen[1].0 >= 8 && seen[1].2 >= 1, "70 s: {:?}", seen[1]);
}

mod agent_gone;
mod bump_loop;
