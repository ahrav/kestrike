//! Owners on one host, each behind the egress shaper of its own device, under one outbound allowance of the
//! instance: a frame that finds the allowance spent counts on its own device and is not passed.

use super::envelope::{HostBudget, OwnerDemand, Supported, check};
use super::pace::Shaper;

/// A full DATA frame's bytes on the wire: an eighth of the 67,408 bytes `serve.rs` asserts for eight frames.
const FRAME: u64 = 8_426;
const TICK_US: u64 = 5;

#[derive(Clone, Copy)]
struct Span {
    from_us: u64,
    until_us: u64,
    demand: u64,
}

struct Owner {
    shaper: Option<Shaper>,
    spans: Vec<Span>,
    credit: f64,
    counter: u64,
    cuts: u64,
    last_seen: u64,
    sent: u64,
    passed: u64,
    over: u64,
    rate_low: u64,
    rate_high: u64,
}

impl Owner {
    fn new(spans: Vec<Span>) -> Self {
        Self {
            shaper: None,
            spans,
            credit: 0.0,
            counter: 0,
            cuts: 0,
            last_seen: 0,
            sent: 0,
            passed: 0,
            over: 0,
            rate_low: u64::MAX,
            rate_high: 0,
        }
    }

    fn demand(&self, now_us: u64) -> Option<u64> {
        (self.spans.iter())
            .find(|span| span.from_us <= now_us && now_us < span.until_us)
            .map(|span| span.demand)
    }

    fn clear(&mut self) {
        (self.sent, self.passed, self.over, self.cuts) = (0, 0, 0, 0);
        (self.rate_low, self.rate_high) = (u64::MAX, 0);
    }
}

struct Host {
    allowance: u64,
    depth: u64,
    tokens: f64,
}

fn tick(host: &mut Host, owners: &mut [Owner], now_us: u64, first: usize) {
    let count = owners.len();
    for step in 0..count {
        let owner = &mut owners[(first + step) % count];
        let Some(demand) = owner.demand(now_us) else {
            continue;
        };
        let shaper = owner.shaper.get_or_insert_with(|| Shaper::new(now_us));
        owner.credit =
            (owner.credit + demand as f64 * TICK_US as f64 / 1e6).min(64.0 * FRAME as f64);
        while owner.credit >= FRAME as f64 && shaper.take(now_us, FRAME) {
            owner.credit -= FRAME as f64;
            owner.sent += FRAME;
            if host.tokens >= FRAME as f64 {
                host.tokens -= FRAME as f64;
                owner.passed += FRAME;
            } else {
                owner.counter += 1;
                owner.over += FRAME;
            }
        }
        if now_us >= shaper.control_due_us() {
            owner.cuts += u64::from(owner.counter > owner.last_seen);
            owner.last_seen = owner.counter;
            shaper.control(now_us, Some(owner.counter));
        }
        if shaper.rate() != Shaper::UNSHAPED {
            owner.rate_low = owner.rate_low.min(shaper.rate());
            owner.rate_high = owner.rate_high.max(shaper.rate());
        }
    }
    host.tokens =
        (host.tokens + host.allowance as f64 * TICK_US as f64 / 1e6).min(host.depth as f64);
}

const MS: u64 = 1_000;
const END: u64 = u64::MAX;

