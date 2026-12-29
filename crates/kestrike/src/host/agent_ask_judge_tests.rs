use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};

use super::agent_hosts_tests::{H, Hosts, Q};
use super::agent_partition_oracle_tests::{
    Drawn, Event, Version, both_ways, draw, full, one_way, play_by, ring, shrink, told,
};
use crate::failover::detect::host::{BOTH, CAPPED, HOLD, ISSUED, WAIT};
use crate::storage::seeded::SplitMix64;

const FORMER: u8 = 0;
const N: usize = 4;
const FORMS: [(&str, u8); N] = [
    ("parent", FORMER),
    ("change", BOTH),
    ("third form", BOTH | CAPPED),
    ("third form without the wait", HOLD | CAPPED),
];
const SPAN: u64 = 60;
const AT: u64 = 12 * H;
const NEVER: u64 = u64::MAX;

type Form<'a> = &'a (dyn Fn(u64) -> u8 + Sync);

fn number(name: &str, other: u64) -> u64 {
    std::env::var(name).map_or(other, |v| v.parse().unwrap())
}

fn over<T: Send>(seeds: Range<u64>, each: impl Fn(u64) -> T + Sync) -> Vec<(u64, T)> {
    let threads = number("OZS_THREADS", 30);
    let next = AtomicU64::new(seeds.start);
    let mut all: Vec<(u64, T)> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| {
                    let mut mine = Vec::new();
                    loop {
                        let seed = next.fetch_add(1, Ordering::Relaxed);
                        if seed >= seeds.end {
                            return mine;
                        }
                        mine.push((seed, each(seed)));
                    }
                })
            })
            .collect();
        let taken = workers.into_iter().flat_map(|w| w.join().unwrap());
        taken.collect()
    });
    all.sort_by_key(|(seed, _)| *seed);
    all
}

fn gone(drawn: &Drawn) -> BTreeMap<u64, u64> {
    let mut acts = Vec::new();
    for event in &drawn.events {
        if let Event::Down {
            host, from, until, ..
        } = event
        {
            acts.push((*from, *host, true));
            if *until != u64::MAX {
                acts.push((*until, *host, false));
            }
        }
    }
    acts.sort_by_key(|(at, ..)| *at);
    let mut gone = BTreeMap::new();
    for (at, host, stops) in acts {
        match stops {
            true => {
                gone.entry(host).or_insert(at.next_multiple_of(Q));
            }
            false => {
                gone.remove(&host);
            }
        }
    }
    gone
}

fn listed(drawn: &Drawn) -> Vec<(u64, u64)> {
    let mut last = (0, &drawn.off);
    for event in &drawn.events {
        if let Event::Records { at, off } = event
            && *at != u64::MAX
            && *at >= last.0
        {
            last = (*at, off);
        }
    }
    let version = version_at(drawn, u64::MAX - 1);
    let placed = |h: u64| version.placed.iter().any(|(n, _)| *n == h);
    let on = (0..drawn.roles.len()).filter(|at| !last.1.contains(at));
    let on = on.filter(|at| placed(drawn.roles[*at].0) && placed(drawn.roles[*at].1));
    let named: BTreeSet<(u64, u64)> = on.map(|at| drawn.roles[at]).collect();
    named.into_iter().collect()
}

fn namings(hosts: &Hosts, standby: u64, owner: u64, from: u64) -> Vec<u64> {
    let of = hosts.witnesses.iter().filter(|w| {
        w.owner.get() == owner && hosts.nodes[w.observer].host.get() == standby && w.at >= from
    });
    of.map(|w| w.at).collect()
}

fn first(hosts: &Hosts, standby: u64, owner: u64, from: u64) -> u64 {
    let of = namings(hosts, standby, owner, from);
    of.first().copied().unwrap_or(NEVER)
}

fn windows(at: u64, from: u64) -> String {
    match at {
        NEVER => "never".to_owned(),
        at => format!("{:.2}", (at as f64 - from as f64) / H as f64),
    }
}

fn version_at(drawn: &Drawn, now: u64) -> &Version {
    let mut held = (0, &drawn.version);
    for event in &drawn.events {
        if let Event::Relist { at, version, .. } = event
            && *at <= now
            && *at >= held.0
        {
            held = (*at, version);
        }
    }
    held.1
}

fn hearers(drawn: &Drawn, hosts: &Hosts, standby: u64, owner: u64, now: u64) -> Vec<u64> {
    let version = version_at(drawn, now);
    let of = |h: u64| version.placed.iter().find(|(n, _)| *n == h).map(|p| p.1);
    let Some(inside) = of(owner) else {
        return Vec::new();
    };
    let node = |h: u64| hosts.nodes.iter().position(|n| n.host.get() == h);
    let (from, to) = (now.saturating_sub(6 * H), now + H + H / 2);
    let hears = |h: &u64| {
        let (Some(r), Some(x)) = (node(*h), node(owner)) else {
            return false;
        };
        let (mut last, mut newest) = (from, 0);
        for taken in &hosts.first_deliveries {
            if (taken.to, taken.from) != (r, x) || taken.sent < newest {
                continue;
            }
            newest = taken.sent;
            if taken.turn < from || taken.turn > to {
                continue;
            }
            if taken.turn - last > H + H / 2 || taken.sent + H + H / 2 < taken.turn {
                return false;
            }
            last = taken.turn;
        }
        last + H + H / 2 >= to
    };
    let apart = |h: &u64| *h != standby && *h != owner && of(*h).is_some_and(|at| at != inside);
    let all = version.placed.iter().map(|(h, _)| *h);
    all.filter(apart).filter(hears).collect()
}

fn forms(form: u8) -> impl Fn(u64) -> u8 + Sync {
    move |_| form
}

#[derive(Default, Clone)]
struct Tally {
    pairs: u64,
    at: [[[u64; 4]; 2]; N],
    first: [BTreeMap<u64, u64>; N],
    held: BTreeMap<String, u64>,
}

