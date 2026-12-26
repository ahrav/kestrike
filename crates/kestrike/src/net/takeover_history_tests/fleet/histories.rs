//! Each ignored history case runs its script on every root and prints one tab-separated line per root with the
//! counts [`Samples`] collects at round end, then prints each count's median, minimum, and maximum across roots.
//!
//! - SERVED-BY-THE-CHECK: a round counts as served for a shard only where [`serves`](super::serves) holds for the
//!   tenure in the shard's slot against the shard record the store holds in that round, on a running host that the
//!   zone double lists.
//! - MOVES-FROM-THE-RECORD: a move is a pair of adjacent committed versions of the shard record whose owners differ,
//!   and a restart is a pair with one owner and a greater attempt count.

use std::cell::{Cell as Flag, RefCell};
use std::panic::{AssertUnwindSafe, catch_unwind};

use super::alarms::{self, AlarmLog};
use super::faults::{Action, Episode, Faults, Trigger};
use super::hosts::{self, BESIDE, FAULTED, HELD_RERUN_ROUNDS, SHARED, STALL_ROUNDS, TAKER, Up};
use super::*;
use crate::failover::report::alarm_tests::catalog;
use crate::storage::store::sim::Arm;

const DEFINITION: &str = "definition\tA round is one turn of the fleet: 0.0001 s of the fleet's clock (ROUND_US, \
     100 us). The host agents' detector window is 1 round and their report period 10 rounds, where a host's \
     defaults are 1 s and 10 s, so a history of 300 rounds stands for five minutes. A round counts as served for a \
     shard only where the fleet's own serving check holds in it for the tenure of the shard record's owner: the \
     authority reads Serving inside its Report window, the owner is Live, the client session is active and the \
     route is bound to the record's tenure, on a running host. No status word enters the count. A move is a change \
     of the shard record's owner to another host; a restart is a bump of the record's attempts with the owner \
     unchanged; a start is a Starting status that an incarnation of an owner process of the shard published, \
     counted by the exit label it carries. The faulted shards are the ones whose volume, owner process or owner's \
     host the history's script faults; every count runs from the round the hosts start in. unserved, moves, \
     restarts and starts sum over the faulted shards, other_moves and other_unserved over every other shard, \
     max_moves is the highest count of moves of one shard, unhealthy_rounds sums each running host's rounds with \
     its agent's health bit false, flip_requests is the fleet's count of flip requests that tenures and recoveries of the \
     faulted shards raised, page_unsettled is the first round the catalog row shard-unserved fired in (HISTORY_UNSETTLED names other \
     rows, separated by commas), and \
     pages and tickets name each catalog row that fired with its first round.";

const COLUMNS: &str = "columns\thistory\troot\trounds\tunserved\tunserved_by_shard\tmoves\trestarts\tstarts\t\
     starts_by_label\tother_moves\tother_unserved\tmax_moves\tunhealthy_hosts\tunhealthy_rounds\t\
     unhealthy_by_host\tflip_requests\tpage_unsettled\tpages\ttickets\tblockers\tverdict";

/// The catalog row that pages for a shard unserved past the zone loop's unserved bound.
const UNSETTLED: &str = "shard-unserved";

const GRACE_ROUNDS: u64 = 60;
const FIVE_MINUTES: u64 = 300;
const TEN_MINUTES: u64 = 600;

thread_local! {
    static SAMPLES: RefCell<Option<Samples>> = const { RefCell::new(None) };
    static LOOP: Flag<Loop> = const { Flag::new(Loop::OFF) };
    static SHARE_ROUNDS: Flag<Option<u64>> = const { Flag::new(None) };
}

#[derive(Default)]
struct Samples {
    rounds: u64,
    unserved: Vec<u64>,
    records: Vec<Vec<ShardRecord>>,
    unhealthy: Vec<u64>,
    sealed: AlarmLog,
    start: u64,
    blockers: Vec<(u32, String, u64)>,
    trace: Vec<String>,
    last: Vec<(u64, bool)>,
    bits: Vec<bool>,
    base: Vec<usize>,
    hosts: Vec<u64>,
    starts: Vec<Vec<String>>,
    booted: Vec<usize>,
    flips: Vec<usize>,
    flipped: Vec<usize>,
    closed: Vec<String>,
}