fn run(name: &str, host: &mut Host, owners: &mut [Owner], windows: &[(u64, u64)]) {
    let (mut now, mut first, mut at) = (0, 0, 0);
    while at < windows.len() {
        let (from, until) = (windows[at].0 * MS, windows[at].1 * MS);
        if now == from {
            owners.iter_mut().for_each(Owner::clear);
        }
        tick(host, owners, now, first);
        first = (first + 1) % owners.len();
        now += TICK_US;
        if now == until {
            let seconds = (until - from) as f64 / 1e6;
            let rate = |bytes: u64| bytes as f64 / seconds / 1e6;
            let (sent, passed): (u64, u64) = (
                owners.iter().map(|owner| owner.sent).sum(),
                owners.iter().map(|owner| owner.passed).sum(),
            );
            let each: Vec<f64> = owners.iter().map(|owner| rate(owner.passed)).collect();
            let low = each.iter().cloned().fold(f64::MAX, f64::min);
            let high = each.iter().cloned().fold(0.0, f64::max);
            println!(
                "{name} {:.1}-{:.1} s allowance {:.0} depth {} owners {}: passed {:.0} MB/s, {:.3} of the allowance; \
                 sent {:.0}; over {:.2} in a hundred of sent; an owner passed {low:.0} to {high:.0}",
                from as f64 / 1e6,
                until as f64 / 1e6,
                host.allowance as f64 / 1e6,
                host.depth,
                owners.len(),
                rate(passed),
                passed as f64 / seconds / host.allowance as f64,
                rate(sent),
                100.0 * (sent - passed) as f64 / sent.max(1) as f64,
            );
            for (index, owner) in owners.iter().enumerate() {
                let shaped = |rate: u64| match rate {
                    u64::MAX => "none".to_owned(),
                    0 => "none".to_owned(),
                    rate => format!("{:.0}", rate as f64 / 1e6),
                };
                println!(
                    "  owner {index}: passed {:.0} sent {:.0} over {:.2} cuts {} rate {} to {}",
                    rate(owner.passed),
                    rate(owner.sent),
                    100.0 * owner.over as f64 / owner.sent.max(1) as f64,
                    owner.cuts,
                    shaped(owner.rate_low),
                    shaped(owner.rate_high),
                );
            }
            at += 1;
        }
    }
}

fn steady(count: u64, demand: u64) -> Vec<Owner> {
    (0..count)
        .map(|index| {
            Owner::new(vec![Span {
                from_us: index * 2_500,
                until_us: END,
                demand,
            }])
        })
        .collect()
}

fn host(allowance: u64, depth_us: u64) -> Host {
    let depth = allowance / 1_000_000 * depth_us;
    Host {
        allowance,
        depth,
        tokens: depth as f64,
    }
}

const START: [(u64, u64); 5] = [
    (0, 100),
    (100, 1_000),
    (1_000, 5_000),
    (5_000, 20_000),
    (20_000, 60_000),
];
const WHOLE: u64 = 37_500_000_000;
const HALF: u64 = 18_750_000_000;

fn envelope() {
    let budgets = [
        ("i9g.24xlarge", 14, 96, 768u64 << 30, HALF),
        ("i9g.48xlarge", 23, 192, 1_536u64 << 30, WHOLE),
    ];
    for (name, enis, cores, memory_bytes, network_bytes_per_s) in budgets {
        let budget = HostBudget {
            enis,
            cores,
            memory_bytes,
            ebs_iops: 0,
            ebs_bytes_per_s: 0,
            network_pps: u64::MAX,
            network_bytes_per_s,
        };
        let per_owner = OwnerDemand {
            cores: 1,
            memory_bytes: 2_415_919_104 + 763_363_120,
            ebs_iops: 0,
            ebs_bytes_per_s: 0,
            network_pps: 12_000_000_000 / FRAME,
        };
        let drives = enis.min(if cores == 96 { 4 } else { 8 });
        for charged in [0, 4_687_500_000, 9_097_000_000, 12_000_000_000] {
            let config = Supported {
                owners: drives,
                shaping_floor_bytes_per_s: charged,
                per_owner,
            };
            match check(&config, &budget) {
                Ok(arithmetic) => println!("envelope {name} charged {charged}: {arithmetic}"),
                Err(over) => println!("envelope {name} charged {charged}: refused, {over:?}"),
            }
        }
        let most = (1..=1_000u64)
            .take_while(|owners| {
                let config = Supported {
                    owners: *owners,
                    shaping_floor_bytes_per_s: 0,
                    per_owner,
                };
                check(&config, &budget).is_ok()
            })
            .count() as u64;
        let config = Supported {
            owners: most + 1,
            shaping_floor_bytes_per_s: 0,
            per_owner,
        };
        println!(
            "envelope {name}: the most owners the check admits at the floor is {most}; one more: {:?}",
            check(&config, &budget).err()
        );
    }
}