fn place(former: bool, change: bool) -> usize {
    usize::from(!former) * 2 + usize::from(!change)
}

const PLACES: [&str; 4] = [
    "named by both",
    "parent only",
    "change only",
    "named by neither",
];

fn histogram(of: &BTreeMap<u64, u64>) -> String {
    let rows = of.iter().map(|(k, n)| match *k {
        NEVER => format!("never:{n}"),
        k => format!("{k}:{n}"),
    });
    rows.collect::<Vec<_>>().join(" ")
}

fn formed(form: u64, hosts: usize, h: u64) -> u8 {
    let changed = match form {
        100 => h.is_multiple_of(2),
        101 => !h.is_multiple_of(2),
        102 => h <= hosts as u64 / 2,
        103 => h > hosts as u64 / 2,
        form => return form as u8,
    };
    if changed { BOTH } else { FORMER }
}

fn apart() -> bool {
    number("OZS_PHASED", 0) == 1
}

fn started_anew(d: &mut SplitMix64, hosts: &[(u64, u32)], apart: bool) -> Vec<Event> {
    if !apart {
        return Vec::new();
    }
    let anew = hosts.iter().map(|&(host, _)| {
        let from = 3 * H + d.below(6 * H);
        Event::Down {
            host,
            from,
            until: from + 1,
            lower: false,
        }
    });
    anew.collect()
}

struct Seen {
    down: usize,
    pair: (u64, u64),
    stop: u64,
    short: u64,
    end: u64,
    named: [Vec<u64>; N],
    wait: u64,
    suspects: [(usize, bool); 2],
}

fn suspects(hosts: &Hosts, h: u64) -> (usize, bool) {
    let node = hosts.nodes.iter().find(|n| n.host.get() == h).unwrap();
    let census = node.agent.watch().census();
    let left = census.suspect_left.is_some_and(|left| left > 0);
    (census.suspected, left)
}

type Named = (u64, u64, u64, Vec<u64>);

fn heard_and_named(drawn: &Drawn, hosts: &Hosts) -> Vec<Named> {
    let mut heard: BTreeMap<(u64, u64), (u64, Vec<u64>)> = BTreeMap::new();
    for w in &hosts.witnesses {
        let (s, x) = (hosts.nodes[w.observer].host.get(), w.owner.get());
        if heard.contains_key(&(s, x)) {
            continue;
        }
        let by = hearers(drawn, hosts, s, x, w.at);
        if !by.is_empty() {
            heard.insert((s, x), (w.at, by));
        }
    }
    let of = heard.into_iter().map(|((s, x), (at, by))| (s, x, at, by));
    of.collect()
}

fn drawn_pairs(seed: u64) -> (Vec<Seen>, [Vec<Named>; N]) {
    let mut drawn = draw(seed);
    let gone = gone(&drawn);
    let short = drawn.fault + 24 * H;
    let last = gone.values().copied().max();
    drawn.until = last.map_or(short, |last| (last + SPAN * H).max(short));
    let all = FORMS.map(|(_, form)| play_by(&drawn, &forms(form), true, &|_| false));
    let pairs: Vec<(u64, u64)> = (listed(&drawn).into_iter())
        .filter(|(owner, standby)| gone.contains_key(owner) && !gone.contains_key(standby))
        .collect();
    let mut seen = Vec::new();
    for (owner, standby) in pairs {
        let stop = gone[&owner];
        let named = std::array::from_fn(|at| namings(&all[at], standby, owner, stop));
        let mut wait = 0;
        if named[1].is_empty() && !named[0].is_empty() {
            let hosts = play_by(&drawn, &forms(WAIT), true, &|_| false);
            wait = first(&hosts, standby, owner, stop);
        }
        seen.push(Seen {
            down: gone.len(),
            pair: (owner, standby),
            stop,
            short,
            end: drawn.until,
            named,
            wait,
            suspects: [0, 1].map(|at| suspects(&all[at], standby)),
        });
    }
    let wrong = std::array::from_fn(|at| heard_and_named(&drawn, &all[at]));
    (seen, wrong)
}

