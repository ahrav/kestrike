use super::faults::{Action, Episode, Faults, Trigger};
use super::waves::{Act, Takes, Walk};
use super::*;
use crate::failover::zone_loop::deploy::Predecessor;

#[derive(Debug, Clone)]
struct Case {
    root: u64,
    member: usize,
    dies: u64,
    back: Option<u64>,
    how: Action,
    stays: bool,
    lost: Vec<u64>,
    down: u64,
    takes: Takes,
    behind: Vec<u64>,
    acts: Vec<(u64, Act)>,
    wide: bool,
    until: u64,
}

impl Case {
    fn key(&self) -> String {
        format!(
            "root={} H{} {:?}@{} back={:?} lost={:?} behind={:?} down={} {:?} acts={:?}{}",
            self.root,
            1001 + self.member,
            self.how,
            self.dies,
            self.back,
            self.lost,
            self.behind,
            self.down,
            self.takes,
            self.acts,
            if self.wide { " wide" } else { "" }
        )
    }
}

struct Ran {
    report: Report,
    walk: Walk,
}

fn ran(case: &Case) -> Result<Ran, String> {
    let config = match case.wide {
        true => Config::wave_wide(case.root),
        false => Config::wave(case.root),
    };
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.map_err(|refusal| format!("{refusal:?}"))?;
    let mut script = vec![Episode {
        trigger: Trigger::AtTime(case.dies),
        scope: vec![case.member],
        action: case.how.clone(),
        heal: case.back,
    }];
    if let Ok(also) = std::env::var("WALK_ALSO") {
        let (member, at) = also.split_once('@').expect("member@round");
        script.push(Episode {
            trigger: Trigger::AtTime(at.parse().expect("a round")),
            scope: vec![member.parse().expect("a member")],
            action: Action::Crash,
            heal: None,
        });
    }
    if case.dies < u64::MAX && !case.stays {
        fleet.faults = Faults::new(script, fleet.topology.members.len());
    }
    fleet.alarms.scripted = true;
    if crate::failover::zone_loop::config::in_seconds() {
        fleet.grace_us = Some(60 * ROUND_US);
        fleet.horizon = 40_000;
    }
    let reread = std::env::var("WALK_REREAD").ok();
    fleet.reread = reread.map(|rounds| rounds.parse().expect("a count of rounds"));
    fleet.waves.lost = case.lost.clone();
    let mut walk = Walk::new(case.takes, Predecessor::Unread, case.down);
    walk.rel = case.acts.clone();
    walk.behind = case.behind.clone();
    walk.gone = case.stays.then_some((case.member, case.dies));
    walk.until = case.until;
    fleet.waves.walk = Some(walk);
    let _guards = guards(&config);
    let mut held = None;
    let report = fleet.play_script_with(draws, |fleet, live, slots| {
        let ran = fleet.run_hosts(live, slots);
        held = fleet.waves.walk.take();
        ran
    });
    let walk = held.ok_or("no walk")?;
    match report {
        Ok(report) => Ok(Ran { report, walk }),
        Err(stopped) => {
            let last = walk.shown.last().cloned().unwrap_or_default();
            let text = format!("{stopped:?}");
            let cut: String = text.chars().take(200).collect();
            Err(format!("{cut} | gaps {:?} | last {last}", walk.gaps))
        }
    }
}

fn alarms(report: &Report, start: u64) -> Vec<(u64, String)> {
    let quiet = ["owner-stalled"];
    static SHIPPED: std::sync::LazyLock<serde_json::Value> = std::sync::LazyLock::new(|| {
        let mut held = crate::failover::report::alarm_tests::catalog();
        if crate::failover::zone_loop::config::in_seconds() {
            let rows = held["rows"].as_array_mut().expect("the rows");
            for row in rows {
                if let Some(us) = row["window"]["us"].as_u64() {
                    row["window"]["us"] = (us / 10_000).into();
                }
            }
        }
        if let Ok(row) = std::env::var("WALK_ROW") {
            let rows = held["rows"].as_array_mut().expect("the rows");
            rows.push(serde_json::from_str(&row).expect("a row"));
        }
        held
    });
    let (inputs, _) = super::alarms::inputs(&report.alarm_log);
    let mut fired: Vec<(u64, String)> = super::alarms::fired(&SHIPPED, &inputs)
        .into_iter()
        .filter(|fired| !quiet.contains(&fired.row.as_str()))
        .map(|fired| ((fired.at_us / ROUND_US).saturating_sub(start), fired.row))
        .collect();
    fired.sort();
    fired.dedup();
    fired
}