pub(super) fn closed(serving: &Serving<'_>, authority: &crate::storage::AuthorityReport) {
    if authority.flip.is_none() {
        return;
    }
    SAMPLES.with(|samples| {
        if let Some(samples) = samples.borrow_mut().as_mut() {
            samples.closed.push(format!(
                "s{} tenure {:?} closes with a flip request: state {:?} withdrawal {:?} bring-up {:?}",
                serving.shard.get(),
                serving.tenure,
                authority.state,
                authority.withdrawal,
                serving.risen
            ));
        }
    });
}

pub(super) fn share_interval() -> Option<u64> {
    SHARE_ROUNDS.get().map(|rounds| rounds * ROUND_US)
}

pub(super) fn sample(fleet: &Fleet<'_>, live: &Live<'_>) {
    if fleet.hosts.is_empty() {
        return;
    }
    SAMPLES.with(|samples| {
        if let Some(samples) = samples.borrow_mut().as_mut() {
            samples.take(fleet, live);
        }
    });
}

impl Samples {
    fn take(&mut self, fleet: &Fleet<'_>, live: &Live<'_>) {
        let cells = fleet.cells.len();
        self.unserved.resize(cells, 0);
        self.last.resize(cells, (0, true));
        self.unhealthy.resize(fleet.hosts.len(), 0);
        self.bits.resize(fleet.hosts.len(), true);
        self.start = fleet.host_start;
        self.hosts = fleet.hosts.iter().map(|host| host.host.get()).collect();
        let since = fleet.round - fleet.host_start;
        self.rounds += 1;
        for (at, tenure) in live.iter().enumerate().take(cells) {
            let record = fleet.record_now(at);
            let up = (fleet.member_of(record.owner))
                .is_some_and(|member| fleet.hosts[member].up == Up::Running)
                && !fleet.lost(record.owner);
            let tenure = tenure.as_ref();
            let served =
                up && tenure.is_some_and(|serving| serves(&fleet.cells[at], serving, &record));
            self.unserved[at] += u64::from(!served);
            let now = (record.owner.get(), served);
            if self.last[at] != now {
                let shard = fleet.cells[at].placement.shard.get();
                let line = format!("{since}: s{shard} owner H{} served {served}", now.0);
                self.trace.push(line);
                self.last[at] = now;
            }
        }
        self.flips = (fleet.cells.iter())
            .map(|cell| cell.flip_requests)
            .collect();
        if self.flipped.is_empty() {
            self.flipped = self.flips.clone();
        }
        let closed = std::mem::take(&mut self.closed);
        self.trace
            .extend(closed.into_iter().map(|line| format!("{since}: {line}")));
        self.records = (fleet.cells.iter())
            .map(|cell| cell.history(&fleet.store))
            .collect();
        self.starts = (fleet.cells.iter())
            .map(|cell| {
                let log = cell.supervised.borrow();
                let labels = log.iter().filter_map(|entry| match entry {
                    supervised::Supervised::Starting { ended, .. } => {
                        Some(ended.map_or("none".to_owned(), |label| format!("{label:?}")))
                    }
                    _ => None,
                });
                labels.collect()
            })
            .collect();
        if self.base.is_empty() {
            self.base = self.records.iter().map(Vec::len).collect();
            self.booted = self.starts.iter().map(Vec::len).collect();
        }
        let t = fleet.detector_now();
        for (member, host) in fleet.hosts.iter().enumerate() {
            let agent = host.agent.as_ref().filter(|_| host.up == Up::Running);
            let healthy = agent.is_none_or(|agent| agent.healthy(t + fleet.agent_phase(member)));
            self.unhealthy[member] += u64::from(!healthy);
            if self.bits[member] != healthy {
                let line = format!("{since}: H{} healthy {healthy}", host.host.get());
                self.trace.push(line);
                self.bits[member] = healthy;
            }
        }
        let seen = self.sealed.sealed.len();
        (self.sealed.sealed).extend_from_slice(&fleet.alarms.sealed[seen..]);
        self.blockers = (fleet.recon.runs.iter())
            .map(|(shard, blocker, from, _)| (*shard, format!("{blocker:?}"), *from))
            .collect();
    }