fn drawn_rows(seeds: Range<u64>) {
    let mut tallies: [Tally; 3] = Default::default();
    let (mut wrong, mut fresh, mut lone) = ([0u64; N], [0u64; N], 0u64);
    let (mut runs, mut back) = ([0u64; N], 0u64);
    let name = |v: &Vec<u64>, by: u64| v.first().is_some_and(|at| *at < by);
    for (seed, (seen, named)) in over(seeds.clone(), drawn_pairs) {
        for s in seen {
            let t = &mut tallies[s.down.min(3) - 1];
            t.pairs += 1;
            for (at, (form, _)) in FORMS.iter().enumerate() {
                let short = place(name(&s.named[0], s.short), name(&s.named[at], s.short));
                let long = place(name(&s.named[0], NEVER), name(&s.named[at], NEVER));
                t.at[at][0][short] += 1;
                t.at[at][1][long] += 1;
                let first = s.named[at].first().map_or(NEVER, |f| (f - s.stop) / H);
                *t.first[at].entry(first).or_default() += 1;
                let mut held = |what: &str, is: bool| {
                    let what = format!("{form}: {what}");
                    *t.held.entry(what).or_default() += u64::from(is);
                };
                let run = s.named[0].last().zip(s.named[0].first());
                let once = run.is_some_and(|(last, first)| last - first < H);
                let stands = s.named[0].last().is_some_and(|at| at + 3 * H > s.end);
                if short == 1 {
                    held("a. parent only at the writer's end", true);
                    held("b.   named by this form by the end of the run", long == 0);
                    held("c.   the parent names it within one window alone", once);
                }
                if long == 1 {
                    held("d. parent only at the end of the run", true);
                    held("e.   the parent names it within one window alone", once);
                    held(
                        "f.   the parent still names it in the last three windows",
                        stands,
                    );
                }
                if let (Some(p), Some(c)) = (s.named[0].first(), s.named[at].first()) {
                    for by in [0, 1, 2, 4, 8, 16] {
                        held(
                            &format!("g. later than the parent by more than {by:02} windows"),
                            *c > p + by * H,
                        );
                    }
                    held("h. sooner than the parent", c < p);
                }
            }
            if s.named[1].is_empty() && !s.named[0].is_empty() {
                let of = |v: &Vec<u64>| windows(v.first().copied().unwrap_or(NEVER), s.stop);
                let last = *s.named[0].last().unwrap();
                println!(
                    "PAIR seed {seed} owner {} standby {} down {} | parent first {} last {} times {} | third form {} third form without the wait {} wait alone {} | suspects at the end parent {:?} change {:?}",
                    s.pair.0,
                    s.pair.1,
                    s.down,
                    of(&s.named[0]),
                    windows(last, s.stop),
                    s.named[0].len(),
                    of(&s.named[2]),
                    of(&s.named[3]),
                    windows(s.wait, s.stop),
                    s.suspects[0],
                    s.suspects[1],
                );
            }
        }
        let pairs =
            |at: usize| -> BTreeSet<(u64, u64)> { named[at].iter().map(|n| (n.0, n.1)).collect() };
        let p = pairs(0);
        for (at, (form, _)) in FORMS.iter().enumerate() {
            wrong[at] += named[at].len() as u64;
            for n in named[at].iter().filter(|n| !p.contains(&(n.0, n.1))) {
                fresh[at] += 1;
                if at > 0 {
                    println!(
                        "HEARD-NEW {form} seed {seed} standby {} owner {} at {} heard by {:?}",
                        n.0, n.1, n.2, n.3
                    );
                }
            }
        }
        let more = pairs(3).difference(&pairs(2)).count() as u64;
        lone += more;
        back += u64::from(more > 0);
        for (at, n) in runs.iter_mut().enumerate() {
            *n += u64::from(!named[at].is_empty());
        }
    }
    println!("SEEDS {seeds:?}");
    for (at, t) in tallies.iter().enumerate() {
        println!("DOWN {} hosts: {} pairs", at + 1, t.pairs);
        for (form, (name, _)) in FORMS.iter().enumerate() {
            for (end, row) in ["writer's end", "sixty windows"].iter().zip(t.at[form]) {
                let cells = PLACES.iter().zip(row).map(|(p, n)| format!("{p} {n}"));
                println!(
                    "  {name} at {end}: {}",
                    cells.collect::<Vec<_>>().join(", ")
                );
            }
            println!("  first, {name}: {}", histogram(&t.first[form]));
        }
        for (what, n) in &t.held {
            println!("  {what}: {n}");
        }
    }
    for (form, (name, _)) in FORMS.iter().enumerate() {
        println!(
            "HEARD AND NAMED {name}: {} pairs in {} histories, {} of them not by the parent",
            wrong[form], runs[form], fresh[form]
        );
    }
    println!(
        "HEARD AND NAMED by the third form without the wait and not with it: {lone} pairs in {back} histories"
    );
}

fn digest(seeds: Range<u64>, form: u8) {
    for (seed, (count, sum)) in over(seeds, |seed| {
        let hosts = play_by(&draw(seed), &forms(form), true, &|_| false);
        let mut sum = 0u64;
        for w in &hosts.witnesses {
            for part in [w.at, w.observer as u64, w.owner.get(), u64::from(w.boot)] {
                sum = (sum ^ part)
                    .wrapping_mul(0x0000_0100_0000_01B3)
                    .rotate_left(17);
            }
        }
        (hosts.witnesses.len(), sum)
    }) {
        println!("D {seed} {count} {sum:016x}");
    }
}

const FAULTS: [&str; 11] = [
    "none",
    "dead link",
    "link one way from the standby",
    "link one way to the standby",
    "1 percent lost",
    "5 percent lost",
    "10 percent lost",
    "delays to half a window",
    "delays to a window and a half",
    "one agent anew",
    "one host paused two windows",
];

const ZONES: [&[u64]; 5] = [
    &[2, 2, 2, 2],
    &[3, 3, 3],
    &[3, 3, 3, 3],
    &[4, 4, 4],
    &[4, 4, 4, 4],
];

struct Case {
    drawn: Drawn,
    owner: u64,
    standby: u64,
    stop: u64,
}

fn pick<T: Copy>(draws: &mut SplitMix64, of: &[T]) -> T {
    of[draws.below(of.len() as u64) as usize]
}

fn case(seed: u64, faults: &[usize], span: u64) -> Case {
    case_of(seed, faults, span, apart())
}

fn case_of(seed: u64, faults: &[usize], span: u64, apart: bool) -> Case {
    let mut draws = SplitMix64::new(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x0B12_0B12);
    let d = &mut draws;
    let version = Version::even(ZONES[(seed % 5) as usize]);
    let roles = match seed / 5 % 2 {
        0 => full(&version),
        _ => ring(&version),
    };
    let (owner, standby) = pick(d, &roles);
    let fault = AT + d.below(H);
    let live: Vec<u64> = (version.placed.iter().map(|(h, _)| *h))
        .filter(|h| *h != owner && *h != standby)
        .collect();
    let nodes = version.placed.clone();
    let starts = nodes.iter().map(|_| d.below(H)).collect();
    let mut events = vec![Event::Down {
        host: owner,
        from: fault,
        until: u64::MAX,
        lower: false,
    }];
    events.extend(started_anew(d, &nodes, apart));
    let (mut lost, mut delay) = (0, 0);
    for fault_of in faults {
        let time = |d: &mut SplitMix64| fault - 2 * H + d.below(9 * H);
        let someone = |d: &mut SplitMix64| match d.below(3) {
            0 => standby,
            _ => pick(d, &live),
        };
        let far = pick(d, &live);
        let from = match d.below(3) {
            0 => 0,
            _ => time(d),
        };
        let cut = |links| Event::Cut {
            links,
            from,
            until: u64::MAX,
            what: 0,
        };
        match fault_of {
            1 => events.push(cut(both_ways(&[standby], &[far]))),
            2 => events.push(cut(one_way(&[standby], &[far]))),
            3 => events.push(cut(one_way(&[far], &[standby]))),
            4 => lost = lost.max(10),
            5 => lost = lost.max(50),
            6 => lost = lost.max(100),
            7 => delay = delay.max(H / 2),
            8 => delay = delay.max(3 * H / 2),
            9 => {
                let from = time(d);
                events.push(Event::Down {
                    host: someone(d),
                    from,
                    until: from + 1 + d.below(H / 2),
                    lower: false,
                });
            }
            10 => {
                let from = time(d).next_multiple_of(Q);
                events.push(Event::Pause {
                    host: someone(d),
                    from,
                    until: from + 2 * H,
                });
            }
            _ => {}
        }
    }
    let drawn = Drawn {
        version,
        nodes,
        roles,
        off: Vec::new(),
        starts,
        seed,
        lost,
        delay,
        copies: 0,
        events,
        fault,
        until: fault + span * H,
    };
    let stop = gone(&drawn)[&owner];
    Case {
        drawn,
        owner,
        standby,
        stop,
    }
}