fn line(case: &Case) -> String {
    let held = match ran(case) {
        Ok(ran) => ran,
        Err(why) => return format!("{}\tSTOPPED\t{why}", case.key()),
    };
    let (report, walk) = (&held.report, &held.walk);
    let log = &report.waves;
    let longest = (walk.gaps.iter())
        .filter(|gap| gap.1 + 1 >= case.dies)
        .map(|&(shard, from, to)| {
            (
                to.unwrap_or(case.until).saturating_sub(from),
                shard,
                from,
                to,
            )
        })
        .max();
    let states: Vec<String> = (log.states.iter())
        .filter(|(_, zone, ..)| *zone == 1)
        .map(|(round, _, state, reason)| {
            format!("{round}:{state:?}/{}", reason.as_deref().unwrap_or("-"))
        })
        .collect();
    let failed: Vec<String> = (report.verdicts.named().into_iter())
        .filter(|(_, verdict)| matches!(verdict, Verdict::Fail(..)))
        .map(|(name, verdict)| format!("{name}:{verdict:?}").chars().take(160).collect())
        .collect();
    let end = states.last().cloned().unwrap_or_default();
    let blocked: Vec<u32> = (report.shards.iter())
        .filter(|shard| !shard.blockers.is_empty())
        .map(|shard| shard.placement.shard.get())
        .collect();
    let restarted: Vec<(u64, u64, u32)> = (log.restarted.iter())
        .filter(|(zone, ..)| *zone == 1)
        .map(|&(_, host, shard, round)| (round, host, shard))
        .collect();
    let steps: Vec<String> = (report.recon.outcomes.iter())
        .filter(|row| row.advanced() && row.round + 10 >= case.dies)
        .filter(|row| {
            use crate::failover::zone_loop::plan::Step;
            let ends = matches!(
                row.step,
                Step::End { .. } | Step::Detach { .. } | Step::ReleaseAttach { .. }
            );
            ends && row.step.shard().get() <= 6
        })
        .map(|row| format!("{}:{:?}", row.round, row.step))
        .collect();
    let taken: Vec<(u64, u64, u32, Option<&str>)> = (report.hosts.takeovers.iter())
        .map(|row| (row.round, row.host, row.shard, row.refused.as_deref()))
        .collect();
    [
        case.key(),
        format!("{longest:?}"),
        format!("doubles={}", walk.doubles.len()),
        format!("end={end}"),
        format!("beside={:?}", walk.beside),
        format!("gaps={:?}", walk.gaps),
        format!("moves={:?}", walk.moves.iter().skip(6).collect::<Vec<_>>()),
        format!("counts={:?}", walk.counts),
        format!("states={states:?}"),
        format!("restarted={restarted:?}"),
        format!("alarms={:?}", alarms(report, walk.start)),
        format!("blocked={blocked:?}"),
        format!("failed={failed:?}"),
        format!("steps={steps:?}"),
        format!("died={:?}", walk.died),
        format!("first={:?}", walk.first),
        format!("lost={:?}", report.recon.restarts),
        format!("taken={taken:?}"),
    ]
    .join("\t")
}

fn sweep(name: &str, cases: Vec<Case>) {
    let path = std::env::var("WALK_OUT").expect("WALK_OUT");
    let mut text = String::new();
    for case in &cases {
        let ran = std::panic::catch_unwind(|| line(case));
        text += &ran.unwrap_or_else(|_| format!("{}\tPANICKED", case.key()));
        text.push('\n');
    }
    std::fs::write(format!("{path}/{name}.tsv"), text).expect("the table");
    println!("{name}: {} runs", cases.len());
}

fn rounds(text: &str) -> Option<u64> {
    (text != "-").then(|| text.parse().expect("a round"))
}

fn list(text: &str) -> Vec<&str> {
    text.split(',').filter(|part| *part != "-").collect()
}