/// Runs where `OUTSIDE_SHAPER` is set, to `all` or to scenario names with commas between them.
#[test]
fn outside_probe_prints_owners_shapers_under_one_allowance() {
    let Some(named) = std::env::var_os("OUTSIDE_SHAPER") else {
        return;
    };
    let named = named.to_string_lossy().into_owned();
    let which: Vec<&str> = named.split(',').filter(|name| *name != "all").collect();
    let wanted = |name: &str| which.is_empty() || which.contains(&name);
    println!(
        "shaper floor {} ceiling {} step {} burst {} control {} us; frame {FRAME}; tick {TICK_US} us",
        Shaper::FLOOR,
        Shaper::CEILING,
        Shaper::STEP,
        Shaper::BURST,
        Shaper::CONTROL_US
    );
    if wanted("envelope") {
        envelope();
    }
    let twelve = 12_000_000_000;
    let steadies: [(&str, u64, u64, u64, u64); 9] = [
        ("48x-8-at-12", WHOLE, 1_000, 8, twelve),
        ("24x-4-at-12", HALF, 1_000, 4, twelve),
        ("48x-8-at-9.1", WHOLE, 1_000, 8, 9_097_000_000),
        ("48x-8-at-4", WHOLE, 1_000, 8, 4_000_000_000),
        ("48x-8-at-12-depth-100us", WHOLE, 100, 8, twelve),
        ("48x-8-at-12-depth-10ms", WHOLE, 10_000, 8, twelve),
        ("one-card-8-at-12", HALF, 1_000, 8, twelve),
        ("48x-2-at-12", WHOLE, 1_000, 2, twelve),
        ("48x-14-at-12", WHOLE, 1_000, 14, twelve),
    ];
    for (name, allowance, depth_us, count, demand) in steadies {
        if wanted(name) {
            run(
                name,
                &mut host(allowance, depth_us),
                &mut steady(count, demand),
                &START,
            );
        }
    }
    if wanted("late") {
        let mut owners = steady(8, twelve);
        owners[7].spans[0].from_us = 30_000 * MS;
        let windows = [
            (20_000, 30_000),
            (30_000, 30_100),
            (30_100, 31_000),
            (31_000, 35_000),
            (35_000, 45_000),
            (45_000, 60_000),
        ];
        run(
            "late-48x-8-at-12",
            &mut host(WHOLE, 1_000),
            &mut owners,
            &windows,
        );
    }
    if wanted("return") {
        let mut owners = steady(8, twelve);
        let span = |from: u64, until: u64, demand| Span {
            from_us: from * MS,
            until_us: until * MS,
            demand,
        };
        owners[0].spans = vec![
            span(0, 20_000, twelve),
            span(20_000, 50_000, 100_000_000),
            span(50_000, 200_000, twelve),
        ];
        let windows = [
            (10_000, 20_000),
            (40_000, 50_000),
            (50_000, 50_100),
            (50_100, 51_000),
            (51_000, 55_000),
            (55_000, 65_000),
            (65_000, 90_000),
        ];
        run(
            "return-48x-8-at-12",
            &mut host(WHOLE, 1_000),
            &mut owners,
            &windows,
        );
    }
    if wanted("return-zero") {
        let mut owners = steady(8, twelve);
        let span = |from: u64, until: u64, demand| Span {
            from_us: from * MS,
            until_us: until * MS,
            demand,
        };
        owners[0].spans = vec![
            span(0, 20_000, twelve),
            span(20_000, 50_000, 0),
            span(50_000, 200_000, twelve),
        ];
        let windows = [
            (40_000, 50_000),
            (50_000, 50_100),
            (50_100, 51_000),
            (51_000, 55_000),
            (55_000, 65_000),
            (65_000, 90_000),
        ];
        run(
            "return-zero-48x-8-at-12",
            &mut host(WHOLE, 1_000),
            &mut owners,
            &windows,
        );
    }
}