fn named_at(c: &Case, form: u64) -> u64 {
    let of = |h: u64| formed(form, c.drawn.nodes.len(), h);
    let named = |hosts: &Hosts| first(hosts, c.standby, c.owner, c.stop) != NEVER;
    let hosts = play_by(&c.drawn, &of, true, &named);
    first(&hosts, c.standby, c.owner, c.stop)
}

fn quantile(sorted: &[u64], of: f64) -> u64 {
    sorted[((sorted.len() - 1) as f64 * of) as usize]
}

type Row = (u64, u64);

fn lost_row(what: &str, rows: &[(u64, Row)]) {
    let count = |of: &dyn Fn(&Row) -> bool| rows.iter().filter(|(_, r)| of(r)).count();
    let mut p: Vec<u64> = rows
        .iter()
        .map(|(_, r)| r.0)
        .filter(|w| *w != NEVER)
        .collect();
    let mut c: Vec<u64> = rows
        .iter()
        .map(|(_, r)| r.1)
        .filter(|w| *w != NEVER)
        .collect();
    p.sort_unstable();
    c.sort_unstable();
    let later = |by: u64| count(&|r| r.0 != NEVER && r.1 != NEVER && r.1 > r.0 + by * H);
    let sooner = count(&|r| r.0 != NEVER && r.1 != NEVER && r.1 < r.0);
    let most = rows
        .iter()
        .map(|(_, r)| r)
        .filter(|r| r.0 != NEVER && r.1 != NEVER);
    let most = most.map(|r| r.1.saturating_sub(r.0)).max().unwrap_or(0);
    let w = |at: u64| format!("{:.2}", at as f64 / H as f64);
    println!(
        "ROW {what} | runs {} | never: parent {} change {} parent-only {} change-only {} | first p50/p99/max parent {}/{}/{} change {}/{}/{} | later {} by>1 {} by>2 {} by>4 {} most {} | sooner {}",
        rows.len(),
        count(&|r| r.0 == NEVER),
        count(&|r| r.1 == NEVER),
        count(&|r| r.0 != NEVER && r.1 == NEVER),
        count(&|r| r.0 == NEVER && r.1 != NEVER),
        w(quantile(&p, 0.5)),
        w(quantile(&p, 0.99)),
        w(quantile(&p, 1.0)),
        w(quantile(&c, 0.5)),
        w(quantile(&c, 0.99)),
        w(quantile(&c, 1.0)),
        later(0),
        later(1),
        later(2),
        later(4),
        w(most),
        sooner,
    );
}

fn sets(two: bool) -> Vec<Vec<usize>> {
    let single = (0..FAULTS.len()).map(|f| vec![f]);
    let class = |f: usize| match f {
        4..=6 => 4,
        7 | 8 => 7,
        f => f,
    };
    let pair = |a: usize| (a..FAULTS.len()).map(move |b| vec![a, b]);
    let apart =
        |s: &Vec<usize>| class(s[0]) != class(s[1]) || matches!(class(s[0]), 1 | 2 | 3 | 9 | 10);
    match two {
        false => single.collect(),
        true => (1..FAULTS.len()).flat_map(pair).filter(apart).collect(),
    }
}

fn label(set: &[usize]) -> String {
    let names = set.iter().map(|f| FAULTS[*f]);
    names.collect::<Vec<_>>().join(" + ")
}

fn without(c: &Case, h: u64) -> Option<Case> {
    if h == c.owner || h == c.standby {
        return None;
    }
    let mut drawn = c.drawn.clone();
    let at = drawn.nodes.iter().position(|(n, _)| *n == h)?;
    drawn.nodes.remove(at);
    drawn.starts.remove(at);
    drawn.version.placed.retain(|(n, _)| *n != h);
    drawn.roles.retain(|(a, b)| *a != h && *b != h);
    let named = |event: &Event| match event {
        Event::Cut { links, .. } => links.iter().any(|(a, b)| *a == h || *b == h),
        Event::Down { host, .. } | Event::Pause { host, .. } => *host == h,
        _ => false,
    };
    drawn.events.retain(|event| !named(event));
    Some(Case { drawn, ..*c })
}