/// Each line encodes one case: `root member how dies back lost behind down takes acts until wide`. `-` means none.
fn cases(text: &str) -> Vec<Case> {
    let act = |text: &str| {
        let (at, act) = text.split_once(':').expect("round:act");
        let act = match act {
            "resume" => Act::Resume,
            "start" => Act::Start,
            "start0" => Act::StartAt(0),
            "start1" => Act::StartAt(1),
            "rollback" => Act::Rollback,
            "abandon" => Act::Abandon,
            other => panic!("{other}"),
        };
        (at.parse().expect("a round"), act)
    };
    (text.lines().filter(|line| !line.trim().is_empty()))
        .map(|line| {
            let field: Vec<&str> = line.split_whitespace().collect();
            let [
                root,
                member,
                how,
                dies,
                back,
                lost,
                behind,
                down,
                takes,
                acts,
                until,
                wide,
            ] = field[..]
            else {
                panic!("{line}");
            };
            Case {
                root: root.parse().expect("a root"),
                member: member.parse().expect("a member"),
                how: match how {
                    "crash" | "gone" => Action::Crash,
                    "pause" => Action::Pause,
                    "cut" => Action::Partition,
                    other => panic!("{other}"),
                },
                stays: how == "gone",
                dies: rounds(dies).unwrap_or(u64::MAX),
                back: rounds(back),
                lost: list(lost).into_iter().filter_map(rounds).collect(),
                behind: list(behind).into_iter().filter_map(rounds).collect(),
                down: down.parse().expect("rounds"),
                takes: match takes {
                    "record" => Takes::Record,
                    "log" => Takes::Log,
                    "unopened" => Takes::Unopened,
                    other => panic!("{other}"),
                },
                acts: list(acts).into_iter().map(act).collect(),
                until: until.parse().expect("a round"),
                wide: wide == "wide",
            }
        })
        .collect()
}

#[test]
fn walk_host_table() {
    let spec = std::env::var("WALK_SPEC").expect("WALK_SPEC");
    let cases = cases(&std::fs::read_to_string(&spec).expect("the cases"));
    if std::env::var("WALK_SHOW").is_err() {
        let name = std::path::Path::new(&spec).file_stem();
        return sweep(&name.expect("a name").to_string_lossy(), cases);
    }
    for case in &cases {
        println!("=== {}", case.key());
        if let Ok(held) = ran(case) {
            held.walk.shown.iter().for_each(|line| println!("{line}"));
            if let Ok(shard) = std::env::var("WALK_SHARD") {
                let shard = shard.parse().expect("a shard");
                (entries(&held, shard).iter()).for_each(|line| println!("{line}"));
            }
        }
        line(case).split('\t').for_each(|part| println!("  {part}"));
    }
}

/// `entries` lists changes to `shard`'s recovery fields by reporting host.
fn entries(held: &Ran, shard: u32) -> Vec<String> {
    let start = held.walk.start;
    let (inputs, _) = super::alarms::inputs(&held.report.alarm_log);
    let mut last = std::collections::BTreeMap::new();
    let mut shown = Vec::new();
    for input in inputs {
        let crate::failover::report::alarm_tests::Input::Record {
            at_us,
            source: "report",
            view,
        } = input
        else {
            continue;
        };
        let host = view["writer"]["host"].as_u64().expect("a writer");
        let entries = view["entries"].as_array().expect("the entries");
        let of = |entry: &&serde_json::Value| entry["shard"].as_u64() == Some(u64::from(shard));
        let read = entries.iter().find(of).map(|entry| {
            let recovery = &entry["recovery"];
            format!(
                "health {} phase {} role {} named {} serving {} kind {} outcome {} check {} next {}",
                view["health"],
                entry["phase"],
                entry["role"],
                entry["named"],
                entry["serving"],
                recovery["kind"],
                recovery["outcome"],
                recovery["check"],
                recovery["next"]
            )
        });
        let read = read.unwrap_or_else(|| format!("health {} no entry", view["health"]));
        if last.get(&host) != Some(&read) {
            let round = (at_us / ROUND_US).saturating_sub(start);
            shown.push(format!("{round:>5}  host {host} on shard {shard}: {read}"));
            last.insert(host, read);
        }
    }
    shown
}

fn lost_with_the_loop(down: u64, behind: u64, until: u64) -> Ran {
    let case = Case {
        root: 1,
        member: 0,
        dies: 60,
        back: None,
        how: Action::Crash,
        stays: false,
        lost: Vec::new(),
        down,
        takes: Takes::Log,
        behind: vec![behind],
        acts: Vec::new(),
        wide: false,
        until,
    };
    ran(&case).expect("a run inside the limits")
}

