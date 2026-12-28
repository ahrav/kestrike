use super::waves::{Act, Takes, Walk};
use super::*;
use crate::failover::zone_loop::deploy::Predecessor;
use std::collections::BTreeMap;

struct Played {
    report: Report,
    shown: Vec<String>,
}

fn played(lost: &[u64], walk: Walk) -> Played {
    let config = Config::wave(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.waves.lost = lost.to_vec();
    fleet.waves.walk = Some(walk);
    let _guards = guards(&config);
    let mut shown = Vec::new();
    let report = fleet.play_script_with(draws, |fleet, live, slots| {
        let ran = fleet.run_hosts(live, slots);
        shown = fleet
            .waves
            .walk
            .take()
            .map_or(Vec::new(), |walk| walk.shown);
        ran
    });
    let report = report.expect("a run inside the limits");
    Played { report, shown }
}

fn print(name: &str, played: &Played) {
    let log = &played.report.waves;
    println!("=== {name}");
    for line in &played.shown {
        println!("{line}");
    }
    let zone_1 = |zone: u16| zone == 1;
    let admitted: Vec<_> = (log.admitted.iter())
        .filter(|(_, zone, ..)| zone_1(*zone))
        .map(|&(round, _, host, shard)| (round, host, shard))
        .collect();
    let restarted: Vec<_> = (log.restarted.iter())
        .filter(|(zone, ..)| zone_1(*zone))
        .map(|&(_, host, shard, round)| (round, host, shard))
        .collect();
    let handed: Vec<_> = (log.handed.iter())
        .filter(|handed| handed.host < 2_000)
        .map(|handed| (handed.round, handed.host, handed.shard, handed.taken))
        .collect();
    println!("admitted {admitted:?}");
    println!("requests handed (round, host, shard, taken) {handed:?}");
    println!("restarted in place {restarted:?}");
    let loads: Vec<_> = (played.report.shards.iter())
        .map(|shard| (shard.placement.shard.get(), shard.recoveries.len()))
        .collect();
    println!(
        "recoveries by shard {loads:?} takeovers {} loop restarts {} credit {:?}",
        played.report.takeovers,
        played.report.recon.restarts,
        played.report.credit()
    );
}

fn walk(takes: Takes, predecessor: Predecessor, down: u64, acts: &[(u64, Act)]) -> Walk {
    let mut walk = Walk::new(takes, predecessor, down);
    walk.acts = acts.to_vec();
    walk
}

#[test]
fn walk_whole() {
    let mut whole = walk(Takes::Record, Predecessor::Read, 6, &[]);
    whole.until = 420;
    print("no loss", &played(&[], whole));
}

#[test]
fn walk_log_alone_unread() {
    for lost in [22, 24, 30, 60, 80] {
        let acts = [(lost + 40, Act::Resume), (lost + 80, Act::Start)];
        let run = walk(Takes::Log, Predecessor::Unread, 6, &acts);
        print(
            &format!("the loop lost at {lost}, the log alone, unread, a Resume and a Start"),
            &played(&[lost], run),
        );
    }
}

#[test]
fn walk_log_alone_unread_with_no_start() {
    for lost in [22, 24, 30, 60, 80] {
        let acts = [
            (lost + 40, Act::Resume),
            (lost + 700, Act::Resume),
            (lost + 720, Act::Start),
            (lost + 740, Act::Rollback),
        ];
        let run = walk(Takes::Log, Predecessor::Unread, 6, &acts);
        print(
            &format!(
                "the loop lost at {lost}, the log alone, unread, a Resume and no Start for 700 rounds"
            ),
            &played(&[lost], run),
        );
    }
}

#[test]
fn walk_log_alone_read() {
    for lost in [22, 24, 30, 60, 80] {
        let run = walk(Takes::Log, Predecessor::Read, 6, &[]);
        print(
            &format!("the loop lost at {lost}, the log alone, read, no act"),
            &played(&[lost], run),
        );
    }
}

#[test]
fn walk_record_an_hour_later() {
    for lost in [22, 24, 30, 60, 80] {
        let run = walk(
            Takes::Record,
            Predecessor::Read,
            700,
            &[
                (lost + 760, Act::Start),
                (lost + 800, Act::Resume),
                (lost + 820, Act::Start),
            ],
        );
        print(
            &format!("the loop lost at {lost}, the record, read, down 700 rounds"),
            &played(&[lost], run),
        );
    }
}

#[test]
fn walk_unopened() {
    for lost in [22, 24, 30, 60, 80] {
        let run = walk(Takes::Unopened, Predecessor::Read, 6, &[]);
        print(
            &format!("the loop lost at {lost}, no phase opened behind it"),
            &played(&[lost], run),
        );
    }
}

fn summary(played: &Played, lost: &[u64]) -> String {
    let log = &played.report.waves;
    let last = (log.states.iter().rev()).find(|(_, zone, ..)| *zone == 1);
    let last = last.map(|(round, _, state, reason)| format!("{state:?} {reason:?} since {round}"));
    let decided: Vec<&str> = (played.shown.iter())
        .filter_map(|line| line.split("the tick decides ").nth(1))
        .filter_map(|line| line.split(", admits").next())
        .filter(|line| *line != "[]")
        .collect();
    let restarted: Vec<u32> = (log.restarted.iter())
        .filter(|(zone, ..)| *zone == 1)
        .map(|&(_, _, shard, _)| shard)
        .collect();
    let handed: Vec<(u64, u32)> = (log.handed.iter())
        .filter(|handed| handed.host < 2_000)
        .map(|handed| (handed.round, handed.shard))
        .collect();
    let loads: Vec<usize> = played
        .report
        .shards
        .iter()
        .map(|shard| shard.recoveries.len())
        .collect();
    format!(
        "lost {lost:?}: ends {} | decided {decided:?} | restarted {restarted:?} | handed {handed:?} | recoveries {loads:?} | together {} loads {} | takeovers {}",
        last.unwrap_or_default(),
        log.together.len(),
        log.loads.len(),
        played.report.takeovers
    )
}

#[test]
fn walk_a_second_replacement_and_a_prompt_start() {
    let acts = [(62, Act::Resume), (740, Act::Resume), (780, Act::Start)];
    let mut run = walk(Takes::Log, Predecessor::Unread, 6, &acts);
    run.until = 1_500;
    print(
        "lost at 22 and again at 700, the log alone, unread",
        &played(&[22, 700], run),
    );
}

fn alarmed(played: &Played) {
    let quiet = ["owner-stalled", "producer-missing", "shard-silent"];
    let catalog = crate::failover::report::alarm_tests::catalog();
    let (inputs, refused) = super::alarms::inputs(&played.report.alarm_log);
    let fired = super::alarms::fired(&catalog, &inputs);
    println!("records refused {refused}; rows that fired:");
    for fired in fired
        .into_iter()
        .filter(|fired| !quiet.contains(&fired.row.as_str()))
    {
        println!("    {fired:?}");
    }
}

#[test]
fn walk_later_color() {
    for lost in [250, 312] {
        let mut run = walk(
            Takes::Log,
            Predecessor::Unread,
            6,
            &[
                (lost + 40, Act::Resume),
                (lost + 80, Act::Start),
                (lost + 120, Act::StartAt(0)),
                (lost + 400, Act::StartAt(1)),
            ],
        );
        run.until = 1_200;
        print(
            &format!(
                "lost at {lost} in the second color, the log alone, unread; Start of the second color, then of the first"
            ),
            &played(&[lost], run),
        );
    }
}

#[test]
fn walk_stuck_then_abandoned() {
    let mut run = walk(
        Takes::Log,
        Predecessor::Unread,
        6,
        &[
            (62, Act::Resume),
            (700, Act::Rollback),
            (720, Act::Abandon),
            (740, Act::Rollback),
        ],
    );
    run.until = 1_500;
    let run = played(&[22], run);
    print(
        "lost at 22, stuck, an Abandon and a Rollback of another release",
        &run,
    );
    alarmed(&run);
}

#[test]
fn walk_alarms_of_an_unopened_phase() {
    for (lost, name) in [
        (vec![22], "lost at 22"),
        (vec![22, 700], "lost at 22 and, halted, at 700"),
    ] {
        for takes in [Takes::Unopened, Takes::Log] {
            let mut run = walk(takes, Predecessor::Unread, 6, &[]);
            run.until = 1_500;
            let run = played(&lost, run);
            print(&format!("{name}, {takes:?}"), &run);
            alarmed(&run);
        }
    }
}

#[test]
fn walk_an_abandon_ahead_of_the_loss() {
    for abandoned in [24, 30, 40, 50, 56] {
        for behind in [2, 4, 10] {
            let lost = abandoned + behind;
            let acts = [
                (abandoned, Act::Abandon),
                (lost + 30, Act::Resume),
                (lost + 34, Act::Rollback),
            ];
            let mut run = walk(Takes::Log, Predecessor::Unread, 6, &acts);
            run.until = 1_200;
            let run = played(&[lost], run);
            println!("abandoned at {abandoned}: {}", summary(&run, &[lost]));
        }
    }
}

fn played_sealing(lost: &[u64], walk: Walk, sealing: u16) -> Played {
    let config = Config::wave(1);
    let mut draws = Draws::record(config.root);
    let mut fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a recorded topology");
    fleet.sealing = Some(sealing);
    fleet.alarms.scripted = true;
    fleet.waves.lost = lost.to_vec();
    fleet.waves.walk = Some(walk);
    let _guards = guards(&config);
    let mut shown = Vec::new();
    let report = fleet.play_script_with(draws, |fleet, live, slots| {
        let ran = fleet.run_hosts(live, slots);
        shown = fleet
            .waves
            .walk
            .take()
            .map_or(Vec::new(), |walk| walk.shown);
        ran
    });
    Played {
        report: report.expect("a run inside the limits"),
        shown,
    }
}

#[test]
fn walk_the_reconciler_rolled_back_to_a_build_that_cannot_read_the_target() {
    let unread = crate::failover::report::READS.1 + 1;
    for lost in [22, 24, 98] {
        for takes in [Takes::Record, Takes::Log] {
            let acts = [
                (lost + 40, Act::Resume),
                (lost + 80, Act::Start),
                (lost + 700, Act::Resume),
                (lost + 720, Act::Rollback),
            ];
            let mut run = walk(takes, Predecessor::Unread, 6, &acts);
            run.until = 1_400;
            run.fits = true;
            let run = played_sealing(&[lost], run, unread);
            print(
                &format!(
                    "lost at {lost}, the successor cannot read the target's reports, {takes:?}"
                ),
                &run,
            );
            alarmed(&run);
        }
    }
}

#[test]
fn walk_a_halt_then_an_unopened_phase() {
    for lost in [22, 24] {
        let mut run = walk(Takes::Log, Predecessor::Unread, 6, &[]);
        run.later = Some(Takes::Unopened);
        run.until = 1_500;
        let run = played(&[lost, 700], run);
        print(
            &format!("lost at {lost}, halted; lost again at 700 and no phase opened"),
            &run,
        );
        alarmed(&run);
    }
}

#[test]
fn walk_the_zone_hold_set_over_a_replacement() {
    for (takes, clear) in [
        (Takes::Record, 400),
        (Takes::Log, 400),
        (Takes::Record, 900),
        (Takes::Log, 900),
    ] {
        for predecessor in [Predecessor::Read, Predecessor::Unread] {
            let mut acts = vec![(clear + 40, Act::Start)];
            if predecessor == Predecessor::Unread {
                acts.insert(0, (140, Act::Resume));
            }
            let config = Config::wave(1);
            let mut draws = Draws::record(config.root);
            let mut fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a topology");
            fleet.zone_hold = Some((21, Some(clear)));
            fleet.alarms.scripted = true;
            fleet.waves.lost = vec![100];
            let mut run = walk(takes, predecessor, 6, &acts);
            run.until = clear + 800;
            fleet.waves.walk = Some(run);
            let _guards = guards(&config);
            let mut shown = Vec::new();
            let report = fleet.play_script_with(draws, |fleet, live, slots| {
                let ran = fleet.run_hosts(live, slots);
                shown = fleet
                    .waves
                    .walk
                    .take()
                    .map_or(Vec::new(), |walk| walk.shown);
                ran
            });
            let run = Played {
                report: report.expect("a run inside the limits"),
                shown,
            };
            print(
                &format!(
                    "the hold from 21 to {clear}, the loop lost at 100, {takes:?}, {predecessor:?}"
                ),
                &run,
            );
            alarmed(&run);
        }
    }
}

fn every_tick(
    name: &str,
    config: impl Fn() -> Config,
    takes: Takes,
    down: u64,
    acts: &[(u64, Act)],
) {
    let mut ends: BTreeMap<String, Vec<u64>> = BTreeMap::new();
    let (mut twice, mut beside, mut taken, mut runs) = (Vec::new(), Vec::new(), 0, 0);
    let mut unserved = Vec::new();
    let (mut most, mut served) = (0, true);
    for lost in (20..=390).step_by(2) {
        let acts: Vec<(u64, Act)> = acts
            .iter()
            .map(|&(behind, act)| (lost + down + behind, act))
            .collect();
        let mut run = walk(takes, Predecessor::Unread, down, &acts);
        run.until = lost + down + 1_500;
        let config = config();
        let mut draws = Draws::record(config.root);
        let mut fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a topology");
        fleet.waves.lost = vec![lost];
        fleet.waves.walk = Some(run);
        let _guards = guards(&config);
        let report =
            fleet.play_script_with(draws, |fleet, live, slots| fleet.run_hosts(live, slots));
        let report = report.expect("a run inside the limits");
        runs += 1;
        let log = &report.waves;
        let last = (log.states.iter().rev()).find(|(_, zone, ..)| *zone == 1);
        let last = last
            .map(|(_, _, state, reason)| format!("{state:?} {reason:?}"))
            .unwrap_or_default();
        ends.entry(last).or_default().push(lost);
        let mut restarted: Vec<u32> = (log.restarted.iter())
            .filter(|(zone, ..)| *zone == 1)
            .map(|&(_, _, shard, _)| shard)
            .collect();
        restarted.sort_unstable();
        if restarted.windows(2).any(|pair| pair[0] == pair[1]) {
            twice.push(lost);
        }
        if !log.together.is_empty() || !log.loads.is_empty() {
            beside.push(lost);
        }
        taken += report.takeovers;
        let open: Vec<(u64, u64, u64)> = (log.admitted.iter())
            .filter(|(_, zone, ..)| *zone == 1)
            .map(|&(from, _, host, shard)| {
                let mut ends = log.restarted.iter();
                let end = ends.find(|&&(z, h, s, at)| (z, h, s) == (1, host, shard) && at > from);
                (from, end.map_or(u64::MAX, |&(.., at)| at), host)
            })
            .collect();
        for &(at, ..) in &open {
            let hosts: std::collections::BTreeSet<u64> = (open.iter())
                .filter(|&&(from, end, _)| from <= at && at < end)
                .map(|&(.., host)| host)
                .collect();
            most = most.max(hosts.len());
        }
        served &= report.shards.iter().all(|shard| shard.blockers.is_empty());
        if report.shards.iter().any(|shard| !shard.blockers.is_empty()) {
            unserved.push(lost);
        }
    }
    println!(
        "=== {name}: {runs} losses, one a tick; a shard restarted twice at {twice:?}; hosts or loads beside each other at {beside:?}; takeovers {taken}; a shard with a blocker at the end at {unserved:?}"
    );
    println!(
        "    most hosts with an admitted restart not yet done, at any admission: {most}; every shard settled with no blocker: {served}"
    );
    for (end, at) in ends {
        println!(
            "    ends {end}: {} losses{}",
            at.len(),
            if at.len() < 12 {
                format!(" at {at:?}")
            } else {
                String::new()
            }
        );
    }
}

#[test]
fn every_log_prompt() {
    every_tick(
        "log alone, back in 6 rounds, Resume +34, Start +74",
        || Config::wave(1),
        Takes::Log,
        6,
        &[(34, Act::Resume), (74, Act::Start)],
    );
}

#[test]
fn every_log_late() {
    every_tick(
        "log alone, back in 6 rounds, Resume +694, Start +734",
        || Config::wave(1),
        Takes::Log,
        6,
        &[(694, Act::Resume), (734, Act::Start)],
    );
}

#[test]
fn every_log_hour() {
    every_tick(
        "log alone, back in 700 rounds, Resume +34, Start +74",
        || Config::wave(1),
        Takes::Log,
        700,
        &[(34, Act::Resume), (74, Act::Start)],
    );
}

#[test]
fn every_record_late() {
    every_tick(
        "record, back in 6 rounds, Resume +694, Start +734",
        || Config::wave(1),
        Takes::Record,
        6,
        &[(694, Act::Resume), (734, Act::Start)],
    );
}

#[test]
fn every_wide_log_prompt() {
    every_tick(
        "two hosts at once, log alone, back in 6 rounds, Resume +34, Start +74",
        || Config::wave_wide(1),
        Takes::Log,
        6,
        &[(34, Act::Resume), (74, Act::Start)],
    );
}

#[test]
fn every_wide_record_prompt() {
    every_tick(
        "two hosts at once, record, back in 6 rounds, Resume +34, Start +74",
        || Config::wave_wide(1),
        Takes::Record,
        6,
        &[(34, Act::Resume), (74, Act::Start)],
    );
}

#[test]
fn every_log_prompt_root_2() {
    every_tick(
        "root 2, log alone, back in 6 rounds, Resume +34, Start +74",
        || Config::wave(2),
        Takes::Log,
        6,
        &[(34, Act::Resume), (74, Act::Start)],
    );
}