fn smallest(mut c: Case, holds: &dyn Fn(&Case) -> bool) -> Case {
    loop {
        let mut next: Vec<Case> = Vec::new();
        let hosts: Vec<u64> = c.drawn.nodes.iter().map(|(h, _)| *h).collect();
        next.extend(hosts.iter().filter_map(|h| without(&c, *h)));
        for at in (0..c.drawn.events.len()).rev() {
            let mut drawn = c.drawn.clone();
            let gone = matches!(drawn.events[at], Event::Down { host, .. } if host == c.owner);
            if !gone {
                drawn.events.remove(at);
                next.push(Case { drawn, ..c });
            }
        }
        for at in 0..c.drawn.roles.len() {
            if c.drawn.roles[at] != (c.owner, c.standby) {
                let mut drawn = c.drawn.clone();
                drawn.roles.remove(at);
                next.push(Case { drawn, ..c });
            }
        }
        if c.drawn.starts.iter().any(|s| *s != 0) {
            let mut drawn = c.drawn.clone();
            drawn.starts.iter_mut().for_each(|s| *s = 0);
            next.push(Case { drawn, ..c });
        }
        if c.drawn.lost != 0 {
            let mut drawn = c.drawn.clone();
            drawn.lost = 0;
            next.push(Case { drawn, ..c });
        }
        if c.drawn.delay != 0 {
            let mut drawn = c.drawn.clone();
            drawn.delay = 0;
            next.push(Case { drawn, ..c });
        }
        match next.into_iter().find(|n| holds(n)) {
            Some(small) => c = small,
            None => return c,
        }
    }
}

fn lost_rows(seeds: Range<u64>, two: bool, change: u64) {
    let former = u64::from(FORMER);
    for set in sets(two) {
        let rows = over(seeds.clone(), |seed| {
            let c = case(seed, &set, SPAN);
            let of = |at: u64| if at == NEVER { NEVER } else { at - c.stop };
            (of(named_at(&c, former)), of(named_at(&c, change)))
        });
        lost_row(&label(&set), &rows);
        let latest = rows.iter().filter(|(_, r)| r.0 != NEVER && r.1 != NEVER);
        let latest = latest.max_by_key(|(_, r)| r.1.saturating_sub(r.0)).unwrap();
        if latest.1.1 > latest.1.0 + 2 * H {
            let holds = |c: &Case| {
                let (p, n) = (named_at(c, former), named_at(c, change));
                p != NEVER && n != NEVER && n > p + 2 * H
            };
            let c = smallest(case(latest.0, &set, SPAN), &holds);
            println!(
                "  latest, seed {}, smallest: owner {} standby {} parent {} change {}\n  {}",
                latest.0,
                c.owner,
                c.standby,
                windows(named_at(&c, former), c.stop),
                windows(named_at(&c, change), c.stop),
                told(&c.drawn)
            );
        }
        let bad = |r: &Row| r.0 != NEVER && r.1 == NEVER;
        let found: Vec<u64> = rows
            .iter()
            .filter(|(_, r)| bad(r))
            .map(|(s, _)| *s)
            .collect();
        if found.is_empty() {
            continue;
        }
        println!("  parent-only seeds {:?}", &found[..found.len().min(12)]);
        let small = found.iter().take(6).map(|seed| {
            let holds = |c: &Case| named_at(c, former) != NEVER && named_at(c, change) == NEVER;
            smallest(case(*seed, &set, SPAN), &holds)
        });
        let size = |c: &Case| {
            (
                c.drawn.events.len(),
                c.drawn.nodes.len(),
                c.drawn.roles.len(),
            )
        };
        let c = small.min_by_key(size).unwrap();
        println!(
            "  smallest: owner {} standby {} parent {} change never\n  {}",
            c.owner,
            c.standby,
            windows(named_at(&c, former), c.stop),
            told(&c.drawn)
        );
    }
}

fn lost_only_by(drawn: &Drawn, owner: u64, standby: u64, form: u64) -> Option<(u64, u64)> {
    if !listed(drawn).contains(&(owner, standby)) {
        return None;
    }
    let stop = *gone(drawn).get(&owner)?;
    let mut drawn = drawn.clone();
    drawn.until = gone(&drawn).values().copied().max()? + SPAN * H;
    let c = Case {
        drawn,
        owner,
        standby,
        stop,
    };
    let (former, change) = (named_at(&c, u64::from(FORMER)), named_at(&c, form));
    (former != NEVER && change == NEVER).then_some((former, stop))
}

fn pairs_shrunk(form: u64) {
    let all = std::env::var("OZS_PAIRS").unwrap();
    let pairs: Vec<(u64, u64, u64)> = (all.split(','))
        .map(|p| {
            let mut n = p.split(':').map(|n| n.parse().unwrap());
            (n.next().unwrap(), n.next().unwrap(), n.next().unwrap())
        })
        .collect();
    let rows = over(0..pairs.len() as u64, |at| {
        let (seed, owner, standby) = pairs[at as usize];
        let holds = |d: &Drawn| lost_only_by(d, owner, standby, form).is_some();
        let small = shrink(draw(seed), &holds);
        let (named, stop) = lost_only_by(&small, owner, standby, form).unwrap();
        let more = small.events.iter().filter(|e| match e {
            Event::Records { at, .. } => *at != u64::MAX,
            Event::Down { host, until, .. } => *host != owner || *until != u64::MAX,
            _ => true,
        });
        let more = more.count();
        let traffic = [small.lost, small.delay, small.copies]
            .iter()
            .filter(|n| **n > 0)
            .count();
        let down = gone(&small).len();
        (
            more + traffic,
            down,
            format!(
                "seed {seed} owner {owner} standby {standby}: {down} down, {more} further events and {traffic} of loss, delay and copies; the parent names it {} behind the stop, which is {} behind the first fault\n  {}",
                windows(named, stop),
                windows(stop, small.fault),
                told(&small)
            ),
        )
    });
    let mut counts: BTreeMap<(usize, usize), u64> = BTreeMap::new();
    let mut lines = Vec::new();
    for (_, (more, down, line)) in rows {
        *counts.entry((down, more)).or_default() += 1;
        lines.push((down + more, line));
    }
    println!("SHRUNK (hosts down, further faults) to pairs: {counts:?}");
    lines.sort();
    for (_, line) in lines {
        println!("{line}");
    }
}

type Cell = (Drawn, u64, u64, Vec<u64>);

fn cell(seed: u64, hearing: usize, delay: u64, cut_from_all: bool) -> Cell {
    cell_of(seed, hearing, delay, cut_from_all, apart())
}