fn taken_at(held: &Ran) -> Vec<(u32, u64)> {
    let mut taken: Vec<(u32, u64)> = (held.walk.moves.iter())
        .filter(|(_, shard, owner)| *shard <= 3 && *owner != 1001)
        .map(|&(round, shard, _)| (shard, round))
        .collect();
    taken.sort_unstable();
    taken
}

#[test]
fn a_lost_host_s_shards_are_taken_over_while_no_loop_runs() {
    const AWAY: u64 = 1_000;
    let held = lost_with_the_loop(AWAY, 0, 1_500);
    let back = held.walk.died.expect("the loss") + AWAY;
    let taken = taken_at(&held);
    assert_eq!(taken.len(), 3, "{taken:?}");
    let late: Vec<_> = taken.iter().filter(|(_, round)| *round >= back).collect();
    assert!(
        late.is_empty(),
        "the loop came back at {back}, and these shards had no owner that ran until then: {late:?}"
    );
}

#[test]
fn one_restart_of_the_loop_delays_a_takeover_by_the_fence_and_the_restart_at_the_most() {
    let whole = taken_at(&lost_with_the_loop(6, 100_000, 760));
    assert_eq!(whole.len(), 3, "{whole:?}");
    for behind in (0..=60).step_by(2) {
        let taken = taken_at(&lost_with_the_loop(6, behind, 900));
        assert_eq!(
            taken.len(),
            3,
            "lost {behind} rounds behind the host: {taken:?}"
        );
        for (late, prompt) in taken.iter().zip(&whole) {
            let delay = late.1.saturating_sub(prompt.1);
            assert!(
                delay <= 46 + 6 + 2,
                "lost {behind} rounds behind: {late:?} {prompt:?}"
            );
        }
    }
}

#[test]
fn a_takeover_the_table_reads_as_stopped_does_not_complete_by_itself() {
    let held = lost_with_the_loop(6, 0, 900);
    let fresh = (held.walk.shown.iter())
        .find(|line| line.contains("s1 Protected None Fresh"))
        .expect("a document that prints the lost shard");
    let at = |line: &str| -> u64 {
        let round = line.split_whitespace().next().expect("a round");
        round.parse().expect("a round")
    };
    let read = at(fresh);
    let stated = entries(&held, 1);
    let standby = (stated.iter())
        .rfind(|line| line.contains("host 1004") && at(line) <= read)
        .expect("the standby's entry");
    assert!(
        standby.contains("kind \"takeover\" outcome \"refused\""),
        "{standby}"
    );
    let rows = alarms(&held.report, held.walk.start);
    assert!(
        !rows.iter().any(|(_, row)| row.starts_with("fence-")),
        "{rows:?}"
    );
    let later: Vec<_> = (taken_at(&held).into_iter())
        .filter(|(shard, round)| *shard == 1 && *round > read)
        .collect();
    assert!(
        later.is_empty(),
        "read as stopped at {read} from `{standby}`, and taken over at {later:?}"
    );
}

fn standby_lost_behind_an_admission(takes: Takes) -> Ran {
    let case = Case {
        root: 1,
        member: 3,
        dies: 250,
        back: None,
        how: Action::Crash,
        stays: false,
        lost: vec![250],
        behind: Vec::new(),
        down: 6,
        takes,
        acts: vec![(34, Act::Resume), (74, Act::StartAt(0))],
        wide: false,
        until: 1_600,
    };
    ran(&case).expect("a run inside the limits")
}

fn unprotected_at_the_end(held: &Ran) -> Vec<&str> {
    let last = (held.walk.shown.iter())
        .rfind(|line| line.contains(" rows ["))
        .expect("a document");
    last.split(['[', ','])
        .filter(|row| row.contains("Enrolling"))
        .collect()
}

#[test]
fn a_gate_from_the_log_alone_leaves_every_shard_a_standby_once_the_first_color_is_started_again() {
    let held = standby_lost_behind_an_admission(Takes::Log);
    let unprotected = unprotected_at_the_end(&held);
    assert!(
        unprotected.is_empty(),
        "at the run's end these shards name no standby: {unprotected:?}"
    );
}

#[test]
fn a_gate_that_took_the_record_leaves_every_shard_a_standby() {
    let held = standby_lost_behind_an_admission(Takes::Record);
    assert_eq!(unprotected_at_the_end(&held), Vec::<&str>::new());
}