    fn since_start(&self, at: usize) -> &[ShardRecord] {
        let from = self.base.get(at).map_or(0, |base| base.saturating_sub(1));
        self.records.get(at).map_or(&[], |records| &records[from..])
    }

    fn moves(&self, at: usize) -> u64 {
        let pairs = self.since_start(at).windows(2);
        pairs.filter(|pair| pair[0].owner != pair[1].owner).count() as u64
    }

    fn restarts(&self, at: usize) -> u64 {
        let pairs = self.since_start(at).windows(2);
        let bumped = pairs
            .filter(|pair| pair[0].owner == pair[1].owner && pair[1].attempts > pair[0].attempts);
        bumped.count() as u64
    }

    fn started(&self, at: usize) -> &[String] {
        let from = self.booted.get(at).copied().unwrap_or(0);
        self.starts.get(at).map_or(&[], |starts| &starts[from..])
    }

    fn fired(&self) -> Vec<(String, u64, bool)> {
        static SHIPPED: std::sync::LazyLock<serde_json::Value> = std::sync::LazyLock::new(catalog);
        let rows = SHIPPED["rows"].as_array().expect("the catalog's rows");
        let paging = |id: &str| {
            rows.iter()
                .any(|row| row["id"] == id && row["severity"] == "page")
        };
        let (inputs, _) = alarms::inputs(&self.sealed);
        let mut first: Vec<(String, u64, bool)> = Vec::new();
        for fired in alarms::fired(&SHIPPED, &inputs) {
            let round = (fired.at_us / ROUND_US).saturating_sub(self.start);
            match first.iter_mut().find(|(row, ..)| *row == fired.row) {
                Some((_, at, _)) => *at = (*at).min(round),
                None => {
                    let page = paging(&fired.row);
                    first.push((fired.row, round, page));
                }
            }
        }
        first.sort_by(|a, b| (a.1, &a.0).cmp(&(b.1, &b.0)));
        first
    }
}

#[derive(Clone, Copy)]
struct Loop {
    cell: usize,
    life: u64,
    refused_rounds: u64,
    seeded_host_only: bool,
    seen: (usize, u64),
}

impl Loop {
    const OFF: Self = Self {
        cell: 0,
        life: 0,
        refused_rounds: 0,
        seeded_host_only: false,
        seen: (0, 0),
    };

    const fn killed(cell: usize, life: u64) -> Self {
        Self {
            cell,
            life,
            ..Self::OFF
        }
    }

    const fn refused(cell: usize, rounds: u64, seeded_host_only: bool) -> Self {
        Self {
            cell,
            refused_rounds: rounds,
            seeded_host_only,
            ..Self::OFF
        }
    }
}

pub(super) fn refused_start(fleet: &Fleet<'_>, member: usize, at: usize) -> Option<Arm> {
    let looped = LOOP.get();
    if looped.refused_rounds == 0 || at != looped.cell || fleet.hosts.is_empty() {
        return None;
    }
    let owner = fleet.record_now(at).owner == fleet.topology.members[member].host;
    let seeded = !looped.seeded_host_only || member == fleet.cells[at].placement.owner;
    let within = fleet.round.saturating_sub(fleet.host_start) <= looped.refused_rounds;
    (owner && seeded && within).then_some(Arm::Unavailable)
}

fn successor_loads_for_the_loop_s_life(fleet: &Fleet<'_>) -> bool {
    let mut looped = LOOP.get();
    let owner = fleet.record_now(looped.cell).owner == fleet.topology.members[TAKER].host;
    if owner && looped.seen.0 == 0 {
        looped.seen = (1, fleet.round);
        LOOP.set(looped);
    }
    owner && fleet.round >= looped.seen.1 + looped.life
}

fn ends<const K: usize>(fleet: &Fleet<'_>) -> bool {
    let mut looped = LOOP.get();
    let cell = &fleet.cells[looped.cell];
    let count = cell.recoveries.len();
    if looped.seen.0 != count {
        looped.seen = (count, fleet.round);
        LOOP.set(looped);
    }
    hosts::booted(fleet)
        && count > K
        && fleet.round >= looped.seen.1 + looped.life
        && !fleet.rising_at(looped.cell)
}