fn cell_of(seed: u64, hearing: usize, delay: u64, cut_from_all: bool, apart: bool) -> Cell {
    let mut draws = SplitMix64::new(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x0B12_CE11);
    let d = &mut draws;
    let version = Version::even(&[4; 4]);
    let owner = 1 + d.below(16);
    let mine = version.placed.iter().find(|(h, _)| *h == owner).unwrap().1;
    let (inside, outside) = (version.members(mine), version.outside(mine));
    let standby = pick(d, &outside);
    let mut heard = Vec::new();
    while heard.len() < hearing {
        let h = pick(d, &outside);
        if h != standby && !heard.contains(&h) {
            heard.push(h);
        }
    }
    let deaf: Vec<u64> = outside
        .iter()
        .copied()
        .filter(|h| !heard.contains(h))
        .collect();
    let from = AT + d.below(H);
    let cut = |links| Event::Cut {
        links,
        from,
        until: u64::MAX,
        what: 0,
    };
    let mut events = vec![cut(both_ways(&[owner], &deaf))];
    events.extend(started_anew(d, &version.placed, apart));
    if cut_from_all {
        let others: Vec<u64> = inside.iter().copied().filter(|h| *h != owner).collect();
        events.push(cut(both_ways(&[standby], &others)));
    }
    let drawn = Drawn {
        nodes: version.placed.clone(),
        roles: full(&version),
        off: Vec::new(),
        starts: version.placed.iter().map(|_| d.below(H)).collect(),
        version,
        seed,
        lost: number("OZS_LOST", 0),
        delay,
        copies: 0,
        events,
        fault: from,
        until: from + 40 * H,
    };
    (drawn, owner, standby, heard)
}

fn wrongly(drawn: &Drawn, owner: u64, form: Form<'_>) -> BTreeMap<u64, u64> {
    let hosts = play_by(drawn, form, true, &|_| false);
    let mut named = BTreeMap::new();
    for w in hosts.witnesses.iter().filter(|w| w.owner.get() == owner) {
        let s = hosts.nodes[w.observer].host.get();
        if w.at + 2 * H <= drawn.until
            && !named.contains_key(&s)
            && !hearers(drawn, &hosts, s, owner, w.at).is_empty()
        {
            named.insert(s, w.at);
        }
    }
    named
}

fn cell_rows(seeds: Range<u64>) {
    for cut_from_all in [false, true] {
        for (hearing, delay) in [1, 2, 3]
            .into_iter()
            .flat_map(|n| [0, H / 2].map(|d| (n, d)))
        {
            let rows = over(seeds.clone(), |seed| {
                let (drawn, owner, standby, heard) = cell(seed, hearing, delay, cut_from_all);
                let of = |form: Form<'_>| wrongly(&drawn, owner, form);
                let mut all: Vec<BTreeMap<u64, u64>> =
                    FORMS.iter().map(|(_, form)| of(&forms(*form))).collect();
                let mixed = if number("OZS_HALVES", 0) == 1 {
                    &[100, 101, 102, 103][..]
                } else {
                    &[]
                };
                all.extend(mixed.iter().map(|form| of(&|h| formed(*form, 16, h))));
                (standby, heard, all)
            });
            let names = FORMS.iter().map(|(name, _)| *name);
            let names = names.chain([
                "even hosts changed",
                "odd hosts changed",
                "first half changed",
                "second half changed",
            ]);
            for (at, what) in names.enumerate().take(rows[0].1.2.len()) {
                let runs = rows.iter().filter(|(_, r)| !r.2[at].is_empty()).count();
                let own = rows
                    .iter()
                    .filter(|(_, r)| r.2[at].contains_key(&r.0))
                    .count();
                let mut split = String::new();
                if at >= N {
                    let new = |h: u64| formed(100 + (at - N) as u64, 16, h) == BOTH;
                    for (s_new, r_new) in
                        [(true, true), (true, false), (false, true), (false, false)]
                    {
                        let all = rows.iter().filter(|(_, r)| {
                            new(r.0) == s_new && r.1.iter().any(|h| new(*h)) == r_new
                        });
                        let n = all.clone().count();
                        let named = all.filter(|(_, r)| r.2[at].contains_key(&r.0)).count();
                        split += &format!(
                            " | standby {} hearer {}: {named} of {n}",
                            if s_new { "changed" } else { "parent" },
                            if r_new { "changed" } else { "parent" }
                        );
                    }
                }
                println!(
                    "CELL {} hearers {hearing} delay {delay} {what}: runs {} with a naming {runs}, by the drawn standby {own}{split}",
                    if cut_from_all {
                        "standby cut from the partition"
                    } else {
                        "owner cut alone"
                    },
                    rows.len(),
                );
            }
            let worse = rows
                .iter()
                .filter(|(_, r)| r.2[1].keys().any(|s| !r.2[0].contains_key(s)));
            let worse: Vec<u64> = worse.map(|(seed, _)| *seed).take(8).collect();
            println!("  a pair that the change names and the parent does not, seeds {worse:?}");
        }
    }
}

struct Held {
    rest: u64,
    taken: u64,
    named: u64,
}

fn held_until(c: &Case, form: u64) -> Held {
    let of = |h: u64| formed(form, c.drawn.nodes.len(), h);
    let hosts = play_by(&c.drawn, &of, true, &|_| false);
    let at = hosts
        .nodes
        .iter()
        .position(|n| n.host.get() == c.standby)
        .unwrap();
    let x = hosts
        .nodes
        .iter()
        .position(|n| n.host.get() == c.owner)
        .unwrap();
    let rest = hosts.nodes[at]
        .agent
        .watch()
        .rest(crate::failover::sim::host(c.owner));
    let rest = rest.unwrap_or(0).saturating_sub(at as u64 * 7 * H);
    let mine = |h: u64| c.drawn.nodes.iter().find(|(n, _)| *n == h).unwrap().1;
    let outside = |to: usize| to != at && mine(hosts.nodes[to].host.get()) != mine(c.owner);
    let taken = hosts
        .first_deliveries
        .iter()
        .filter(|t| t.from == x && outside(t.to));
    let taken = taken.map(|t| t.turn).max().unwrap_or(0);
    let named = first(&hosts, c.standby, c.owner, c.stop);
    Held {
        rest: rest.saturating_sub(c.stop),
        taken: taken.saturating_sub(c.stop),
        named: if named == NEVER {
            NEVER
        } else {
            named - c.stop
        },
    }
}