const ENDS: [fn(&Fleet<'_>) -> bool; 8] = [
    ends::<0>, ends::<1>, ends::<2>, ends::<3>, ends::<4>, ends::<5>, ends::<6>, ends::<7>,
];

fn kill_due<const T: u64>(fleet: &Fleet<'_>) -> bool {
    let since = fleet.round.saturating_sub(fleet.host_start);
    hosts::booted(fleet) && since >= T && !fleet.rising_at(LOOP.get().cell)
}

const TIMED: [fn(&Fleet<'_>) -> bool; 8] = [
    kill_due::<1>,
    kill_due::<41>,
    kill_due::<81>,
    kill_due::<121>,
    kill_due::<161>,
    kill_due::<201>,
    kill_due::<241>,
    kill_due::<281>,
];

struct History {
    name: &'static str,
    config: fn(u64) -> Config,
    script: Option<fn() -> Vec<Episode>>,
    rerun: Option<u64>,
    grace: Option<u64>,
    looped: Loop,
    share_rounds: Option<u64>,
    faulted: &'static [usize],
}

impl History {
    const fn standing(
        name: &'static str,
        config: fn(u64) -> Config,
        faulted: &'static [usize],
    ) -> Self {
        Self {
            name,
            config,
            script: None,
            rerun: None,
            grace: None,
            looped: Loop::OFF,
            share_rounds: None,
            faulted,
        }
    }
}

struct Figures {
    counts: [u64; 11],
    unserved_by: String,
    starts_by: String,
    tickets: String,
    unhealthy_by: String,
    unsettled: Option<u64>,
    pages: String,
    blockers: String,
    verdict: String,
}

fn listed(parts: Vec<String>) -> String {
    match parts.is_empty() {
        true => "-".to_owned(),
        false => parts.join(","),
    }
}

impl Figures {
    fn of(history: &History, samples: &Samples, verdict: String) -> Self {
        let cells = samples.unserved.len();
        let shard = |at: usize| {
            let named = samples.records.get(at).and_then(|records| records.last());
            named.map_or(at as u32 + 1, |record| record.shard.get())
        };
        let faulted = |at: &usize| history.faulted.contains(at);
        let sum = |of: &dyn Fn(usize) -> u64, faulty: bool| -> u64 {
            (0..cells).filter(|at| faulted(at) == faulty).map(of).sum()
        };
        let unserved = |at: usize| samples.unserved[at];
        let moves = |at: usize| samples.moves(at);
        let restarts = |at: usize| samples.restarts(at);
        let flips = |at: usize| (samples.flips[at] - samples.flipped[at]) as u64;
        let unhealthy: Vec<(usize, u64)> = (samples.unhealthy.iter().copied().enumerate())
            .filter(|(_, rounds)| *rounds > 0)
            .collect();
        let starts = |at: usize| samples.started(at).len() as u64;
        let mut labels: Vec<(&str, usize)> = Vec::new();
        let started = (history.faulted.iter()).flat_map(|&at| samples.started(at));
        for label in started {
            match labels.iter_mut().find(|(of, _)| of == label) {
                Some((_, count)) => *count += 1,
                None => labels.push((label, 1)),
            }
        }
        let fired = samples.fired();
        let unsettled = std::env::var("HISTORY_UNSETTLED").unwrap_or_else(|_| UNSETTLED.to_owned());
        let rows = |page: bool| {
            let of = fired.iter().filter(move |(.., paging)| *paging == page);
            listed(of.map(|(row, round, _)| format!("{row}@{round}")).collect())
        };
        let shards: Vec<u32> = history.faulted.iter().map(|&at| shard(at)).collect();
        let blockers = (samples.blockers.iter())
            .filter(|(of, ..)| shards.contains(of))
            .map(|(of, blocker, from)| format!("s{of}:{blocker}@{from}"));
        Self {
            counts: [
                samples.rounds,
                sum(&unserved, true),
                sum(&moves, true),
                sum(&restarts, true),
                sum(&starts, true),
                sum(&moves, false),
                sum(&unserved, false),
                (0..cells).map(moves).max().unwrap_or(0),
                unhealthy.len() as u64,
                unhealthy.iter().map(|(_, rounds)| rounds).sum(),
                sum(&flips, true),
            ],
            unserved_by: listed(
                (history.faulted.iter())
                    .filter(|&&at| at < cells)
                    .map(|&at| format!("s{}:{}", shard(at), samples.unserved[at]))
                    .collect(),
            ),
            unhealthy_by: listed(
                (unhealthy.iter())
                    .map(|(member, rounds)| format!("H{}:{rounds}", samples.hosts[*member]))
                    .collect(),
            ),
            starts_by: listed(
                (labels.iter())
                    .map(|(label, count)| format!("{label}:{count}"))
                    .collect(),
            ),
            unsettled: (fired.iter())
                .find(|(row, ..)| unsettled.split(',').any(|named| named == row))
                .map(|(_, round, _)| *round),
            pages: rows(true),
            tickets: rows(false),
            blockers: listed(blockers.collect()),
            verdict,
        }
    }

    fn line(&self, name: &str, root: u64) -> String {
        let [
            rounds,
            unserved,
            moves,
            restarts,
            starts,
            other_moves,
            other_unserved,
            most,
            hosts,
            unhealthy,
            flips,
        ] = self.counts;
        let unsettled = self
            .unsettled
            .map_or("-".to_owned(), |round| round.to_string());
        format!(
            "history\t{name}\t{root}\t{rounds}\t{unserved}\t{}\t{moves}\t{restarts}\t{starts}\t{}\t\
             {other_moves}\t{other_unserved}\t{most}\t{hosts}\t{unhealthy}\t{}\t{flips}\t{unsettled}\t{}\t{}\t{}\t{}",
            self.unserved_by,
            self.starts_by,
            self.unhealthy_by,
            self.pages,
            self.tickets,
            self.blockers,
            self.verdict
        )
    }
}

fn stat(mut values: Vec<u64>, which: usize) -> String {
    values.sort_unstable();
    let Some((&lowest, &highest)) = values.first().zip(values.last()) else {
        return "-".to_owned();
    };
    let (below, above) = (values[(values.len() - 1) / 2], values[values.len() / 2]);
    match which {
        0 if (below + above) % 2 == 0 => ((below + above) / 2).to_string(),
        0 => format!("{}.5", (below + above) / 2),
        1 => lowest.to_string(),
        _ => highest.to_string(),
    }
}

fn summary(name: &str, rows: &[Figures]) -> Vec<String> {
    let column = |at: usize| rows.iter().map(|row| row.counts[at]).collect::<Vec<u64>>();
    let rose: Vec<u64> = rows.iter().filter_map(|row| row.unsettled).collect();
    let mut verdicts: Vec<(&str, usize)> = Vec::new();
    for row in rows {
        match verdicts.iter_mut().find(|(word, _)| *word == row.verdict) {
            Some((_, count)) => *count += 1,
            None => verdicts.push((&row.verdict, 1)),
        }
    }
    let tally: Vec<String> = (verdicts.iter())
        .map(|(word, count)| format!("{count} of {}: {word}", rows.len()))
        .collect();
    let stats = ["median", "lowest", "highest"].iter().enumerate();
    stats
        .map(|(which, label)| {
            let counts: Vec<String> = (0..11).map(|at| stat(column(at), which)).collect();
            let c = |at: usize| counts[at].as_str();
            let (pages, verdict) = match which {
                0 => (
                    format!("rose on {} of {} roots", rose.len(), rows.len()),
                    tally.join(" | "),
                ),
                _ => ("-".to_owned(), "-".to_owned()),
            };
            format!(
                "history\t{name}\t{label}\t{}\t{}\t-\t{}\t{}\t{}\t-\t{}\t{}\t{}\t{}\t{}\t-\t{}\t{}\t{pages}\t-\t-\t{verdict}",
                c(0),
                c(1),
                c(2),
                c(3),
                c(4),
                c(5),
                c(6),
                c(7),
                c(8),
                c(9),
                c(10),
                stat(rose.clone(), which),
            )
        })
        .collect()
}

fn verdict(report: &Report, standing: bool) -> String {
    if standing {
        return format!("credit {}", report.credit().word());
    }
    let first = hosts::unscripted_exit(report).or_else(|| supervised::starting_order(report));
    let mut open: Vec<String> = first.iter().map(Verdict::word).collect();
    let named = report.verdicts.named();
    let unpassed = named.iter().filter(|(_, verdict)| !verdict.passed());
    open.extend(unpassed.map(|(name, verdict)| format!("{name}: {}", verdict.word())));
    match open.is_empty() {
        true => "oracles pass".to_owned(),
        false => format!("oracles {}", open.join("; ")),
    }
}

fn play(history: &History, root: u64) -> (Samples, Option<Report>, String, bool) {
    let config = (history.config)(root);
    SAMPLES.set(Some(Samples::default()));
    LOOP.set(history.looped);
    SHARE_ROUNDS.set(history.share_rounds);
    let played = catch_unwind(AssertUnwindSafe(|| {
        let mut draws = Draws::record(config.root);
        let mut fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS)?;
        if let Some(script) = history.script {
            fleet.faults = Faults::new(script(), fleet.topology.members.len());
            fleet.alarms.scripted = true;
        }
        if history.rerun.is_some() {
            fleet.held_rerun_rounds = history.rerun;
        }
        if let Some(grace) = history.grace {
            fleet.grace_us = Some(grace * ROUND_US);
        }
        let _guards = guards(&config);
        fleet.play_script(draws)
    }));
    LOOP.set(Loop::OFF);
    SHARE_ROUNDS.set(None);
    let samples = SAMPLES.take().expect("the samples the run armed");
    let (word, early) = match &played {
        Ok(Ok(report)) => (verdict(report, history.script.is_none()), false),
        Ok(Err(Stopped::Stalled(stall))) => {
            let round = stall.round.saturating_sub(samples.start);
            (format!("stalled [{}] at round {round}", stall.waited), true)
        }
        Ok(Err(stopped)) => (format!("stopped [{stopped:?}]"), true),
        Err(panic) => {
            let text = (panic.downcast_ref::<String>().map(String::as_str))
                .or_else(|| panic.downcast_ref::<&str>().copied());
            (format!("panicked [{}]", text.unwrap_or("no message")), true)
        }
    };
    let report = played.ok().and_then(Result::ok);
    (samples, report, word.replace(['\t', '\n'], " "), early)
}

fn roots() -> std::ops::RangeInclusive<u64> {
    let last = std::env::var("HISTORY_ROOTS").ok();
    1..=last.and_then(|last| last.parse().ok()).unwrap_or(20)
}

fn table(history: &History) -> Vec<Figures> {
    println!("{DEFINITION}");
    println!("{COLUMNS}");
    let traced = std::env::var_os("HISTORY_TRACE").is_some();
    let (mut rows, mut early) = (Vec::new(), Vec::new());
    for root in roots() {
        let (samples, report, word, ended_early) = play(history, root);
        let figures = Figures::of(history, &samples, word);
        println!("{}", figures.line(history.name, root));
        if let Some(report) = report.filter(|_| traced) {
            let windows = report.degraded.windows.len();
            let (reads, writes) = (report.duties.reads, report.duties.writes);
            let name = history.name;
            println!(
                "trace\t{name}\t{root}\tstore windows {windows} duty reads {reads} writes {writes}"
            );
            for &at in history.faulted {
                let shard = &report.shards[at];
                let loads: Vec<(u64, u64)> = (shard.recoveries.iter())
                    .map(|recovered| (recovered.host.get(), recovered.rounds))
                    .collect();
                let (number, blockers) = (shard.placement.shard.get(), &shard.blockers);
                println!("trace\t{name}\t{root}\ts{number} blockers {blockers:?} loads {loads:?}");
            }
        }
        if traced {
            for line in &samples.trace {
                println!("trace\t{}\t{root}\t{line}", history.name);
            }
        }
        rows.push(figures);
        if ended_early {
            early.push(root);
        }
    }
    for line in summary(history.name, &rows) {
        println!("{line}");
    }
    assert!(
        early.is_empty(),
        "{}: runs ended early on roots {early:?}",
        history.name
    );
    rows
}

fn stalled() -> Vec<Episode> {
    Scenario::Stall.episodes(false)
}

fn shared_stalled() -> Vec<Episode> {
    Scenario::SharedStall.episodes(false)
}

fn store_away(members: Vec<usize>) -> Vec<Episode> {
    vec![Episode {
        trigger: Trigger::When(hosts::booted),
        scope: members,
        action: Action::Outage,
        heal: Some(FIVE_MINUTES),
    }]
}

fn away_one() -> Vec<Episode> {
    store_away(vec![3])
}

fn away_two() -> Vec<Episode> {
    store_away(vec![3, 4])
}

fn away_three() -> Vec<Episode> {
    store_away(vec![2, 3, 4])
}

fn kill_when(&due: &fn(&Fleet<'_>) -> bool) -> Episode {
    Episode {
        trigger: Trigger::When(due),
        scope: Vec::new(),
        action: Action::Kill(FAULTED),
        heal: None,
    }
}

fn kills() -> Vec<Episode> {
    ENDS.iter().map(kill_when).collect()
}

fn timed_kills() -> Vec<Episode> {
    TIMED.iter().map(kill_when).collect()
}

fn one_kill() -> Vec<Episode> {
    TIMED.iter().take(1).map(kill_when).collect()
}

#[test]
#[ignore = "a measured history of the fault table; run by name with --ignored --nocapture"]
fn control_a_healthy_fleet_with_no_fault() {
    let history = History::standing("control", Config::settle, &[FAULTED]);
    for (root, row) in roots().zip(table(&history)) {
        assert_eq!(row.counts[1..], [0; 10], "root {root}");
        assert_eq!(
            (row.unsettled, row.pages.as_str()),
            (None, "-"),
            "root {root}"
        );
        assert_eq!(row.verdict, "credit pass", "root {root}");
    }
    let (_, sampled, ..) = play(&history, 1);
    let unsampled = run(&Config::settle(1)).expect("a run inside the limits");
    assert_eq!(
        sampled.map(|report| report.digest()),
        Some(unsampled.digest())
    );
}

#[test]
#[ignore = "a measured history of the fault table; run by name with --ignored --nocapture"]
fn one_stalled_volume_that_holds() {
    table(&History::standing("stall", Config::stall, &[FAULTED]));
}

#[test]
#[ignore = "a measured history of the fault table; run by name with --ignored --nocapture"]
fn one_stalled_volume_that_holds_under_a_rerun_every_8_rounds() {
    table(&History {
        script: Some(stalled),
        rerun: Some(HELD_RERUN_ROUNDS),
        ..History::standing("stall+rerun8", Config::stall, &[FAULTED])
    });
}

#[test]
#[ignore = "a measured history of the fault table; run by name with --ignored --nocapture"]
fn the_shared_stall() {
    table(&History::standing(
        "shared-stall",
        Config::shared_stall,
        &[SHARED],
    ));
}

#[test]
#[ignore = "a measured history of the fault table; run by name with --ignored --nocapture"]
fn the_shared_stall_under_a_rerun_every_8_rounds() {
    table(&History {
        script: Some(shared_stalled),
        rerun: Some(HELD_RERUN_ROUNDS),
        ..History::standing("shared-stall+rerun8", Config::shared_stall, &[SHARED])
    });
}

#[test]
#[ignore = "a measured history of the fault table; run by name with --ignored --nocapture"]
fn the_store_away_for_300_rounds_for_one_host() {
    table(&History {
        script: Some(away_one),
        grace: Some(GRACE_ROUNDS),
        ..History::standing("store-away-1-host", Config::settle, &[3])
    });
}

#[test]
#[ignore = "a measured history of the fault table; run by name with --ignored --nocapture"]
fn the_store_away_for_300_rounds_for_two_hosts() {
    table(&History {
        script: Some(away_two),
        grace: Some(GRACE_ROUNDS),
        ..History::standing("store-away-2-hosts", Config::settle, &[3, 5])
    });
}

#[test]
#[ignore = "a measured history of the fault table; run by name with --ignored --nocapture"]
fn the_store_away_for_300_rounds_for_three_hosts() {
    table(&History {
        script: Some(away_three),
        grace: Some(GRACE_ROUNDS),
        ..History::standing("store-away-3-hosts", Config::settle, &[3, 4, 5])
    });
}

#[test]
#[ignore = "a measured history of the fault table; run by name with --ignored --nocapture"]
fn a_loop_that_travels_with_the_shard_whose_starts_end_inside_one_round() {
    table(&History {
        script: Some(timed_kills),
        grace: Some(GRACE_ROUNDS),
        looped: Loop::refused(FAULTED, FIVE_MINUTES, false),
        ..History::standing("loop-travels-short-load", Config::settle, &[FAULTED])
    });
}

#[test]
#[ignore = "a measured history of the fault table; run by name with --ignored --nocapture"]
fn a_loop_that_travels_with_the_shard_whose_loads_outlast_the_reconciler_s_tick() {
    table(&History {
        script: Some(kills),
        grace: Some(GRACE_ROUNDS),
        looped: Loop::killed(FAULTED, 1),
        ..History::standing("loop-travels-long-load", Config::settle, &[FAULTED])
    });
}

#[test]
#[ignore = "a measured history of the fault table; run by name with --ignored --nocapture"]
fn a_loop_that_lives_on_one_host() {
    table(&History {
        script: Some(one_kill),
        grace: Some(GRACE_ROUNDS),
        looped: Loop::refused(FAULTED, FIVE_MINUTES, true),
        ..History::standing("loop-on-host", Config::settle, &[FAULTED])
    });
}

const SLOW_SHARE_BYTES: u64 = 6 * 24_576;
const SLOW_SHARE_ROUNDS: u64 = 350;
const EIGHTH_MINUTE: u64 = 450;

fn slow_loads(root: u64) -> Config {
    let mut config = Config::settle(root);
    config.shape.share_bytes = SLOW_SHARE_BYTES;
    config
}

fn owner_lost() -> Vec<Episode> {
    vec![Episode {
        trigger: Trigger::When(hosts::booted),
        scope: vec![2],
        action: Action::Crash,
        heal: None,
    }]
}

fn owner_lost_then_successor_lost() -> Vec<Episode> {
    let mut script = owner_lost();
    script.push(Episode {
        trigger: Trigger::When(successor_loads_for_the_loop_s_life),
        scope: vec![TAKER],
        action: Action::Crash,
        heal: None,
    });
    script
}

fn held_successor_lost() -> Vec<Episode> {
    let held = |fleet: &Fleet<'_>| {
        fleet.cells[BESIDE]
            .held
            .iter()
            .any(|(member, _)| *member == TAKER)
    };
    vec![
        Episode {
            trigger: Trigger::When(hosts::booted),
            scope: Vec::new(),
            action: Action::Stall(BESIDE),
            heal: Some(STALL_ROUNDS),
        },
        Episode {
            trigger: Trigger::When(held),
            scope: vec![TAKER],
            action: Action::Crash,
            heal: None,
        },
    ]
}

#[test]
#[ignore = "a measured history of the fault table; run by name with --ignored --nocapture"]
fn a_first_load_of_ten_minutes_on_a_healthy_host() {
    table(&History {
        script: Some(owner_lost),
        share_rounds: Some(SLOW_SHARE_ROUNDS),
        ..History::standing("slow-load", slow_loads, &[BESIDE])
    });
}

#[test]
#[ignore = "a measured history of the fault table; run by name with --ignored --nocapture"]
fn a_first_load_of_ten_minutes_whose_host_is_lost_in_its_eighth_minute() {
    table(&History {
        script: Some(owner_lost_then_successor_lost),
        share_rounds: Some(SLOW_SHARE_ROUNDS),
        looped: Loop::killed(BESIDE, EIGHTH_MINUTE),
        ..History::standing("slow-load-host-lost", slow_loads, &[BESIDE])
    });
}

#[test]
#[ignore = "a measured history of the fault table; run by name with --ignored --nocapture"]
fn a_first_load_of_ten_minutes_under_a_restart_grace_of_60_rounds() {
    table(&History {
        script: Some(owner_lost),
        grace: Some(GRACE_ROUNDS),
        share_rounds: Some(SLOW_SHARE_ROUNDS),
        ..History::standing("slow-load-past-grace", slow_loads, &[BESIDE])
    });
}

#[test]
#[ignore = "a measured history of the fault table; run by name with --ignored --nocapture"]
fn a_successor_that_held_and_is_then_lost() {
    table(&History {
        script: Some(held_successor_lost),
        rerun: Some(HELD_RERUN_ROUNDS),
        ..History::standing("held-successor-lost", Config::stall, &[BESIDE])
    });
}