fn paused(seed: u64, pause: u64, apart: bool) -> Case {
    let mut c = case_of(seed, &[0], 3 * pause + 40, apart);
    let mut draws = SplitMix64::new(seed ^ 0x0B12_401D);
    let mine = |h: u64| c.drawn.nodes.iter().find(|(n, _)| *n == h).unwrap().1;
    let far: Vec<u64> = (c.drawn.nodes.iter())
        .filter(|(h, at)| *at != mine(c.owner) && *h != c.standby)
        .map(|(h, _)| *h)
        .collect();
    let host = pick(&mut draws, &far);
    let from = (c.stop - H + draws.below(H + H / 2)).next_multiple_of(Q);
    let until = from + pause * H;
    c.drawn.events.push(Event::Pause { host, from, until });
    c
}

fn hold_rows(seeds: Range<u64>) {
    let kinds = [
        "no pause",
        "a host outside paused",
        "that host and then the standby paused",
        "a host outside and the standby anew",
    ];
    let w = |at: u64| {
        if at == NEVER {
            "never".into()
        } else {
            format!("{:.2}", at as f64 / H as f64)
        }
    };
    for (kind, what) in kinds.iter().enumerate() {
        for pause in [2, 4, 8, 30] {
            if kind % 3 == 0 && pause > 2 {
                continue;
            }
            for (delay, copies) in [
                (0, 0),
                (H / 2, 0),
                (3 * H / 2, 0),
                (0, 1000),
                (3 * H / 2, 1000),
            ] {
                let rows = over(seeds.clone(), |seed| {
                    let mut c = case(seed, &[0], 3 * pause + 40);
                    let mut draws = SplitMix64::new(seed ^ 0x0B12_401D);
                    let d = &mut draws;
                    let mine = |h: u64| c.drawn.nodes.iter().find(|(n, _)| *n == h).unwrap().1;
                    let far: Vec<u64> = (c.drawn.nodes.iter())
                        .filter(|(h, at)| *at != mine(c.owner) && *h != c.standby)
                        .map(|(h, _)| *h)
                        .collect();
                    let host = pick(d, &far);
                    let from = (c.stop - H + d.below(H + H / 2)).next_multiple_of(Q);
                    let until = from + pause * H;
                    if kind == 1 || kind == 2 {
                        c.drawn.events.push(Event::Pause { host, from, until });
                    }
                    if kind == 2 {
                        let from = (until - H / 2 + d.below(2 * H)).next_multiple_of(Q);
                        let until = from + pause * H;
                        let host = c.standby;
                        c.drawn.events.push(Event::Pause { host, from, until });
                    }
                    if kind == 3 {
                        let from = c.stop + d.below(4 * H);
                        for host in [host, c.standby] {
                            c.drawn.events.push(Event::Down {
                                host,
                                from,
                                until: from + 1,
                                lower: false,
                            });
                        }
                    }
                    (c.drawn.delay, c.drawn.copies) = (delay, copies);
                    [FORMER, BOTH, BOTH | CAPPED].map(|form| held_until(&c, u64::from(form)))
                });
                println!(
                    "HOLD {what} {pause} windows, delay {delay}, copies {copies}: runs {}",
                    rows.len()
                );
                for (at, name) in [(1, "change"), (2, "third form")] {
                    let held = rows.iter().filter(|(_, r)| r[at].rest > 0).count();
                    let most = rows.iter().max_by_key(|(_, r)| r[at].rest).unwrap();
                    let behind = rows
                        .iter()
                        .map(|(_, r)| r[at].rest.saturating_sub(r[at].taken))
                        .max()
                        .unwrap();
                    let late = rows
                        .iter()
                        .filter(|(_, r)| r[at].named != NEVER && r[0].named != NEVER);
                    let late = late
                        .max_by_key(|(_, r)| r[at].named.saturating_sub(r[0].named))
                        .unwrap();
                    let never = rows
                        .iter()
                        .filter(|(_, r)| r[at].named == NEVER && r[0].named != NEVER)
                        .count();
                    println!(
                        "  {name}: held in {held}; longest hold {} behind the stop, seed {}; at most {} behind the last heartbeat that a host outside took; most later than the parent {} against {}, seed {}; latest naming {} (parent {}); never and the parent did {never}",
                        w(most.1[at].rest),
                        most.0,
                        w(behind),
                        w(late.1[at].named),
                        w(late.1[0].named),
                        late.0,
                        w(rows
                            .iter()
                            .map(|(_, r)| r[at].named)
                            .filter(|n| *n != NEVER)
                            .max()
                            .unwrap()),
                        w(rows
                            .iter()
                            .map(|(_, r)| r[0].named)
                            .filter(|n| *n != NEVER)
                            .max()
                            .unwrap()),
                    );
                }
            }
        }
    }
}

fn explain(drawn: &Drawn, owner: u64, standby: u64, zero: u64) {
    println!("{}", told(drawn));
    let w = |at: u64| (at as f64 - zero as f64) / H as f64;
    println!(
        "  windows below count from {:.2} behind the first fault",
        (zero as f64 - drawn.fault as f64) / H as f64
    );
    for (form, name) in [(FORMER, "parent"), (BOTH, "change")] {
        let states = std::cell::RefCell::new(Vec::<(u64, String)>::new());
        let s = drawn.nodes.iter().position(|(h, _)| *h == standby).unwrap();
        let look = |hosts: &Hosts| {
            let watch = hosts.nodes[s].agent.watch();
            let census = watch.census();
            let left = census.suspect_left.is_some_and(|left| left > 0);
            let now = hosts.now + s as u64 * 7 * H;
            let state = watch.state(crate::failover::sim::host(owner), now);
            let line = format!("suspects {} itself {left} | {state}", census.suspected);
            let mut states = states.borrow_mut();
            if states.last().is_none_or(|(_, last)| *last != line) {
                states.push((hosts.now, line));
            }
            false
        };
        let hosts = play_by(drawn, &forms(form), false, &look);
        println!(" {name}");
        let named: Vec<String> = (namings(&hosts, standby, owner, 0).iter())
            .map(|at| format!("{:.2}", w(*at)))
            .collect();
        println!("  named at {}", named.join(" "));
        for (at, line) in states
            .borrow()
            .iter()
            .filter(|(at, _)| w(*at) > -2.0)
            .take(number("OZS_LINES", 40) as usize)
        {
            println!("   {:.2} {line}", w(*at));
        }
        for (_, last, now) in hosts.gaps.iter().filter(|g| g.0 == s) {
            println!(
                "  the standby took no turn from {:.2} to {:.2}",
                w(*last),
                w(*now)
            );
        }
        for (at, _, view) in hosts.views.iter().filter(|v| v.1 == s) {
            let view: Vec<_> = view.iter().map(|(h, p)| (h.get(), p.0)).collect();
            println!("  the standby's directory from {:.2}: {view:?}", w(*at));
        }
        let x = hosts
            .nodes
            .iter()
            .position(|n| n.host.get() == owner)
            .unwrap();
        let heard = (0..hosts.nodes.len()).map(|node| {
            let last = hosts
                .first_deliveries
                .iter()
                .filter(|t| (t.to, t.from) == (node, x));
            let last = last.map(|t| t.turn).max().unwrap_or(0);
            format!("{}: {:.2}", hosts.nodes[node].host.get(), w(last))
        });
        println!(
            "  each host's last heartbeat of the owner {}",
            heard.collect::<Vec<_>>().join(", ")
        );
    }
}

fn explain_drawn(seed: u64) {
    let (owner, standby) = (number("OZS_OWNER", 1), number("OZS_STANDBY", 2));
    let form = number("OZS_FORM", 3);
    let mut drawn = draw(seed);
    if number("OZS_SHRINK", 0) == 1 {
        drawn = shrink(drawn, &|d| lost_only_by(d, owner, standby, form).is_some());
    }
    let gone = gone(&drawn);
    let last = gone.values().copied().max().unwrap_or(drawn.fault);
    drawn.until = last + number("OZS_SPAN", SPAN) * H;
    let zero = gone.get(&owner).copied().unwrap_or(drawn.fault);
    explain(&drawn, owner, standby, zero);
}

fn wrong_runs(seeds: Range<u64>, delay: u64, form: u8) -> usize {
    let named = |seed: &u64| {
        let (drawn, owner, _, _) = cell_of(*seed, 1, delay, false, true);
        !wrongly(&drawn, owner, &forms(form)).is_empty()
    };
    seeds.filter(named).count()
}

const CELLS: Range<u64> = 54_000_000..54_000_040;

#[test]
fn a_heard_owner_is_named_in_most_cells_of_agents_started_apart_once_a_first_window_quorum_counts_at_once()
 {
    let (waits, counts) = (
        wrong_runs(CELLS, H / 2, BOTH),
        wrong_runs(CELLS, H / 2, HOLD),
    );
    assert!(
        counts > 30 && waits < 15,
        "{waits} with the wait, {counts} without it"
    );
    assert_eq!(
        wrong_runs(CELLS, 0, BOTH),
        0,
        "without delay the one hearer is heard"
    );
}

#[test]
fn a_hold_counted_from_the_ask_names_more_heard_owners_and_one_with_late_copies_capped_no_more() {
    let of = |form| wrong_runs(CELLS, H / 2, form);
    let (receipt, ask, capped) = (of(BOTH), of(BOTH | ISSUED), of(BOTH | CAPPED));
    assert!(
        ask > receipt,
        "{ask} from the ask, {receipt} from the receipt"
    );
    assert_eq!(capped, receipt);
}

#[test]
fn a_lost_owner_is_named_less_than_a_window_later_where_agents_started_apart() {
    let mut later = 0;
    for seed in 55_000_000..55_000_200 {
        let c = case_of(seed, &[0], SPAN, true);
        let (former, change) = (
            named_at(&c, u64::from(FORMER)),
            named_at(&c, u64::from(BOTH)),
        );
        assert!(
            former <= change && change < former + H,
            "seed {seed}: {former} and {change}"
        );
        later += u64::from(change > former);
    }
    assert!(later > 100, "{later} of 200 named later");
}

#[test]
fn a_hold_with_late_copies_capped_ends_six_and_a_half_windows_behind_the_last_heartbeat_taken() {
    let most = |form: u8| {
        let held = (57_000_000..57_000_120).map(|seed| {
            let mut c = paused(seed, 4, true);
            c.drawn.copies = 1000;
            let held = held_until(&c, u64::from(form));
            held.rest.saturating_sub(held.taken)
        });
        held.max().unwrap()
    };
    let bound = 6 * H + H / 2;
    assert!(most(BOTH | CAPPED) <= bound);
    assert!(
        most(BOTH) > bound,
        "a late copy lengthens the hold from the receipt"
    );
}

#[test]
fn outside_rows() {
    let from = number("OZS_FROM", 50_000_000);
    let seeds = from..from + number("OZS_COUNT", 100);
    let form = number("OZS_FORM", 3);
    let Ok(mode) = std::env::var("OZS_MODE") else {
        return;
    };
    match mode.as_str() {
        "digest" => digest(seeds, form as u8),
        "drawn" => drawn_rows(seeds),
        "one" => lost_rows(seeds, false, form),
        "two" => lost_rows(seeds, true, form),
        "pairs" => pairs_shrunk(form),
        "cell" => cell_rows(seeds),
        "hold" => hold_rows(seeds),
        "explain" => explain_drawn(from),
        other => panic!("no mode {other}"),
    }
}
