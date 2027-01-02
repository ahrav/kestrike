//! Detector tests over hand-built format-1 snapshots.

use serde_json::{Value, json};

use super::*;

fn snapshot(value: Value) -> Snapshot {
    let mut base = json!({
        "format": 1, "observed_ms": 10_000_000, "state": "/state", "config": null, "probes": 0,
        "held_probes": [],
        "jobs": [], "findings": [], "failure_groups": [],
        "space": {"free_bytes": 1u64 << 40, "free_inodes": 1_000_000},
    });
    for (key, field) in value.as_object().unwrap() {
        base[key] = field.clone();
    }
    serde_json::from_value(base).unwrap()
}

fn space_facts(free_bytes: u64) -> Value {
    json!({"free_bytes": free_bytes, "free_inodes": 1_000_000})
}

fn job(id: &str, profile: &str, run: u64, class: &str, cause: Option<&str>) -> Value {
    json!({
        "id": id, "profile": profile, "campaign": "c", "run": run, "build": "b1", "variant": "v1",
        "state": "settled",
        "result": {"attempt": 1, "class": class},
        "attempts": [{
            "number": 1, "attempt": format!("{id}-0001"), "intent_ms": 1_000, "finished_ms": 6_000,
            "finished": {"class": class, "binding": "matching",
                         "kernel": {"cpu_usage_usec": 1_000, "cpu_throttled_usec": 0}},
            "sim": {"terminal": "complete", "cause": cause},
        }],
    })
}

fn detectors(signals: &[Signal]) -> Vec<&'static str> {
    signals.iter().map(|signal| signal.detector).collect()
}

/// `row` with a seed of its run's own where `seeded`, and else as it stands.
fn with_seed(seeded: bool, mut row: Value) -> Value {
    if seeded {
        row["seed"] = json!(70 + row["run"].as_u64().unwrap());
    }
    row
}

fn of<'a>(signals: &'a [Signal], detector: &str) -> Vec<&'a Signal> {
    signals
        .iter()
        .filter(|signal| signal.detector == detector)
        .collect()
}

fn group(identity: Option<&str>) -> Value {
    json!({
        "kind": "violation", "identity": identity, "cause": "violation, violating Progress",
        "findings": ["a-0001", "b-0001"], "profiles": ["get"], "runs": [0, 2], "unresolved": 2,
    })
}

#[test]
fn an_unresolved_failure_group_is_new_when_the_newest_earlier_sample_lacks_its_identity() {
    let shown = snapshot(json!({"failure_groups": [group(Some("02aa"))]}));
    let earlier = Sample {
        observed_ms: 1,
        ..Sample::default()
    };
    let signals = detect(&shown, std::slice::from_ref(&earlier));
    assert_eq!(signals[0].severity, Severity::Critical);
    assert_eq!(signals[0].domain, Domain::Service);
    assert!(
        signals[0]
            .title
            .starts_with("NEW violation, violating Progress in get")
    );
    assert_eq!(signals[0].subjects, vec!["a-0001", "b-0001"]);

    let recorded = Sample::of(&shown);
    assert_eq!(
        *recorded.identities,
        BTreeSet::from(["9:violation=02aa".to_owned()])
    );
    assert_eq!(recorded.free_bytes, Some(1 << 40));
    let seen = Sample {
        observed_ms: 2,
        ..recorded.clone()
    };
    assert!(
        !detect(&shown, std::slice::from_ref(&seen))[0]
            .title
            .starts_with("NEW")
    );
    assert!(
        detect(
            &shown,
            &[
                seen,
                Sample {
                    observed_ms: 3,
                    ..earlier
                }
            ]
        )[0]
        .title
        .starts_with("NEW")
    );
    let other = snapshot(json!({"failure_groups": [group(Some("03bb"))]}));
    assert!(
        detect(
            &other,
            &[Sample {
                observed_ms: 2,
                ..recorded
            }]
        )[0]
        .title
        .starts_with("NEW")
    );
    assert!(
        detect(&shown, &[])
            .iter()
            .all(|signal| !signal.title.starts_with("NEW"))
    );

    let unnamed = snapshot(json!({"failure_groups": [group(None)]}));
    assert_eq!(
        *Sample::of(&unnamed).identities,
        BTreeSet::from(["9:violation#a-0001".to_owned()])
    );
}

/// A rule fails on one build, its findings are resolved, and hours later it
/// fails on the build of the fix; a second rule keeps one of two findings open,
/// its first or its second, and its group is listed ahead of the other one or
/// behind it. Rejects a sample that keeps the key of a group with nothing
/// unresolved, one that leaves out such groups at the head of the list alone,
/// one that asks the first finding of a group, and the word on the other group.
#[test]
fn a_rule_that_fails_again_behind_resolved_findings_reads_new() {
    let with = |identity: &str, findings: &[&str], unresolved: u64| {
        let mut row = group(Some(identity));
        row["findings"] = json!(findings);
        row["unresolved"] = json!(unresolved);
        row
    };
    let open = with("03bb", &["d-0001", "e-0001"], 1);
    let fixed = with("02aa", &["a-0001", "b-0001"], 0);
    let again = with("02aa", &["a-0001", "b-0001", "c-0001"], 1);
    for left in ["d-0001", "e-0001"] {
        let seen = |observed_ms: u64, open_ids: &[&str], groups: [&Value; 2]| {
            let findings = ["a-0001", "b-0001", "c-0001", "d-0001", "e-0001"].map(|id| {
                json!({"id": id, "resolved": !open_ids.contains(&id), "triage": null,
                       "verified": {"kind": "violation",
                                    "admission": {"job": {"experiment": {"profile": "get"}}}}})
            });
            snapshot(json!({"observed_ms": observed_ms, "findings": findings,
                            "failure_groups": groups}))
        };
        for (before, after) in [
            ([&fixed, &open], [&again, &open]),
            ([&open, &fixed], [&open, &again]),
        ] {
            let earlier = Sample::of(&seen(1, &[left], before));
            assert_eq!(
                *earlier.identities,
                BTreeSet::from(["9:violation=03bb".to_owned()]),
                "{left}"
            );
            let shown = seen(10_000_000, &["c-0001", left], after);
            let signals: Vec<_> = detect(&shown, std::slice::from_ref(&earlier))
                .into_iter()
                .map(|signal| (signal.title, signal.subjects.join(" ")))
                .collect();
            assert_eq!(
                signals,
                [
                    (
                        "NEW violation, violating Progress in get".to_owned(),
                        "a-0001 b-0001 c-0001".to_owned()
                    ),
                    (
                        "violation, violating Progress in get".to_owned(),
                        "d-0001 e-0001".to_owned()
                    )
                ],
                "{left}"
            );
        }
    }
}

#[test]
fn a_crash_group_is_titled_by_its_place_and_keyed_by_its_build_and_place() {
    let line = "the run panicked at src/net/owner.rs:10:9: a pair is held";
    let (one, two) = ("1".repeat(64), "2".repeat(64));
    let panics = |build: &str, findings: Value| {
        json!({"kind": "panic", "identity": null,
               "cause": "infrastructure truncated, stop unavailable",
               "place": "src/net/owner.rs:10:9", "build": build, "reason": line,
               "findings": findings, "profiles": ["get"], "runs": [2, 17], "unresolved": 2})
    };
    let shown = snapshot(json!({"failure_groups": [panics(&one, json!(["b-0001", "c-0001"]))]}));
    let signals = detect(&shown, &[]);
    let groups = of(&signals, "failure-group");
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].title, "panic at src/net/owner.rs:10:9 in get");
    assert!(
        groups[0].detail.starts_with(&format!(
            "2 unresolved of 2 finding(s) at one place of build {one} across runs 2, 17; \
             the first reads `{line}`. Replay with"
        )),
        "{}",
        groups[0].detail
    );
    assert_eq!(
        *Sample::of(&shown).identities,
        BTreeSet::from([format!("5:panic@64:{one}src/net/owner.rs:10:9")])
    );
    let new_subjects = |earlier: &Sample, later: Value| {
        let signals = detect(
            &snapshot(json!({"failure_groups": later})),
            std::slice::from_ref(earlier),
        );
        of(&signals, "failure-group")
            .into_iter()
            .filter(|signal| {
                signal
                    .title
                    .starts_with("NEW panic at src/net/owner.rs:10:9")
            })
            .flat_map(|signal| signal.subjects.clone())
            .collect::<Vec<_>>()
    };
    let earlier = Sample::of(&snapshot(
        json!({"observed_ms": 1, "failure_groups": [panics(&one, json!(["b-0001"]))]}),
    ));
    let both = json!([
        panics(&one, json!(["a-0001", "b-0001"])),
        panics(&two, json!(["d-0001"]))
    ]);
    assert_eq!(
        *Sample::of(&snapshot(json!({"failure_groups": both}))).identities,
        BTreeSet::from([
            format!("5:panic@64:{one}src/net/owner.rs:10:9"),
            format!("5:panic@64:{two}src/net/owner.rs:10:9"),
        ])
    );
    assert_eq!(new_subjects(&earlier, both), ["d-0001"]);
    let by_finding = Sample {
        observed_ms: 1,
        attempts: 0,
        identities: BTreeSet::from(["5:panic#b-0001".to_owned()]).into(),
        free_bytes: None,
    };
    let joined = json!([panics(&one, json!(["b-0001", "c-0001"]))]);
    assert_eq!(
        new_subjects(&by_finding, joined.clone()),
        ["b-0001", "c-0001"]
    );
    let after = Sample::of(&snapshot(
        json!({"observed_ms": 2, "failure_groups": joined}),
    ));
    assert_eq!(new_subjects(&after, joined), Vec::<String>::new());
    let keyed = |build: &str, place: &str| {
        let mut group = panics(build, json!(["a-0001"]));
        group["place"] = json!(place);
        Sample::of(&snapshot(json!({"failure_groups": [group]}))).identities
    };
    assert_ne!(*keyed("ab", "c"), *keyed("a", "bc"));
}

#[test]
fn a_watchdog_group_joined_by_its_build_is_keyed_by_its_build_and_profile() {
    let line = "run outlived the 300s watchdog";
    let one = "1".repeat(64);
    let late = |profile: &str, findings: Value| {
        json!({"kind": "watchdog", "identity": null, "cause": null, "place": null,
               "build": one, "reason": line, "findings": findings,
               "profiles": [profile], "runs": [0, 1, 2], "unresolved": 3})
    };
    let get = late("get", json!(["a-0001", "b-0001", "c-0001"]));
    let shown = snapshot(json!({"failure_groups": [get.clone()]}));
    let signals = detect(&shown, &[]);
    let groups = of(&signals, "failure-group");
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].title, "watchdog in get");
    assert!(
        groups[0].detail.starts_with(&format!(
            "3 unresolved of 3 finding(s) of one profile of build {one} across runs 0, 1, 2; \
             the first reads `{line}`. Replay with"
        )),
        "{}",
        groups[0].detail
    );
    assert_eq!(
        *Sample::of(&shown).identities,
        BTreeSet::from([format!("8:watchdog%64:{one}get")])
    );
    let share = late("share", json!(["d-0001"]));
    let signals = detect(
        &snapshot(json!({"failure_groups": [get, share]})),
        &[Sample {
            observed_ms: 1,
            ..Sample::of(&shown)
        }],
    );
    let titles: BTreeSet<&str> = of(&signals, "failure-group")
        .into_iter()
        .map(|signal| signal.title.as_str())
        .collect();
    assert_eq!(
        titles,
        BTreeSet::from(["watchdog in get", "NEW watchdog in share"])
    );
}

/// Six rows with no failure identity that lack what a join needs. Rejects a
/// shared history key for two of them, and a detail that gives such a group
/// one failure identity.
#[test]
fn a_row_that_lacks_a_join_fact_or_holds_an_overlong_one_is_keyed_by_its_first_finding() {
    let one = "1".repeat(64);
    let row = |kind: &str, finding: &str| {
        json!({"kind": kind, "identity": null, "cause": null, "build": one,
               "reason": "a line", "findings": [finding], "profiles": ["get"],
               "runs": [0], "unresolved": 1})
    };
    let with = |mut row: Value, member: &str, value: Value| {
        row[member] = value;
        row
    };
    let long = "p".repeat(4_000);
    for (kind, lacking) in [
        (
            "watchdog",
            with(row("watchdog", "a-0001"), "profiles", json!([])),
        ),
        ("panic", row("panic", "a-0001")),
        ("panic", with(row("panic", "a-0001"), "place", json!(""))),
        ("panic", with(row("panic", "a-0001"), "place", json!(long))),
        (
            "abort",
            with(row("abort", "a-0001"), "place", json!("src/x.rs:1:1")),
        ),
        (
            "watchdog",
            with(row("watchdog", "a-0001"), "place", json!("src/x.rs:1:1")),
        ),
    ] {
        let mut later = lacking.clone();
        later["findings"] = json!(["b-0001"]);
        let earlier = Sample::of(&snapshot(
            json!({"observed_ms": 1, "failure_groups": [lacking.clone()]}),
        ));
        assert_eq!(
            *earlier.identities,
            BTreeSet::from([format!("{}:{kind}#a-0001", kind.len())]),
            "{lacking}"
        );
        let signals = detect(
            &snapshot(json!({"failure_groups": [lacking, later]})),
            std::slice::from_ref(&earlier),
        );
        let groups = of(&signals, "failure-group");
        let new: Vec<_> = groups
            .iter()
            .filter(|signal| signal.title.starts_with("NEW"))
            .flat_map(|signal| signal.subjects.clone())
            .collect();
        assert_eq!(new, ["b-0001"], "{kind}");
        for signal in groups {
            let named = "finding(s) under the first one's id, with no failure identity, across";
            assert!(signal.detail.contains(named), "{}", signal.detail);
        }
    }
    let identified = snapshot(json!({"failure_groups": [group(Some("02aa"))]}));
    let signals = detect(&identified, &[]);
    let named = "finding(s) with one failure identity across";
    assert!(signals[0].detail.contains(named), "{}", signals[0].detail);

    let many: Vec<Value> = (0..300)
        .map(|n| {
            let place = format!("{}{n:04}.rs:1:1", "d/".repeat(2_000));
            with(row("panic", &format!("{n:04}-0001")), "place", json!(place))
        })
        .collect();
    let sample = Sample::of(&snapshot(json!({"failure_groups": many})));
    assert_eq!(sample.identities.len(), 300);
    let line = serde_json::to_string(&sample).unwrap();
    assert!(
        (line.len() as u64) < crate::history::LINE_BYTES / 8,
        "{} bytes",
        line.len()
    );
}

#[test]
fn a_failure_group_is_new_unless_history_holds_its_kind_identity_or_finding() {
    let unnamed = |finding: &str| {
        json!({"kind": "watchdog", "identity": null, "cause": "watchdog", "findings": [finding],
               "profiles": ["get"], "runs": [0], "unresolved": 1})
    };
    let new_subjects = |earlier: Value, later: Value| {
        let earlier = Sample::of(&snapshot(
            json!({"observed_ms": 1, "failure_groups": earlier}),
        ));
        let signals = detect(
            &snapshot(json!({"failure_groups": later})),
            std::slice::from_ref(&earlier),
        );
        of(&signals, "failure-group")
            .into_iter()
            .filter(|signal| signal.title.starts_with("NEW"))
            .flat_map(|signal| signal.subjects.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        new_subjects(
            json!([unnamed("a-0001")]),
            json!([unnamed("a-0001"), unnamed("b-0001")])
        ),
        ["b-0001"]
    );
    let mut abort = group(Some("02aa"));
    abort["kind"] = json!("abort");
    assert_eq!(
        new_subjects(json!([group(Some("02aa"))]), json!([abort])),
        ["a-0001", "b-0001"]
    );
}

#[test]
fn the_failure_group_detail_quotes_the_state_path_and_names_the_cgroup_root() {
    let shown = snapshot(json!({"state": "/a b/it's", "failure_groups": [group(Some("02aa"))]}));
    let detail = &detect(&shown, &[])[0].detail;
    assert!(
        detail.contains(r"campaign triage --state '/a b/it'\''s' --cgroup-root <dir>"),
        "{detail}"
    );
    assert!(detail.contains("CAMPAIGN_CGROUP_ROOT"), "{detail}");
    assert!(
        detail.contains(r"campaign dispose --state '/a b/it'\''s' --finding"),
        "{detail}"
    );
}

#[test]
fn a_finished_attempt_count_is_recorded_from_rows_with_a_finish_time() {
    let mut running = job("r", "get", 1, "pass", None);
    running["attempts"][0]["finished_ms"] = Value::Null;
    let shown = snapshot(json!({"jobs": [job("f", "get", 0, "pass", None), running]}));
    assert_eq!(Sample::of(&shown).attempts, 1);
}

/// Each run has a seed of its own, and then none has: the signal stays, and its
/// detail then says that the seeds tell nothing.
#[test]
fn a_profile_that_passes_under_one_seed_and_fails_under_another_is_a_service_warning() {
    let untold = ". A run without a seed does not tell whether the seed made the difference.";
    for (seeded, beside) in [(true, ""), (false, untold)] {
        let jobs = [
            job("a", "get", 0, "violation", None),
            job("b", "get", 1, "pass", None),
            job("c", "put", 0, "pass", None),
            job("d", "put", 1, "pass", None),
        ];
        let shown = snapshot(json!({"jobs": jobs.map(|row| with_seed(seeded, row))}));
        let signals = detect(&shown, &[]);
        let signals = of(&signals, "seed-sensitive");
        assert_eq!(signals.len(), 1);
        assert_eq!(signals[0].severity, Severity::Warning);
        assert_eq!(signals[0].domain, Domain::Service);
        let ends = "campaign c, build b1, variant v1: pass in runs 1; violation in runs 0";
        assert_eq!(signals[0].detail, format!("{ends}{beside}"));
        assert_eq!(signals[0].subjects, vec![r#"["c","get","b1","v1"]"#]);
    }
}

/// Each comparison stands with a seed in each row and with none. Rejects one over
/// two campaigns, also of rows that have no seed, and one key for two workloads.
#[test]
fn seed_sensitivity_compares_one_campaign_and_keys_slash_names_apart() {
    for seeded in [true, false] {
        let mut other = job("b", "get", 1, "pass", None);
        other["campaign"] = json!("d");
        let jobs = [job("a", "get", 0, "violation", None), other];
        let jobs = jobs.map(|row| with_seed(seeded, row));
        let shown = snapshot(json!({"jobs": jobs}));
        assert!(!detectors(&detect(&shown, &[])).contains(&"seed-sensitive"));

        let workload = |campaign: &str, profile: &str| {
            let mut failed = job("a", profile, 0, "violation", None);
            let mut passed = job("b", profile, 1, "pass", None);
            failed["campaign"] = json!(campaign);
            passed["campaign"] = json!(campaign);
            let jobs = [failed, passed].map(|row| with_seed(seeded, row));
            let signals = detect(&snapshot(json!({"jobs": jobs})), &[]);
            of(&signals, "seed-sensitive")[0].key()
        };
        assert_ne!(workload("a/b", "c"), workload("a", "b/c"));
    }
}

/// So it is over two builds, with a seed in each row and with none.
#[test]
fn seed_sensitivity_compares_one_build() {
    for seeded in [true, false] {
        let mut old = job("a", "get", 0, "violation", None);
        old["build"] = json!("b1");
        let mut fixed = job("b", "get", 1, "pass", None);
        fixed["build"] = json!("b2");
        let jobs = [old, fixed].map(|row| with_seed(seeded, row));
        let shown = snapshot(json!({"jobs": jobs}));
        assert!(!detectors(&detect(&shown, &[])).contains(&"seed-sensitive"));
    }
}

/// Runs 1, 2 and so on of one workload, each with its seed and its end. The
/// title speaks of a change with the seed only where two outcomes stand under
/// two seeds. A seed that has two outcomes comes ahead of that: the title names
/// it with its runs, also where a third outcome stands under another seed. A row
/// without a seed has none, so it stands for neither; a seed of 0 is one. Rejects
/// run numbers that are taken for seeds, a missing seed that is read as 0 or as
/// one more seed, a title by the seeds of the workload where each seed has one
/// outcome in two runs, one by the seeds where the failure has none, a sentence
/// that names a cause, and another grade for a title of other words.
#[test]
fn two_outcomes_of_one_seed_are_no_change_with_the_seed() {
    let (changes, lacks) = (
        "get changes outcome with the seed",
        "get has 2 outcomes, and a run lacks its seed",
    );
    let repeated = |seed: u64, ends: &str| {
        format!(". Seed {seed}: {ends}. The seed is the same, so it is not what differs.")
    };
    let unknown = ". A run without a seed does not tell whether the seed made the difference.";
    let (service, simulator) = (Severity::Warning, Severity::Info);
    for (runs, severity, title, ends, beside) in [
        (
            vec![(Some(7), "pass"), (Some(8), "violation")],
            service,
            changes,
            "pass in runs 1; violation in runs 2",
            String::new(),
        ),
        (
            vec![(Some(7), "pass"), (Some(7), "pass"), (Some(8), "violation")],
            service,
            changes,
            "pass in runs 1, 2; violation in runs 3",
            String::new(),
        ),
        (
            vec![(Some(7), "pass"), (Some(7), "violation")],
            service,
            "get: seed 7 has 2 outcomes in runs 1, 2",
            "pass in runs 1; violation in runs 2",
            repeated(7, "pass in runs 1; violation in runs 2"),
        ),
        (
            vec![(Some(0), "pass"), (Some(0), "engine-failure")],
            simulator,
            "get: seed 0 has 2 outcomes in runs 1, 2",
            "engine-failure in runs 2; pass in runs 1",
            repeated(0, "engine-failure in runs 2; pass in runs 1"),
        ),
        (
            vec![(Some(7), "oom"), (Some(8), "pass"), (Some(8), "violation")],
            service,
            "get: seed 8 has 2 outcomes in runs 2, 3",
            "oom in runs 1; pass in runs 2; violation in runs 3",
            repeated(8, "pass in runs 2; violation in runs 3"),
        ),
        (
            vec![
                (Some(9), "pass"),
                (Some(7), "violation"),
                (Some(9), "violation"),
                (Some(7), "pass"),
            ],
            service,
            "get: seed 7 has 2 outcomes in runs 2, 4",
            "pass in runs 1, 4; violation in runs 2, 3",
            repeated(7, "pass in runs 4; violation in runs 2")
                + " More than one outcome also under seed(s) 9.",
        ),
        (
            vec![(None, "pass"), (None, "violation")],
            service,
            lacks,
            "pass in runs 1; violation in runs 2",
            unknown.to_owned(),
        ),
        (
            vec![(Some(0), "pass"), (None, "violation")],
            service,
            lacks,
            "pass in runs 1; violation in runs 2",
            unknown.to_owned(),
        ),
        (
            vec![(Some(7), "pass"), (Some(8), "pass"), (None, "violation")],
            service,
            lacks,
            "pass in runs 1, 2; violation in runs 3",
            unknown.to_owned(),
        ),
        (
            vec![(None, "oom"), (Some(7), "pass"), (Some(8), "violation")],
            service,
            changes,
            "oom in runs 1; pass in runs 2; violation in runs 3",
            String::new(),
        ),
        (
            vec![(None, "oom"), (Some(7), "pass"), (Some(7), "violation")],
            service,
            "get: seed 7 has 2 outcomes in runs 2, 3",
            "oom in runs 1; pass in runs 2; violation in runs 3",
            repeated(7, "pass in runs 2; violation in runs 3"),
        ),
    ] {
        let jobs: Vec<Value> = (1..)
            .zip(&runs)
            .map(|(run, (seed, end))| {
                let mut row = job(&format!("j{run}"), "get", run, end, None);
                if let Some(seed) = seed {
                    row["seed"] = json!(seed);
                }
                row
            })
            .collect();
        let signals = detect(&snapshot(json!({"jobs": jobs})), &[]);
        let compared: Vec<_> = of(&signals, "seed-sensitive")
            .into_iter()
            .map(|signal| {
                (
                    signal.severity,
                    signal.title.as_str(),
                    signal.detail.clone(),
                )
            })
            .collect();
        let detail = format!("campaign c, build b1, variant v1: {ends}{beside}");
        assert_eq!(compared, [(severity, title, detail)], "{runs:?}");
    }
}

/// A control that passes in one run and is caught in another keeps its own title
/// where both runs have one seed, and its detail names that seed. Rejects the
/// title of a workload that is none, and a detail that is silent on the seed.
#[test]
fn a_control_with_two_outcomes_of_one_seed_keeps_its_title() {
    let jobs = [(1, "pass"), (2, "violation")].map(|(run, end)| {
        let mut row = control_run(&format!("j{run}"), "cluster-wrong-owner", run, end);
        row["seed"] = json!(7);
        row
    });
    let signals = detect(&snapshot(json!({"jobs": jobs})), &[]);
    let [signal] = of(&signals, "seed-sensitive")[..] else {
        panic!("{signals:?}");
    };
    assert_eq!(
        signal.title,
        "control cluster-wrong-owner passed in one run and failed in another"
    );
    let seed = "Seed 7: pass in runs 1; violation in runs 2. ";
    assert!(signal.detail.contains(seed), "{}", signal.detail);
}

#[test]
fn inconclusive_stops_at_admitted_counts_report_once_per_profile_and_limit() {
    let waiting = json!({
        "id": "w", "profile": "long", "campaign": "c", "run": 2, "state": "waiting",
        "attempts": [{"number": 1, "attempt": "w-0001", "intent_ms": 1_000, "finished_ms": 6_000,
                      "finished": {"class": "inconclusive"},
                      "sim": {"cause": "inconclusive, stop limit turns"}}],
    });
    let shown = snapshot(json!({"jobs": [
        job("a", "long", 0, "inconclusive", Some("inconclusive, stop limit turns")),
        job("b", "long", 1, "inconclusive", Some("inconclusive, stop limit turns")),
        job("c", "recovery", 0, "inconclusive", Some("inconclusive, ledger Bound { cut: 1 }")),
        waiting,
    ]}));
    let signals = detect(&shown, &[]);
    let undersized = of(&signals, "undersized-counts");
    assert_eq!(undersized.len(), 1);
    assert_eq!(
        undersized[0].title,
        "long: inconclusive: limit turns in 3 job(s)"
    );
    assert_eq!(undersized[0].subjects, vec!["a", "b", "w"]);
    assert!(undersized[0].detail.contains("raise `turns` at admit"));
    let outcome = of(&signals, "outcome");
    assert_eq!(outcome.len(), 1);
    assert_eq!(outcome[0].domain, Domain::Simulator);
    assert_eq!(outcome[0].severity, Severity::Info);
}

#[test]
fn an_outcome_is_covered_only_by_a_finding_on_the_attempt_it_reads() {
    let retried = |id: &str, finding_on: u64| {
        let row = |number: u64, class: &str| {
            json!({"number": number, "attempt": format!("{id}-{number:04}"),
                   "intent_ms": 1_000, "finished_ms": 6_000, "finished": {"class": class},
                   "finding": (number == finding_on).then(|| format!("{id}-{finding_on:04}"))})
        };
        json!({"id": id, "profile": "get", "campaign": "c", "run": 0, "state": "settled",
               "result": {"attempt": 2, "class": "oom"},
               "attempts": [row(1, "watchdog"), row(2, "oom")]})
    };
    let mut stray = retried("stray", 2);
    stray["attempts"][1]["finding"] = json!("stray-0001");
    let shown = snapshot(json!({"jobs": [retried("early", 1), retried("late", 2), stray]}));
    let signals = detect(&shown, &[]);
    let outcome = of(&signals, "outcome");
    assert_eq!(outcome.len(), 1);
    assert_eq!(outcome[0].title, "oom in 2 job(s)");
    assert_eq!(outcome[0].subjects, vec!["early", "stray"]);
}

#[test]
fn an_attempt_running_past_the_wall_limit_is_critical_and_one_at_the_limit_is_not() {
    let limit = 1_800_000 + STUCK_GRACE_MS;
    let running = |id: &str, intent_ms: u64| {
        json!({"id": id, "profile": "long", "campaign": "c", "run": 0, "state": "running",
               "attempts": [{"number": 1, "attempt": format!("{id}-0001"), "intent_ms": intent_ms}]})
    };
    let mut late = running("late", 10_000_000 - limit - 100_000);
    late["attempts"][0]["started_ms"] = json!(10_000_000 - limit);
    let mut drained = running("drained", 1_000);
    drained["attempts"][0]["finished_ms"] = json!(2_000);
    drained["attempts"]
        .as_array_mut()
        .unwrap()
        .push(json!({"held": "attempt record unreadable"}));
    let shown = snapshot(json!({
        "config": {"verified": {"config": {"wall": 1800}}},
        "jobs": [running("old", 10_000_000 - limit - 1), running("young", 10_000_000 - limit),
                 late, drained],
    }));
    let signals = detect(&shown, &[]);
    let stuck = of(&signals, "stuck-attempt");
    assert_eq!(stuck.len(), 1);
    assert_eq!(stuck[0].subjects, vec!["old-0001"]);
    assert!(
        stuck[0].detail.contains("wall limit is 1800 s"),
        "{}",
        stuck[0].detail
    );
}

/// A finish is dated by the clock of the campaign host, so one written ahead
/// of a step back lies after the observation. Rejects an idle time of 0 for
/// such a finish, a rule that passes over each finish of an attempt that
/// ended while the snapshot was read, and another bound than ten minutes on
/// either side.
#[test]
fn a_queue_with_nothing_running_warns_once_ten_minutes_pass_without_a_finish() {
    let queued = json!({"id": "q", "profile": "get", "campaign": "c", "run": 0, "state": "queued"});
    let finished_at = |ms: u64| {
        let mut finished = job("f", "get", 0, "pass", None);
        finished["attempts"][0]["finished_ms"] = json!(ms);
        finished
    };
    let detail = |finishes: &[u64]| {
        let mut jobs = vec![queued.clone()];
        jobs.extend(finishes.iter().map(|ms| finished_at(*ms)));
        let signals = detect(&snapshot(json!({"jobs": jobs})), &[]);
        of(&signals, "idle-queue")
            .first()
            .map(|signal| signal.detail.clone())
    };
    let (now, hour) = (10_000_000, 3_600_000);
    assert_eq!(detail(&[now - 599_999]), None);
    let window = "check that a dispatch window is running.";
    let quiet = Some(format!("no attempt finished in 10m00s; {window}"));
    assert_eq!(detail(&[now - 600_000]), quiet);
    assert_eq!(detail(&[now - 600_000, now + 5 * hour]), quiet);
    assert_eq!(
        detail(&[now + 5 * hour]),
        Some(format!("no finish is dated before this snapshot; {window}"))
    );
    assert_eq!(detail(&[now - 600_000, now + 600_000]), None);
    assert_eq!(detail(&[now - 600_000, now + 600_001]), quiet);
}

#[test]
fn a_queue_with_no_controller_warns_at_once_and_a_running_controller_waits_the_idle_time() {
    let queued = json!({"id": "q", "profile": "get", "campaign": "c", "run": 0, "state": "queued"});
    let finished_at = |ms: u64| {
        let mut finished = job("f", "get", 0, "pass", None);
        finished["attempts"][0]["finished_ms"] = json!(ms);
        finished
    };
    let recent = finished_at(10_000_000 - IDLE_MS + 1);
    let expired = finished_at(10_000_000 - IDLE_MS);
    let live = json!({"id": "r", "profile": "get", "campaign": "c", "run": 0, "state": "running",
                      "attempts": [{"number": 1, "attempt": "r-0001", "intent_ms": 1_000,
                                    "started_ms": 2_000}]});
    let idle = |jobs: Value, lock: Option<Value>| {
        let mut fields = json!({"jobs": jobs});
        if let Some(lock) = lock {
            fields["lock"] = lock;
        }
        let shown = snapshot(fields);
        of(&detect(&shown, &[]), "idle-queue")
            .first()
            .map(|signal| (signal.title.clone(), signal.detail.clone()))
    };
    let none = json!({"holders": []});
    let report = json!({"holders": [{"command": "report", "mode": "shared", "pid": 7}]});
    let dispatch = json!({"holders": [{"command": "dispatch", "mode": "exclusive", "pid": 9}]});
    let unknowns = [
        json!({"unknown": "/proc/locks is absent"}),
        json!({"holders": [], "unknown": "/proc/locks is absent"}),
        json!({"holders": [{"mode": "new"}]}),
    ];
    let warned = "1 unsettled job(s) and no visible controller runs";
    let delayed = "1 job(s) wait and nothing runs";

    let (title, detail) = idle(json!([queued, recent]), Some(none.clone())).unwrap();
    assert_eq!(title, warned);
    assert!(detail.starts_with("No visible process holds"), "{detail}");
    let (title, detail) = idle(json!([queued, recent]), Some(report)).unwrap();
    assert_eq!(title, warned);
    assert!(detail.starts_with("Only report snapshots hold"), "{detail}");

    let shown = snapshot(json!({"jobs": [queued, live]}));
    assert_eq!(
        shown.jobs[1].state,
        JobState::Running,
        "the producer's running row"
    );
    let (title, _) = idle(json!([queued, live]), Some(none.clone())).unwrap();
    assert_eq!(
        title, "2 unsettled job(s) and no visible controller runs",
        "a known missing controller outranks a running row"
    );
    for lock in unknowns
        .iter()
        .cloned()
        .map(Some)
        .chain([Some(dispatch.clone()), None])
    {
        assert_eq!(
            idle(json!([queued, live, expired]), lock.clone()),
            None,
            "a running row past the idle time with {lock:?}"
        );
    }

    for lock in unknowns
        .iter()
        .cloned()
        .map(Some)
        .chain([Some(dispatch.clone()), None])
    {
        assert_eq!(
            idle(json!([queued, recent]), lock.clone()),
            None,
            "{lock:?}"
        );
        let (title, detail) = idle(json!([queued, expired]), lock.clone()).unwrap();
        assert_eq!(title, delayed, "{lock:?}");
        let advice = if lock.as_ref() == Some(&dispatch) {
            "a controller holds the state directory"
        } else {
            "check that a dispatch window is running"
        };
        assert!(detail.contains(advice), "{lock:?}: {detail}");
    }
    let settling = json!({"id": "s", "profile": "get", "campaign": "c", "run": 0, "state": "settling",
                          "pin": {"attempt": 1, "class": "pass", "exit": 0, "signal": null,
                                  "watchdog": false}});
    let (title, _) = idle(json!([settling, recent]), Some(none.clone())).unwrap();
    assert_eq!(title, warned, "a settling job waits for the controller");
    let (title, _) = idle(json!([settling, expired]), Some(dispatch)).unwrap();
    assert_eq!(title, delayed, "a settling job under an idle controller");
    let (title, _) = idle(json!([live]), Some(none.clone())).unwrap();
    assert_eq!(title, warned, "a running job whose controller is gone");
    assert_eq!(idle(json!([recent]), Some(none)), None, "no queued job");
}

#[test]
fn free_space_projects_a_fill_time_from_the_sample_an_hour_back() {
    let projected = |free: u64, history: &[Sample]| {
        let shown = snapshot(json!({"observed_ms": 7_200_000, "space": space_facts(free)}));
        detect(&shown, history)
            .into_iter()
            .find(|signal| signal.detector == "space")
    };
    let hour_ago = |free: u64| Sample {
        observed_ms: 3_600_000,
        free_bytes: Some(free),
        ..Sample::default()
    };
    let space_signal = projected(100 << 30, &[hour_ago(110 << 30)]).unwrap();
    assert_eq!(space_signal.title, "state filesystem fills in about 10h00m");
    let at_horizon = projected(24 << 30, &[hour_ago(25 << 30)]).unwrap();
    assert_eq!(at_horizon.title, "state filesystem fills in about 1d00h");
    let past_horizon = (24 << 30) + (1 << 20);
    assert!(projected(past_horizon, &[hour_ago(past_horizon + (1 << 30))]).is_none());
    let stepped = Sample {
        observed_ms: 7_300_000,
        ..hour_ago(25 << 30)
    };
    assert!(projected(24 << 30, &[hour_ago(25 << 30), stepped]).is_none());
}

/// A script gives one `--history` for saved snapshots of two state
/// directories on two disks: `/a` with 110 GiB free, and an hour later `/b`
/// with 100 GiB. 10 GiB less in an hour makes 10 hours for 100. Rejects a
/// forecast that calls the difference of two disks space used, and does not
/// say what it compares.
#[test]
fn the_fill_forecast_says_that_its_history_names_no_disk() {
    let earlier = snapshot(json!({
        "observed_ms": 3_600_000, "state": "/a", "space": space_facts(110 << 30),
    }));
    let shown = snapshot(json!({
        "observed_ms": 7_200_000, "state": "/b", "space": space_facts(100 << 30),
    }));
    let signals = detect(&shown, &[Sample::of(&earlier), Sample::of(&shown)]);
    let forecast = of(&signals, "space");
    assert_eq!(forecast.len(), 1, "{signals:?}");
    assert_eq!(forecast[0].title, "state filesystem fills in about 10h00m");
    assert_eq!(
        forecast[0].detail,
        "100.0 GiB free, 10.0 GiB less than in the sample of 1h00m before. This holds if both \
         were read on one disk and its use goes on at that rate; the history names no disk."
    );
}

#[test]
fn space_under_the_floor_or_no_free_inodes_is_critical() {
    let low = snapshot(json!({"space": space_facts(LOW_SPACE - 1)}));
    let signals = detect(&low, &[]);
    assert_eq!(signals[0].severity, Severity::Critical);
    assert_eq!(signals[0].detector, "space");
    assert!(
        signals[0].detail.contains("under 5.0 GiB"),
        "{}",
        signals[0].detail
    );
    let floor = snapshot(json!({"space": space_facts(LOW_SPACE)}));
    assert!(!detectors(&detect(&floor, &[])).contains(&"space"));
    let inodes = snapshot(json!({"space": {"free_bytes": 1u64 << 40, "free_inodes": 0}}));
    let signals = detect(&inodes, &[]);
    assert_eq!(signals[0].title, "no free inodes on the state filesystem");
    assert_eq!(signals[0].severity, Severity::Critical);
}

#[test]
fn a_snapshot_without_space_facts_raises_no_space_signal_and_names_the_gap() {
    let mut shown = snapshot(json!({}));
    shown.space = None;
    let signals = detect(&shown, &[]);
    assert!(!detectors(&signals).contains(&"space"));
    assert_eq!(of(&signals, "held-record")[0].subjects, vec!["space"]);
}

#[test]
fn healthy_verified_records_raise_no_held_record_or_triage_signal() {
    let shown = snapshot(json!({
        "config": {"verified": {"config": {"wall": 1800}}},
        "jobs": [job("ok", "get", 0, "pass", None)],
        "findings": [{"id": "ok-0001", "resolved": false,
                      "verified": {"kind": "violation",
                                   "admission": {"job": {"experiment": {"profile": "get"}}}},
                      "triage": {"latest": {"state": "complete", "status": "reproduced"},
                                 "stalled": false, "limit_hit": null}}],
    }));
    let signals = detect(&shown, &[]);
    assert!(!detectors(&signals).contains(&"held-record"));
    assert!(!detectors(&signals).contains(&"triage"));
}

#[test]
fn a_finding_kind_this_monitor_does_not_know_is_held_rather_than_a_failure_group() {
    let verified = |kind: Value| json!({"kind": kind, "admission": {"job": {"experiment": {"profile": "get"}}}});
    let mut unknown = group(Some("02aa"));
    unknown["kind"] = json!("reshaped");
    unknown["findings"] = json!(["a-0001"]);
    let mut truncated = group(Some("02bb"));
    truncated["kind"] = json!("truncated");
    truncated["findings"] = json!(["t-0001"]);
    let mut no_kind = verified(Value::Null);
    no_kind.as_object_mut().unwrap().remove("kind");
    let shown = snapshot(json!({
        "findings": [
            {"id": "a-0001", "verified": verified("reshaped".into())},
            {"id": "t-0001", "verified": verified("truncated".into())},
            {"id": "n-0001", "verified": no_kind},
        ],
        "failure_groups": [unknown, truncated],
    }));
    let signals = detect(&shown, &[]);
    let groups = of(&signals, "failure-group");
    assert_eq!(groups.len(), 1, "{groups:?}");
    assert_eq!(groups[0].subjects, vec!["t-0001"]);
    assert_eq!(groups[0].domain, Domain::Campaign);
    let held = of(&signals, "held-record");
    assert_eq!(held.len(), 1, "{held:?}");
    assert_eq!(held[0].subjects, vec!["a-0001", "n-0001"]);
    assert!(
        held[0]
            .detail
            .contains("a-0001 (verified record lacks a known finding kind)"),
        "{}",
        held[0].detail
    );
}

#[test]
fn a_failure_group_without_a_known_kind_is_a_held_record_for_its_findings() {
    let shown = snapshot(json!({
        "findings": [{"id": "a-0001", "triage": null,
                      "verified": {"kind": "violation",
                                   "admission": {"job": {"experiment": {"profile": "get"}}}}}],
        "failure_groups": [
            {"identity": "02aa", "findings": ["a-0001"], "profiles": ["get"], "runs": [0],
             "unresolved": 1},
            {"kind": "reshaped", "identity": "02bb", "findings": ["a-0001"], "unresolved": 0},
        ],
    }));
    let signals = detect(&shown, &[]);
    assert!(
        !detectors(&signals).contains(&"failure-group"),
        "{signals:?}"
    );
    let held = of(&signals, "held-record");
    assert_eq!(held.len(), 1, "{held:?}");
    assert_eq!(held[0].subjects, vec!["a-0001"]);
    assert!(
        held[0]
            .detail
            .contains("a-0001 (failure group lacks a known kind)"),
        "{}",
        held[0].detail
    );
}

#[test]
fn verified_rows_missing_the_facts_detectors_read_are_held() {
    let mut zero = job("z", "get", 0, "pass", None);
    zero["attempts"][0]["number"] = json!(0);
    let shown = snapshot(json!({
        "config": {"verified": {"config": {}}},
        "jobs": [zero, {"id": "r", "profile": "get", "campaign": "c", "run": 0, "state": "running"},
                 {"id": "p", "profile": "get", "campaign": "c", "run": 0, "state": "settled",
                  "result": {"class": "pass"}}],
        "findings": [{"id": "v-0001", "verified": {}, "triage": null}],
    }));
    let signals = detect(&shown, &[]);
    let held = of(&signals, "held-record");
    assert_eq!(
        held[0].subjects,
        vec!["config.json", "jobs/z", "jobs/r", "jobs/p", "v-0001"]
    );
    assert!(
        held[0]
            .detail
            .contains("v-0001 (verified record lacks its profile)")
    );
}

#[test]
fn a_running_row_whose_attempt_finished_leaves_the_idle_queue_warning() {
    let queued = json!({"id": "q", "profile": "get", "campaign": "c", "run": 0, "state": "queued"});
    let mut stale = job("s", "get", 0, "pass", None);
    stale["state"] = json!("running");
    stale["result"] = Value::Null;
    let shown = snapshot(json!({"jobs": [queued, stale]}));
    assert!(detectors(&detect(&shown, &[])).contains(&"idle-queue"));
}

#[test]
fn a_recorder_cap_stop_advises_raising_records_bytes_and_turns() {
    let shown = snapshot(json!({"jobs": [
        job("a", "long", 0, "inconclusive", Some("infrastructure cap, stop unavailable")),
    ]}));
    let signals = detect(&shown, &[]);
    let undersized = of(&signals, "undersized-counts");
    assert_eq!(
        undersized[0].title,
        "long: inconclusive: recorder cap in 1 job(s)"
    );
    assert!(
        undersized[0]
            .detail
            .contains("raise `records` and `bytes` together with `turns` at admit")
    );
}

#[test]
fn simulator_faults_and_campaign_outcomes_are_critical() {
    let shown = snapshot(json!({"jobs": [
        job("e", "get", 0, "engine-failure", None),
        job("r", "get", 1, "rejected", None),
    ]}));
    let signals = detect(&shown, &[]);
    let outcome = of(&signals, "outcome");
    assert_eq!(outcome.len(), 2);
    assert!(
        outcome
            .iter()
            .all(|signal| signal.severity == Severity::Critical)
    );
}

/// A calibration settles two planted controls `unsuccessful` and passes, and
/// a run of the profile it calibrates then fails under the rule of one.
/// Rejects a warning that counts a planted failure, a rule whose words are not
/// the supervisor's, and a silence over every control, a host fault among them.
#[test]
fn the_declared_failures_of_a_calibration_raise_no_service_warning() {
    let failed = |id: &str, profile: &str, class: &str, campaign: &str, rule: &str| {
        let mut row = job(id, profile, 1, "unsuccessful", None);
        row["class"] = json!(class);
        row["campaign"] = json!(campaign);
        row["purpose"] = json!(campaign);
        row["attempts"][0]["sim"]["unsuccessful"] = json!(rule);
        row
    };
    let declared = |rule: &'static str| {
        let supervisor =
            include_str!("../../campaign-supervisor/src/campaign/calibration/controls.rs");
        assert!(supervisor.contains(&format!("= \"{rule}\";")), "{rule}");
        &rule[..rule.len().min(41)]
    };
    let leak = declared("a healed owner kept the resources of finished work");
    let version = declared("a key's version counter reached its end");
    let planted = [
        failed("k", "cluster-late-leak", "control", "calibration", leak),
        failed(
            "v",
            "cluster-version-end",
            "control",
            "calibration",
            version,
        ),
    ];
    let real = failed("f", "cluster-long", "live", "campaign", leak);
    let shown = |jobs: &[Value]| detect(&snapshot(json!({"jobs": jobs})), &[]);

    let [leaked, ended] = &planted;
    let signals = shown(&[leaked.clone(), ended.clone(), real]);
    let outcome: Vec<_> = of(&signals, "outcome")
        .into_iter()
        .map(|signal| (signal.title.as_str(), signal.subjects.clone()))
        .collect();
    assert_eq!(
        outcome,
        [(
            "unsuccessful: a healed owner kept the resources of fini in 1 job(s)",
            vec!["f".to_owned()]
        )]
    );
    assert_eq!(shown(&planted), []);

    for campaign in ["c", "calibration"] {
        let mut starved = job("o", "cluster-late-leak", 1, "oom", None);
        starved["class"] = json!("control");
        starved["campaign"] = json!(campaign);
        let signals = shown(&[starved]);
        assert_eq!(detectors(&signals), ["outcome"], "{campaign}");
        assert_eq!(signals[0].title, "oom in 1 job(s)");
    }
}

/// A job bears the name of a planted control and ends under the same rule. It is
/// that control where its class is `control` and its campaign `calibration`; its
/// class can be `live`, null or missing, and its campaign another one. Rejects
/// silence by the name and the rule alone, by the class or by the campaign
/// without the other, and for a row of a calibration that gives no class.
#[test]
fn a_job_named_like_a_planted_control_keeps_its_service_warning() {
    for (profile, rule) in [
        (
            "cluster-late-leak",
            "a healed owner kept the resources of fini",
        ),
        (
            "cluster-version-end",
            "a key's version counter reached its end",
        ),
    ] {
        for (campaign, class, silent) in [
            ("c", Some(json!("live")), false),
            ("c", Some(Value::Null), false),
            ("c", None, false),
            ("c", Some(json!("control")), false),
            ("calibration", Some(json!("live")), false),
            ("calibration", Some(Value::Null), false),
            ("calibration", None, false),
            ("calibration", Some(json!("control")), true),
        ] {
            let mut failed = job("v", profile, 1, "unsuccessful", None);
            failed["campaign"] = json!(campaign);
            if let Some(class) = &class {
                failed["class"] = class.clone();
            }
            failed["attempts"][0]["sim"]["unsuccessful"] = json!(rule);
            let signals: Vec<_> = detect(&snapshot(json!({"jobs": [failed]})), &[])
                .into_iter()
                .map(|signal| (signal.severity, signal.domain, signal.title))
                .collect();
            let warning = (
                Severity::Warning,
                Domain::Service,
                format!("unsuccessful: {rule} in 1 job(s)"),
            );
            let wanted: Vec<_> = (!silent).then_some(warning).into_iter().collect();
            assert_eq!(signals, wanted, "{profile} in {campaign}, class {class:?}");
        }
    }
}

/// A control that ends `unsuccessful` and not under its own rule did not do
/// what it is there for: its plant met no check or took no effect, its summary
/// names no rule or the rule of another control, or it has to end in a
/// violation. It stands in a calibration, where its own rule is silent, and in
/// another campaign. Rejects silence for each `unsuccessful` control, for each
/// but the runs that caught nothing, for either rule under any control, and for
/// any rule under either of the two names: with each, such a run ends a `check`
/// at 0.
#[test]
fn a_control_that_ends_under_another_rule_than_its_own_keeps_its_service_warning() {
    let leak = Some("a healed owner kept the resources of fini");
    let version = Some("a key's version counter reached its end");
    for (profile, rule) in [
        (
            "cluster-version-end",
            Some("the control's plant met no check"),
        ),
        (
            "cluster-version-end",
            Some("the control's plant took no effect"),
        ),
        ("cluster-version-end", Some("the control met no check")),
        ("cluster-version-end", leak),
        ("cluster-version-end", None),
        ("cluster-late-leak", version),
        ("cluster-late-leak", None),
        ("cluster-wrong-owner", version),
    ] {
        for campaign in ["c", "calibration"] {
            let mut missed = job("v", profile, 1, "unsuccessful", None);
            missed["class"] = json!("control");
            missed["campaign"] = json!(campaign);
            missed["attempts"][0]["sim"]["unsuccessful"] = json!(rule);
            let signals: Vec<_> = detect(&snapshot(json!({"jobs": [missed]})), &[])
                .into_iter()
                .map(|signal| (signal.severity, signal.domain, signal.title))
                .collect();
            let named = rule.map(|rule| format!(": {rule}")).unwrap_or_default();
            let title = format!("unsuccessful{named} in 1 job(s)");
            assert_eq!(
                signals,
                [(Severity::Warning, Domain::Service, title)],
                "{profile} in {campaign}"
            );
        }
    }
}

/// A row bears the class, the campaign, the name and the rule of a planted
/// control. It is that control where it says nothing else: its `purpose`, which
/// a row of an older producer lacks, can be another one or none that a producer
/// writes, and the attempt that its result names can have finished with another
/// class than the result has. Rejects silence for each such row, a warning for a
/// sound one, a row that no longer parses, and two ends of a control that is none
/// read as what a control has to do.
#[test]
fn a_planted_control_that_its_own_row_contradicts_keeps_its_service_warning() {
    let (leak, version) = (
        "a healed owner kept the resources of fini",
        "a key's version counter reached its end",
    );
    for (profile, rule) in [
        ("cluster-late-leak", leak),
        ("cluster-version-end", version),
    ] {
        for (purpose, finished, silent) in [
            (None, "unsuccessful", true),
            (Some(json!("calibration")), "unsuccessful", true),
            (Some(json!("campaign")), "unsuccessful", false),
            (Some(Value::Null), "unsuccessful", false),
            (Some(json!(7)), "unsuccessful", false),
            (None, "violation", false),
            (Some(json!("calibration")), "pass", false),
        ] {
            let mut ended = control_run("v", profile, 1, "unsuccessful");
            ended["attempts"][0]["sim"]["unsuccessful"] = json!(rule);
            ended["attempts"][0]["finished"]["class"] = json!(finished);
            let mut caught = control_run("w", profile, 2, "violation");
            caught["attempts"][0]["finding"] = json!("w-0001");
            if let Some(purpose) = &purpose {
                ended["purpose"] = purpose.clone();
                caught["purpose"] = purpose.clone();
            }
            let titles = |jobs: &[&Value]| {
                let signals = detect(&snapshot(json!({"jobs": jobs})), &[]).into_iter();
                signals
                    .map(|signal| (signal.severity, signal.domain, signal.title))
                    .collect::<Vec<_>>()
            };
            let case = format!("{profile}, {purpose:?}, {finished}");
            let warning = |title: String| (Severity::Warning, Domain::Service, title);
            let outcome = warning(format!("unsuccessful: {rule} in 1 job(s)"));
            let contrast = warning(format!("{profile} changes outcome with the seed"));
            let alone: Vec<_> = (!silent).then(|| outcome.clone()).into_iter().collect();
            assert_eq!(titles(&[&ended]), alone, "{case}");
            let both: Vec<_> = (!silent)
                .then_some([contrast, outcome])
                .into_iter()
                .flatten()
                .collect();
            assert_eq!(titles(&[&ended, &caught]), both, "{case}");
        }
    }
}

/// A planted control's result is the one that its calibration judges where the
/// attempt that it names finished so: with the class of the result, and with its
/// exit and its signal where both records hold them. A waiting control has no
/// result, and its last finish is judged. Rejects silence for a result whose
/// attempt has no finish, or that gives another exit or another signal than that
/// finish, a warning where one of the two records leaves such a fact out or for
/// a waiting control, and two ends of such a control that are not compared.
#[test]
fn a_planted_control_whose_finish_does_not_bear_its_result_out_keeps_its_service_warning() {
    let rule = "a key's version counter reached its end";
    for (result, finish, silent) in [
        (json!({}), json!({}), true),
        (
            json!({"exit": 1, "signal": null}),
            json!({"exit": 1, "signal": null}),
            true,
        ),
        (json!({"exit": 1}), json!({"signal": 9}), true),
        (json!({"exit": 1}), json!({"exit": 101}), false),
        (json!({"signal": 6}), json!({"signal": 9}), false),
        (json!({"exit": 1}), Value::Null, false),
        (Value::Null, json!({"exit": 1}), true),
    ] {
        let mut ended = control_run("v", "cluster-version-end", 1, "unsuccessful");
        ended["attempts"][0]["sim"]["unsuccessful"] = json!(rule);
        let lay = |place: &mut Value, members: &Value| match members.as_object() {
            Some(members) => {
                for (key, member) in members {
                    place[key] = member.clone();
                }
            }
            None => *place = Value::Null,
        };
        lay(&mut ended["result"], &result);
        lay(&mut ended["attempts"][0]["finished"], &finish);
        let waits = result.is_null();
        if waits {
            ended["state"] = json!("waiting");
        }
        let mut caught = control_run("w", "cluster-version-end", 2, "violation");
        caught["attempts"][0]["finding"] = json!("w-0001");
        let titles = |jobs: &[&Value]| {
            let signals = detect(&snapshot(json!({"jobs": jobs})), &[]).into_iter();
            signals
                .filter(|signal| signal.detector != "idle-queue")
                .map(|signal| (signal.severity, signal.domain, signal.title))
                .collect::<Vec<_>>()
        };
        let case = format!("{result} beside {finish}");
        let warning = |title: String| (Severity::Warning, Domain::Service, title);
        let outcome = warning(format!("unsuccessful: {rule} in 1 job(s)"));
        let contrast = warning("cluster-version-end changes outcome with the seed".to_owned());
        let wanted = |signals: Vec<_>| if silent { Vec::new() } else { signals };
        assert_eq!(titles(&[&ended]), wanted(vec![outcome.clone()]), "{case}");
        let both = titles(&[&ended, &caught]);
        assert_eq!(both, wanted(vec![contrast, outcome]), "{case}");
    }
}

/// One run of the control `profile` that ends in `end`. Each run has a seed of
/// its own.
fn control_run(id: &str, profile: &str, run: u64, end: &str) -> Value {
    let mut row = job(id, profile, run, end, None);
    row["class"] = json!("control");
    row["campaign"] = json!("calibration");
    row["seed"] = json!(70 + run);
    row
}

/// A snapshot of `jobs` in which a finding of `kind`, of the attempt `b-0001`,
/// is disposed `resolved`, with its group.
fn resolved_beside(jobs: &[Value], kind: &str, profile: &str) -> Snapshot {
    snapshot(json!({
        "jobs": jobs,
        "findings": [{
            "id": "b-0001", "resolved": true, "triage": null,
            "verified": {"kind": kind,
                         "admission": {"job": {"experiment": {"profile": profile}}}}}],
        "failure_groups": [{
            "kind": kind, "identity": null, "findings": ["b-0001"], "profiles": [profile],
            "runs": [2], "unresolved": 0}],
    }))
}

/// A control that passes in run 1 and ends in its violation in run 2 passed
/// where it had to fail, and no other signal says so. So does `panicking` with
/// its caught panic, one of another name that ends in an engine failure which a
/// finding covers, and one that ends at a limit of its host, which has a
/// warning of its own where no finding covers it. Rejects silence for each
/// control, words that give the service an outcome that its seed changes, a pass
/// that is no warning where its other run failed outside the service, also for
/// each control but `panicking`, and one signal in the place of the two.
#[test]
fn a_control_that_passes_under_one_seed_keeps_a_warning_of_that_pass() {
    let starved = (
        Domain::Host,
        "oom in 1 job(s)",
        "profiles cluster-wrong-owner",
    );
    for (profile, end, finding, domain, runs, beside) in [
        (
            "cluster-wrong-owner",
            "violation",
            Some("violation"),
            Domain::Service,
            "pass in runs 1; violation in runs 2",
            None,
        ),
        (
            "panicking",
            "engine-failure",
            Some("panic"),
            Domain::Simulator,
            "engine-failure in runs 2; pass in runs 1",
            None,
        ),
        (
            "cluster-wrong-owner",
            "engine-failure",
            Some("engine"),
            Domain::Simulator,
            "engine-failure in runs 2; pass in runs 1",
            None,
        ),
        (
            "cluster-wrong-owner",
            "oom",
            Some("violation"),
            Domain::Host,
            "oom in runs 2; pass in runs 1",
            None,
        ),
        (
            "cluster-wrong-owner",
            "oom",
            None,
            Domain::Host,
            "oom in runs 2; pass in runs 1",
            Some(starved),
        ),
    ] {
        let mut failed = control_run("b", profile, 2, end);
        failed["attempts"][0]["finding"] = json!(finding.map(|_| "b-0001"));
        let jobs = [control_run("a", profile, 1, "pass"), failed];
        let shown = match finding {
            Some(kind) => resolved_beside(&jobs, kind, profile),
            None => snapshot(json!({"jobs": jobs})),
        };
        let signals: Vec<_> = detect(&shown, &[])
            .into_iter()
            .map(|signal| (signal.severity, signal.domain, signal.title, signal.detail))
            .collect();
        let passed = (
            Severity::Warning,
            domain,
            format!("control {profile} passed in one run and failed in another"),
            format!(
                "a control has to fail, so its pass was not meant; campaign calibration, \
                 build b1, variant v1: {runs}"
            ),
        );
        let beside = beside.map(|(domain, title, detail)| {
            let (title, detail) = (title.to_owned(), detail.to_owned());
            (Severity::Warning, domain, title, detail)
        });
        let wanted: Vec<_> = [passed].into_iter().chain(beside).collect();
        assert_eq!(signals, wanted, "{profile}, {end}");
    }
}

/// A control is caught in run 2, and its finding is resolved; its run 1 is an
/// ordinary inconclusive one, which shows no failure. Rejects silence for each
/// pair of ends without a pass, words on a pass or a failure that no run had, an
/// inconclusive run whose contrast is graded by the control and not by its ends,
/// and two inconclusive ends that raise nothing.
#[test]
fn a_control_that_was_inconclusive_in_one_run_keeps_the_contrast_with_its_other_run() {
    let ledger = "inconclusive, ledger Bound { cut: 1 }";
    for (profile, end, cause, severity, domain, seen, runs) in [
        (
            "cluster-wrong-owner",
            "violation",
            None,
            Severity::Warning,
            Domain::Service,
            "failed in one run and was inconclusive in another",
            "inconclusive in runs 1; violation in runs 2",
        ),
        (
            "panicking",
            "engine-failure",
            None,
            Severity::Info,
            Domain::Simulator,
            "failed in one run and was inconclusive in another",
            "engine-failure in runs 2; inconclusive in runs 1",
        ),
        (
            "cluster-wrong-owner",
            "pass",
            None,
            Severity::Warning,
            Domain::Simulator,
            "passed in one run and was inconclusive in another",
            "inconclusive in runs 1; pass in runs 2",
        ),
        (
            "cluster-wrong-owner",
            "inconclusive",
            Some(ledger),
            Severity::Info,
            Domain::Simulator,
            "was inconclusive in two ways",
            "inconclusive in runs 1; inconclusive: ledger in runs 2",
        ),
    ] {
        let mut other = control_run("b", profile, 2, end);
        other["attempts"][0]["finding"] = json!("b-0001");
        other["attempts"][0]["sim"]["cause"] = json!(cause);
        let jobs = [control_run("a", profile, 1, "inconclusive"), other];
        let kind = if end == "violation" { end } else { "panic" };
        let signals = detect(&resolved_beside(&jobs, kind, profile), &[]);
        let contrast: Vec<_> = of(&signals, "seed-sensitive")
            .into_iter()
            .map(|signal| (signal.severity, signal.domain, signal.title.as_str()))
            .collect();
        let title = format!("control {profile} {seen}");
        assert_eq!(
            contrast,
            [(severity, domain, title.as_str())],
            "{signals:?}"
        );
        let detail = &of(&signals, "seed-sensitive")[0].detail;
        assert!(detail.ends_with(&format!(": {runs}")), "{detail}");
        assert_eq!(signals.len(), 2, "{signals:?}");
        let inconclusive = of(&signals, "outcome")[0];
        assert_eq!(inconclusive.title, "inconclusive in 1 job(s)");
        assert_eq!(inconclusive.severity, Severity::Info);
    }
}

/// The runs of one workload, of which a part has the class `control` and the
/// rest none, as where two rows hold unlike facts of one profile. They share
/// the four names of the workload, and so one signal, in a calibration as in
/// another campaign. Rejects a comparison within each class alone, two signals
/// under one key, the words on a control where a run that is none takes part, a
/// row without a class that counts as a control in a calibration, a pass
/// beside a covered failure outside the service that is a warning since one of
/// the two is a control, and a detector of its own for such a comparison, from
/// which no job can be opened. Where no row has a seed the signals are the same
/// but for the words on the seed: rejects a comparison that leaves such a row out.
#[test]
fn a_workload_that_is_a_control_in_a_part_of_its_runs_is_compared_whole() {
    let (plain, control) = (None, Some("control"));
    let told = [
        (true, "changes outcome with the seed", ""),
        (
            false,
            "has 2 outcomes, and a run lacks its seed",
            ". A run without a seed does not tell whether the seed made the difference.",
        ),
    ];
    for (runs, severity, ends) in [
        (
            vec![(plain, "pass"), (control, "violation")],
            Severity::Warning,
            "pass in runs 1; violation in runs 2",
        ),
        (
            vec![(control, "pass"), (plain, "violation")],
            Severity::Warning,
            "pass in runs 1; violation in runs 2",
        ),
        (
            vec![(plain, "engine-failure"), (control, "violation")],
            Severity::Warning,
            "engine-failure in runs 1; violation in runs 2",
        ),
        (
            vec![
                (plain, "pass"),
                (plain, "violation"),
                (control, "pass"),
                (control, "violation"),
            ],
            Severity::Warning,
            "pass in runs 1, 3; violation in runs 2, 4",
        ),
        (
            vec![(plain, "pass"), (control, "engine-failure")],
            Severity::Info,
            "engine-failure in runs 2; pass in runs 1",
        ),
        (
            vec![(control, "pass"), (plain, "engine-failure")],
            Severity::Info,
            "engine-failure in runs 2; pass in runs 1",
        ),
    ] {
        let arms = ["c", "calibration"].map(|campaign| told.map(|told| (campaign, told)));
        for (campaign, (seeded, told, beside)) in arms.into_iter().flatten() {
            let jobs: Vec<Value> = (1..)
                .zip(&runs)
                .map(|(run, (class, end))| {
                    let id = format!("j{run}");
                    let mut row = job(&id, "cluster-wrong-owner", run, end, None);
                    row["class"] = json!(class);
                    row["campaign"] = json!(campaign);
                    row["attempts"][0]["finding"] = json!(format!("{id}-0001"));
                    with_seed(seeded, row)
                })
                .collect();
            let signals: Vec<_> = detect(&snapshot(json!({"jobs": jobs})), &[])
                .into_iter()
                .map(|signal| {
                    (
                        signal.detector,
                        signal.severity,
                        signal.title,
                        signal.subjects,
                        signal.detail,
                    )
                })
                .collect();
            assert_eq!(
                signals,
                [(
                    "seed-sensitive",
                    severity,
                    format!("cluster-wrong-owner {told}"),
                    vec![format!(r#"["{campaign}","cluster-wrong-owner","b1","v1"]"#)],
                    format!("campaign {campaign}, build b1, variant v1: {ends}{beside}")
                )],
                "{runs:?}, seeded {seeded}"
            );
        }
    }
}

/// A control's plant takes no effect under the first seed, so the operator
/// calibrates again with another run, where the control ends in the violation
/// that it declares. The healthy workload of the two calibrations passes, and
/// then fails under the second seed. Rejects a warning that reads the two ends
/// of a control as a seed change of the service, silence for one named control
/// alone, and silence for the healthy workload. So it is where no row has a seed,
/// but that the title then says so.
#[test]
fn a_control_that_fails_otherwise_under_another_seed_is_no_seed_change() {
    let ended = |id: &str, profile: &str, class: &str, run: u64, end: &str| {
        let mut row = job(id, profile, run, end, None);
        row["class"] = json!(class);
        row["campaign"] = json!("calibration");
        row
    };
    let mut idle = ended("a", "cluster-wrong-owner", "control", 1, "unsuccessful");
    idle["attempts"][0]["sim"]["unsuccessful"] = json!("the control's plant took no effect");
    let caught = ended("b", "cluster-wrong-owner", "control", 2, "violation");
    let healthy =
        |run: u64, end: &str| ended(&format!("h{run}"), "cluster-broad", "live", run, end);
    let shown = |second: &str, seeded: bool| {
        let jobs = [
            idle.clone(),
            caught.clone(),
            healthy(1, "pass"),
            healthy(2, second),
        ];
        let jobs = jobs.map(|row| with_seed(seeded, row));
        let signals = detect(&snapshot(json!({"jobs": jobs})), &[]);
        let changed = of(&signals, "seed-sensitive").into_iter();
        changed
            .map(|signal| {
                let title = signal.title.clone();
                (signal.severity, title, signal.subjects.clone())
            })
            .collect::<Vec<_>>()
    };
    for (seeded, told) in [
        (true, "changes outcome with the seed"),
        (false, "has 2 outcomes, and a run lacks its seed"),
    ] {
        assert_eq!(shown("pass", seeded), []);
        assert_eq!(
            shown("violation", seeded),
            [(
                Severity::Warning,
                format!("cluster-broad {told}"),
                vec![r#"["calibration","cluster-broad","b1","v1"]"#.to_owned()]
            )]
        );
    }
}

/// The ten names are the kinds that the supervisor's finding record writes.
/// Each kind has two open groups of one finding. The first is disposed
/// `resolved`, and then the second. Rejects a list that lacks a kind, whose
/// sound records then read as failing the read rule, a signal for one group of
/// a kind alone, one that outlives the disposition, and one that names the
/// wrong group.
#[test]
fn every_finding_kind_the_supervisor_writes_is_a_failure_group_until_it_is_resolved() {
    let mut missed = Vec::new();
    for (kind, domain) in [
        ("engine", Domain::Simulator),
        ("unsuccessful", Domain::Service),
        ("inconclusive", Domain::Simulator),
        ("incomplete", Domain::Simulator),
        ("violation", Domain::Service),
        ("panic", Domain::Simulator),
        ("abort", Domain::Simulator),
        ("truncated", Domain::Campaign),
        ("watchdog", Domain::Host),
        ("harness", Domain::Simulator),
    ] {
        for resolved in 0..=2 {
            let findings = [("a-0001", resolved > 0), ("b-0001", resolved > 1)];
            let shown = snapshot(json!({
                "findings": findings.map(|(id, resolved)| json!({
                    "id": id, "resolved": resolved, "triage": null,
                    "verified": {"kind": kind,
                                 "admission": {"job": {"experiment": {"profile": "get"}}}}})),
                "failure_groups": findings.map(|(id, resolved)| json!({
                    "kind": kind, "identity": null, "findings": [id], "profiles": ["get"],
                    "runs": [0], "unresolved": u64::from(!resolved)})),
            }));
            let signals: Vec<_> = detect(&shown, &[])
                .into_iter()
                .map(|signal| {
                    (
                        signal.detector,
                        signal.severity,
                        signal.domain,
                        signal.subjects,
                    )
                })
                .collect();
            let open = ["a-0001", "b-0001"][resolved..].iter();
            let wanted: Vec<_> = open
                .map(|id| {
                    let subjects = vec![(*id).to_owned()];
                    ("failure-group", Severity::Critical, domain, subjects)
                })
                .collect();
            if signals != wanted {
                missed.push(format!("{kind}, {resolved} resolved: {signals:?}"));
            }
        }
    }
    assert!(missed.is_empty(), "{}", missed.join("\n"));
}

/// A targeted finding whose child kept no bundle waits, since no step can
/// replay it, and one whose replay lacks a stored digest waits behind its last
/// step, which an operator can have started by hand and interrupted. The
/// supervisor writes these shapes, also once the finding is resolved. It writes
/// no wait behind a step that completed without one of its statuses or that did
/// not end, none without a reason, none for a lacking bundle that has a step, and
/// none for a stored replay without one or with the step of another finding.
/// Rejects a triage record of a shape that it writes that reads as held or as
/// no wait, one of the others that does not read as held, a reason that the
/// supervisor's source does not hold, and a cure that takes the signal of an
/// open group with it.
#[test]
fn a_finding_that_the_supervisor_writes_as_waiting_is_a_sound_record() {
    let record = include_str!("../../campaign-supervisor/src/record/finding.rs");
    let (_, bundle) = record.split_once("fn bundle_wait_reason").unwrap();
    let (bundle, _) = bundle.split_once("pub fn").unwrap();
    let (child, whole) = ("no retained child bundle", "no retained bundle");
    let told: Vec<_> = bundle.split('"').skip(1).step_by(2).collect();
    assert_eq!(told, [child, whole], "{bundle}");
    let absent = "stored replay digest or terminal is absent";
    let listing = include_str!("../../campaign-supervisor/src/campaign/findings.rs");
    for shape in [
        "{\"state\": \"waiting\", \"reason\": reason}".to_owned(),
        format!("{{\"state\": \"waiting\", \"reason\": \"{absent}\", \"latest\": result}}"),
    ] {
        assert!(listing.contains(&shape), "{shape}");
    }
    let diverged = json!({"finding": "a-0001", "state": "complete", "status": "diverged"});
    let of_another = json!({"finding": "b-0001", "state": "complete", "status": "diverged"});
    let of_none = json!({"state": "complete", "status": "diverged"});
    for (triage, held) in [
        (json!({"state": "waiting", "reason": child}), false),
        (json!({"state": "waiting", "reason": whole}), false),
        (
            json!({"state": "waiting", "reason": absent,
                   "latest": {"comparison": null, "elapsed_ms": 7, "finding": "a-0001",
                              "number": 1, "state": "complete",
                              "status": "insufficient-evidence"}}),
            false,
        ),
        (
            json!({"state": "waiting", "reason": absent,
                   "latest": {"finding": "a-0001", "number": 2, "state": "interrupted",
                              "status": null}}),
            false,
        ),
        (
            json!({"state": "waiting", "reason": absent, "latest": diverged}),
            false,
        ),
        (
            json!({"state": "waiting", "reason": child, "latest": diverged}),
            true,
        ),
        (
            json!({"state": "waiting", "reason": whole, "latest": null}),
            true,
        ),
        (json!({"state": "waiting", "reason": absent}), true),
        (
            json!({"state": "waiting", "reason": absent, "latest": of_another}),
            true,
        ),
        (
            json!({"state": "waiting", "reason": absent, "latest": of_none}),
            true,
        ),
        (json!({"state": "waiting", "reason": ""}), true),
        (json!({"state": "waiting", "reason": "r"}), true),
        (
            json!({"state": "waiting", "reason": "r", "latest": diverged}),
            true,
        ),
        (
            json!({"state": "waiting", "reason": absent,
                   "latest": {"finding": "a-0001", "state": "complete"}}),
            true,
        ),
        (
            json!({"state": "waiting", "reason": absent,
                   "latest": {"finding": "a-0001", "state": "complete", "status": "pending"}}),
            true,
        ),
        (
            json!({"state": "waiting", "reason": absent,
                   "latest": {"finding": "a-0001", "state": "pending", "status": null}}),
            true,
        ),
        (
            json!({"state": "waiting", "reason": "r", "latest": {"state": "complete"}}),
            true,
        ),
        (
            json!({"state": "waiting", "reason": "r",
                   "latest": {"state": "complete", "status": "pending"}}),
            true,
        ),
        (
            json!({"state": "waiting", "reason": "r",
                   "latest": {"state": "pending", "status": null}}),
            true,
        ),
        (
            json!({"state": "waiting", "reason": "r",
                   "latest": {"state": "running", "status": "reproduced"}}),
            true,
        ),
        (
            json!({"state": "waiting", "stalled": false, "limit_hit": null,
                   "latest": {"state": "complete", "status": "reproduced"}}),
            true,
        ),
    ] {
        for (unresolved, group) in [(0, None), (1, Some("failure-group"))] {
            let wanted: Vec<_> = held.then_some("triage").into_iter().chain(group).collect();
            let shown = snapshot(json!({
                "findings": [{
                    "id": "a-0001", "resolved": unresolved == 0, "triage": triage,
                    "verified": {"kind": "incomplete",
                                 "admission": {"job": {"experiment": {"profile": "get"}}}}}],
                "failure_groups": [{
                    "kind": "incomplete", "identity": null, "findings": ["a-0001"],
                    "profiles": ["get"], "runs": [0], "unresolved": unresolved}],
            }));
            let signals = detect(&shown, &[]);
            assert_eq!(detectors(&signals), wanted, "{triage}: {signals:?}");
            let label = if held { "held" } else { "waiting" };
            assert_eq!(shown.findings[0].triage_state(), label, "{triage}");
        }
    }
}

/// A saved row says that its finding waits, and holds the members of a triage
/// record that does not wait as well. Rejects a wait that hides what those say:
/// a replay that diverged, a stall, and a last step that has not ended, which is
/// no held record.
#[test]
fn a_wait_keeps_what_the_other_members_of_its_triage_record_say() {
    let complete = |status: &str| json!({"state": "complete", "status": status});
    let pending = json!({"state": "pending", "status": null});
    for (stalled, limit, latest, state, open) in [
        (
            json!(false),
            json!(null),
            complete("diverged"),
            "diverged",
            Some(Severity::Critical),
        ),
        (
            json!(true),
            json!(null),
            complete("reproduced"),
            "stalled",
            Some(Severity::Warning),
        ),
        (json!(false), json!(null), pending.clone(), "unknown", None),
        (
            json!(false),
            json!(null),
            complete("pending"),
            "unknown",
            None,
        ),
    ] {
        for resolved in [false, true] {
            let shown = snapshot(json!({"findings": [{
                "id": "a-0001", "resolved": resolved,
                "triage": {"state": "waiting", "reason": "r", "stalled": stalled,
                           "limit_hit": limit, "latest": latest},
                "verified": {"kind": "violation",
                             "admission": {"job": {"experiment": {"profile": "get"}}}}}]}));
            assert_eq!(shown.findings[0].triage_state(), state, "{latest}");
            let signals: Vec<_> = detect(&shown, &[])
                .into_iter()
                .map(|signal| (signal.detector, signal.severity))
                .collect();
            let wanted: Vec<_> = (open.filter(|_| !resolved))
                .map(|severity| ("triage", severity))
                .into_iter()
                .collect();
            assert_eq!(signals, wanted, "{state}, resolved {resolved}");
        }
    }
}

/// A saved row says that its finding waits and gives its reason. The
/// supervisor writes neither `stalled` nor `limit_hit` to a wait, and both to a
/// record with a last step that does not wait. Rejects a wait that passes with
/// one of the two alone, with a null or another type in the place of one, or
/// with both and no last step: each is a record of no known shape, and read as
/// waiting it would end a `check` at 0. Rejects a held record for a wait with
/// neither, with a last step or without.
#[test]
fn a_wait_that_holds_a_part_of_a_replay_record_is_held() {
    let step = json!({"finding": "a-0001", "state": "complete", "status": "diverged"});
    for (members, state) in [
        (json!({"reason": "no retained bundle"}), "waiting"),
        (json!({"latest": step}), "waiting"),
        (json!({"latest": step, "stalled": false}), "held"),
        (json!({"latest": step, "limit_hit": null}), "held"),
        (json!({"latest": step, "stalled": null}), "held"),
        (
            json!({"latest": step, "stalled": null, "limit_hit": null}),
            "held",
        ),
        (
            json!({"latest": step, "stalled": "true", "limit_hit": null}),
            "held",
        ),
        (
            json!({"latest": step, "stalled": false, "limit_hit": 7}),
            "held",
        ),
        (
            json!({"latest": null, "stalled": false, "limit_hit": null}),
            "held",
        ),
        (json!({"stalled": false, "limit_hit": null}), "held"),
        (json!({"stalled": true, "limit_hit": null}), "held"),
        (json!({"stalled": false, "limit_hit": "oom"}), "held"),
        (json!({"stalled": true}), "held"),
    ] {
        let absent = "stored replay digest or terminal is absent";
        let mut triage = json!({"state": "waiting", "reason": absent});
        for (key, member) in members.as_object().unwrap() {
            triage[key] = member.clone();
        }
        for resolved in [false, true] {
            let shown = snapshot(json!({"findings": [{
                "id": "a-0001", "resolved": resolved, "triage": triage,
                "verified": {"kind": "violation",
                             "admission": {"job": {"experiment": {"profile": "get"}}}}}]}));
            assert_eq!(shown.findings[0].triage_state(), state, "{members}");
            let signals: Vec<_> = detect(&shown, &[])
                .into_iter()
                .map(|signal| (signal.severity, signal.title, signal.detail))
                .collect();
            let held = (
                Severity::Critical,
                "triage history held for get".to_owned(),
                "finding a-0001".to_owned(),
            );
            let wanted: Vec<_> = (state == "held").then_some(held).into_iter().collect();
            assert_eq!(signals, wanted, "{members}, resolved {resolved}");
        }
    }
}

/// A wait gives no reason and holds the whole record of a last step, which alone
/// would raise a signal of its own. The wait is held, and the signal says what
/// that step reads. Rejects a held record that keeps a divergence, a stall or a
/// limit to itself, and words on a step that is none.
#[test]
fn a_held_wait_without_a_reason_says_what_its_last_step_reads() {
    for (status, stalled, limit, said) in [
        ("diverged", json!(false), Value::Null, "diverged"),
        ("reproduced", json!(true), Value::Null, "stalled"),
        (
            "reproduced",
            json!(false),
            json!("oom"),
            "reproduced and hit oom",
        ),
        ("diverged", Value::Null, Value::Null, ""),
    ] {
        let shown = snapshot(json!({"findings": [{
            "id": "a-0001",
            "triage": {"state": "waiting", "stalled": stalled, "limit_hit": limit,
                       "latest": {"state": "complete", "status": status}},
            "verified": {"kind": "violation",
                         "admission": {"job": {"experiment": {"profile": "get"}}}}}]}));
        let signals = detect(&shown, &[]);
        assert_eq!(signals.len(), 1, "{signals:?}");
        assert_eq!(signals[0].title, "triage history held for get");
        let beside = if said.is_empty() {
            String::new()
        } else {
            format!("; its wait gives no reason, and its last step reads {said}")
        };
        assert_eq!(signals[0].detail, format!("finding a-0001{beside}"));
    }
}

/// A finding has to stand in one failure group of its kind, a group's finding
/// has to have a row of that kind, and the group counts the findings that are
/// not resolved. Each case breaks one of the three, or keeps all of them: with a
/// group for each finding, and with one that the two share. Rejects silence for
/// each break, which ends a `check` at 0 over a list and a roll-up that do not
/// agree, also where every id stands on both sides, or where one of two rows of
/// an id is open and the group counts none. Rejects the reason of a kind that is
/// not known, a finding named that the break does not concern, and a signal for a
/// kind that is not one of the four.
#[test]
fn a_finding_and_a_group_that_do_not_agree_fail_the_read_rule() {
    for kind in [
        "engine",
        "unsuccessful",
        "inconclusive",
        "incomplete",
        "violation",
    ] {
        let of_kind = |kind: &str, findings: &[&str], unresolved: u64| {
            json!({"kind": kind, "identity": null, "findings": findings, "profiles": ["get"],
                   "runs": [0], "unresolved": unresolved})
        };
        let group = |findings: &[&str], unresolved: u64| of_kind(kind, findings, unresolved);
        let row = |id: &str, kind: &str, open: bool| {
            json!({"id": id, "resolved": !open, "triage": null,
                   "verified": {"kind": kind, "admission": {"job": {"experiment": {
                       "profile": "get"}}}}})
        };
        let (a, b, c) = ("a-0001", "b-0001", "c-0001");
        let (open, closed) = (row(a, kind, true), row(a, kind, false));
        let (other, panic) = (group(&[c], 0), row(a, "panic", false));
        let another = match kind {
            "violation" => "panic",
            "engine" => "incomplete",
            _ => "engine",
        };
        for (findings, groups, said) in [
            (vec![&open], json!([group(&[a], 1), other]), vec![]),
            (vec![&closed], json!([group(&[a], 0), other]), vec![]),
            (vec![&open], json!([group(&[a, c], 1)]), vec![]),
            (vec![&closed], json!([group(&[a, c], 0)]), vec![]),
            (vec![&open], json!([other]), vec![a]),
            (vec![&closed], json!([other]), vec![a]),
            (vec![&open], json!([group(&[a], 0), other]), vec![a]),
            (vec![&closed], json!([group(&[a], 1), other]), vec![a]),
            (vec![&open], json!([group(&[a, c], 2)]), vec![a, c]),
            (vec![&open], json!([group(&[c], 1)]), vec![a, c]),
            (vec![&closed], json!([group(&[a, b], 0), other]), vec![b]),
            (
                vec![&open],
                json!([group(&[a], 1), group(&[a], 1), other]),
                vec![a],
            ),
            (
                vec![&open],
                json!([of_kind("panic", &[a], 1), other]),
                vec![a],
            ),
            (
                vec![&open],
                json!([of_kind(another, &[a], 1), other]),
                vec![a],
            ),
            (vec![&panic], json!([group(&[a], 0), other]), vec![a]),
            (
                vec![&open, &closed],
                json!([group(&[a], 0), other]),
                vec![a],
            ),
        ] {
            let shared = row(c, kind, false);
            let shown = snapshot(json!({
                "findings": findings.iter().copied().chain([&shared]).collect::<Vec<_>>(),
                "failure_groups": groups,
            }));
            let signals = detect(&shown, &[]);
            let held: Vec<_> = of(&signals, "held-record")
                .into_iter()
                .map(|signal| (signal.severity, &signal.detail, &signal.subjects[..]))
                .collect();
            let told: Vec<_> = (said.iter())
                .map(|id| format!("{id} (failure groups and finding rows disagree)"))
                .collect();
            let detail = format!("Held rows carry no verified outcome: {}", told.join(", "));
            let said: Vec<_> = said.into_iter().map(str::to_owned).collect();
            let breaks = kind != "violation" && !said.is_empty();
            let wanted = breaks.then_some((Severity::Critical, &detail, &said[..]));
            assert_eq!(
                held,
                Vec::from_iter(wanted),
                "{kind}, {findings:?}, {groups}"
            );
        }
    }
}

/// Three queues that `dispatch` leaves as they are: free space under the need
/// of one start, one unresolved failure pin at `backlog` 1, and the job of a
/// stopped calibration. Rejects advice that tells its reader to start anything,
/// or to run `campaign dispatch` or `campaign calibrate` in whichever words,
/// ahead of the report and of the hold, also within the sentence on the lock,
/// which each of the three meets with a start that runs no job, a member of the
/// report under the limit of another, and advice that turns on who reads the
/// lock.
#[test]
fn a_queue_that_dispatch_cannot_start_names_what_stops_it() {
    let queued = |campaign: &str| {
        json!({"id": "q", "profile": "get", "campaign": campaign, "purpose": campaign,
               "run": 0, "state": "queued"})
    };
    let config = |attempt_output: u64, backlog: u64| {
        json!({"verified": {"config": {"wall": 1800, "reserve_slots": 1, "backlog": backlog,
                                       "attempt_output": attempt_output}}})
    };
    let mut pinned = job("p", "get", 1, "violation", None);
    pinned["pin"] = json!({"attempt": 1, "class": "violation", "exit": 1, "signal": null,
                           "watchdog": false});
    let small = 64 << 20;
    let mut missed = Vec::new();
    for (stop, fields) in [
        (
            "disk",
            json!({"space": space_facts(7 << 30), "config": config(2 << 30, 100),
                   "jobs": [queued("campaign")]}),
        ),
        (
            "backlog",
            json!({"config": config(small, 1), "jobs": [queued("campaign"), pinned]}),
        ),
        (
            "calibrate",
            json!({"config": config(small, 100), "jobs": [queued("calibration")]}),
        ),
    ] {
        let advice = [
            (
                json!([]),
                "No visible process holds the state directory's lock",
            ),
            (
                json!([{"command": "report", "mode": "shared", "pid": 7}]),
                "Only report snapshots hold the state directory's lock; wait until they finish",
            ),
        ]
        .map(|(holders, lock)| {
            let mut fields = fields.clone();
            fields["lock"] = json!({"holders": holders});
            let signals = detect(&snapshot(fields), &[]);
            let detail = &of(&signals, "idle-queue")[0].detail;
            let (first, advice) = detail.split_once(". ").unwrap();
            assert_eq!(first, lock);
            advice.to_owned()
        });
        assert_eq!(advice[0], advice[1]);
        assert_eq!(
            advice[0],
            "Where a dispatch window ended with jobs still queued, read its report first: `state` \
             says why it ended, `paused` names each limit that it met, such as `disk` or \
             `archive`, also one that it passed, `refusals` one such as `backlog`, and `unfit` a \
             job too large to start. Clear a hold that still applies, then start `campaign \
             dispatch`, or `campaign calibrate` for the jobs of a calibration, which no dispatch \
             starts."
        );
        let places = [
            "read its report",
            "`state` says why it ended",
            "`paused` names each limit that it met, such as `disk`",
            "also one that it passed",
            "`refusals` one such as `backlog`",
            "`unfit` a job too large to start",
            "lear a hold that still applies",
            "then start `campaign dispatch`",
            "`campaign calibrate` for the jobs of a calibration",
        ]
        .map(|step| advice[0].find(step));
        let in_order = places.iter().all(Option::is_some) && places.is_sorted();
        // What `unfit` names is no instruction, so the first `start` in the rest
        // of the advice is the first one that its reader is told to make.
        let told = advice[0].replace("a job too large to start", "");
        let told = told.to_lowercase();
        let start = told.find("start");
        let run = told.find("campaign dispatch");
        let last = ["read its report", "clear a hold that still applies"]
            .iter()
            .all(|step| told.find(step) < start && told.find(step) < run);
        if !in_order || !last || !advice[0].contains(stop) {
            missed.push(format!(
                "{stop}: {places:?}, {start:?}, {run:?}: {}",
                advice[0]
            ));
        }
    }
    assert!(missed.is_empty(), "{}", missed.join("\n"));
}

/// A group that an hour-old sample holds is old, and one that came behind that
/// sample is NEW, and so is one that the last sample lacks. Rejects a comparison
/// with the last sample alone, which ends the word at the next poll, one with the
/// first sample, which never ends it, and one with the hour-old sample alone,
/// which has no word for a group that was resolved and failed again within the
/// hour.
#[test]
fn a_failure_group_is_new_for_its_first_hour() {
    let now = 10_000_000;
    let at = |age_ms: u64, groups: Value| {
        Sample::of(&snapshot(
            json!({"observed_ms": now - age_ms, "failure_groups": groups}),
        ))
    };
    let held = || json!([group(Some("02aa"))]);
    let shown = snapshot(json!({"observed_ms": now, "failure_groups": held()}));
    let new = |history: &[Sample]| detect(&shown, history)[0].title.starts_with("NEW ");
    let (hour, second) = (3_600_000, 1_000);
    let empty = |age_ms: u64| at(age_ms, json!([]));
    assert!(new(&[
        empty(hour),
        at(hour - 1, held()),
        at(second, held())
    ]));
    assert!(new(&[empty(600 * second), at(second, held())]));
    assert!(!new(&[
        empty(2 * hour),
        at(hour, held()),
        at(second, held())
    ]));
    assert!(!new(&[at(600 * second, held()), at(second, held())]));
    for first in [2 * hour, 1_500 * second] {
        let resolved = [at(first, held()), empty(300 * second)];
        assert!(new(&resolved), "back within the hour");
        let polled = [resolved.to_vec(), vec![at(second, held())]].concat();
        assert!(!new(&polled), "one poll behind its return");
    }
}

#[test]
fn the_new_marker_waits_while_a_history_sample_is_newer_than_the_snapshot() {
    let shown = snapshot(json!({"failure_groups": [group(Some("02aa"))]}));
    let earlier = Sample {
        observed_ms: 1,
        ..Sample::default()
    };
    let future = Sample {
        observed_ms: 20_000_000,
        ..Sample::default()
    };
    assert!(
        !detect(&shown, &[earlier, future])[0]
            .title
            .starts_with("NEW")
    );
}

#[test]
fn held_rows_of_every_kind_raise_one_critical_campaign_signal() {
    let mut misbound = job("m", "get", 0, "pass", None);
    misbound["attempts"][0]["sim"] = json!({"held": "artifact differs from the bound digest"});
    let mut bad = job("bad", "get", 2, "violation", None);
    bad["held"] = json!("job binding differs");
    let shown = snapshot(json!({
        "jobs": [bad, misbound, job("ok", "get", 1, "pass", None)],
        "findings": [{"id": "x-0001", "held": "authoritative outcome awaits capture"}],
    }));
    let signals = detect(&shown, &[]);
    let held = of(&signals, "held-record");
    assert_eq!(held.len(), 1);
    assert_eq!(held[0].severity, Severity::Critical);
    assert_eq!(held[0].subjects, vec!["jobs/bad", "jobs/m", "x-0001"]);
    assert!(
        held[0]
            .detail
            .contains("x-0001 (authoritative outcome awaits capture)")
    );
    assert!(!detectors(&signals).contains(&"seed-sensitive"));
    assert!(
        !signals
            .iter()
            .any(|signal| signal.detector == "outcome" && signal.title.contains("held"))
    );
}

#[test]
fn held_attempt_histories_pins_and_probe_entries_are_held_records() {
    let held = json!({"held": "attempt history has gaps or duplicates", "held_code": "binding"});
    let verified_pin = json!({"attempt": 1, "class": "pass", "exit": 0, "signal": null,
                              "watchdog": false});
    let mut gapped = job("g", "get", 0, "pass", None);
    gapped["attempts_held"] = held.clone();
    let mut pinned = job("p", "get", 1, "pass", None);
    pinned["pin"] = held.clone();
    let unlisted = json!({"id": "u", "profile": "get", "campaign": "c", "run": 0, "state": "settling",
                          "pin": verified_pin, "attempts": [], "attempts_held": held});
    let mut ok = job("ok", "get", 2, "pass", None);
    ok["pin"] = verified_pin;
    ok["attempts_held"] = Value::Null;
    let shown = snapshot(json!({
        "jobs": [gapped, pinned, unlisted, ok],
        "held_probes": [{"entry": "stray", "held": "not a directory", "held_code": "binding"}],
    }));
    let signals = detect(&shown, &[]);
    let held = of(&signals, "held-record");
    assert_eq!(
        held[0].subjects,
        vec!["probes/stray", "jobs/g", "jobs/p", "jobs/u"]
    );
}

#[test]
fn records_outside_the_producer_shapes_are_held() {
    let mut unnumbered = job("n", "get", 0, "pass", None);
    unnumbered["attempts"][0]["number"] = Value::Null;
    let shown = snapshot(json!({
        "config": {},
        "jobs": [{"id": "u", "profile": "get", "campaign": "c", "run": 0, "state": "reshaped"},
                 {"id": "s", "profile": "get", "campaign": "c", "run": 0, "state": "settled"}, unnumbered],
        "findings": [{"id": "y-0001"}],
    }));
    let signals = detect(&shown, &[]);
    let held = of(&signals, "held-record");
    assert_eq!(
        held[0].subjects,
        vec!["config.json", "jobs/u", "jobs/s", "jobs/n", "y-0001"]
    );
    assert!(
        held[0]
            .detail
            .contains("y-0001 (neither verified nor held)")
    );
}

#[test]
fn a_resolved_finding_with_a_held_triage_record_still_raises_the_held_triage_signal() {
    let verified =
        json!({"kind": "violation", "admission": {"job": {"experiment": {"profile": "get"}}}});
    let shown = snapshot(json!({"findings": [
        {"id": "a-0001", "resolved": true, "verified": verified,
         "triage": {"held": "triage record unreadable", "held_code": "binding"}},
        {"id": "b-0001", "resolved": true, "verified": verified},
        {"id": "c-0001", "resolved": true, "verified": verified,
         "triage": {"latest": {"state": "complete", "status": "reproduced"}, "stalled": true,
                    "limit_hit": null}},
    ]}));
    let signals = detect(&shown, &[]);
    let triage = of(&signals, "triage");
    assert_eq!(triage.len(), 2, "{triage:?}");
    assert!(
        triage
            .iter()
            .all(|signal| signal.title == "triage history held for get")
    );
    let subjects: Vec<&str> = triage
        .iter()
        .map(|signal| signal.subjects[0].as_str())
        .collect();
    assert_eq!(subjects, ["a-0001", "b-0001"]);
}

#[test]
fn a_replay_that_diverges_is_a_critical_simulator_signal() {
    let finding = |triage: Value| {
        json!({"id": "a-0001", "triage": triage,
               "verified": {"kind": "violation",
                            "admission": {"job": {"experiment": {"profile": "get"}}}}})
    };
    let shown = snapshot(json!({"findings": [finding(json!(
        {"latest": {"state": "complete", "status": "diverged"}, "stalled": false, "limit_hit": null}
    ))]}));
    let signals = detect(&shown, &[]);
    assert_eq!(signals[0].detector, "triage");
    assert_eq!(signals[0].domain, Domain::Simulator);
    assert_eq!(signals[0].severity, Severity::Critical);

    let shown = snapshot(json!({"findings": [finding(json!(
        {"latest": {"state": "complete", "status": null}, "stalled": false, "limit_hit": 7}
    ))]}));
    let signals = detect(&shown, &[]);
    assert_eq!(signals[0].title, "triage history held for get");
    assert_eq!(signals[0].severity, Severity::Critical);

    let shown = snapshot(json!({"findings": [finding(json!(
        {"latest": {"state": "complete"}, "stalled": false, "limit_hit": null}
    ))]}));
    assert_eq!(detect(&shown, &[])[0].title, "triage history held for get");

    let shown = snapshot(json!({"findings": [finding(json!(
        {"latest": {"state": "interrupted", "status": null}, "stalled": false, "limit_hit": "oom"}
    ))]}));
    let signals = detect(&shown, &[]);
    assert_eq!(signals[0].title, "triage of get hit oom");
    assert_eq!(signals[0].severity, Severity::Warning);
    assert_eq!(signals[0].domain, Domain::Host);
}

#[test]
fn a_triage_label_outside_the_known_sets_is_unattributed() {
    let finding = |latest: Value, limit_hit: Value| {
        json!({"id": "a-0001",
               "verified": {"kind": "violation",
                            "admission": {"job": {"experiment": {"profile": "get"}}}},
               "triage": {"latest": latest, "stalled": false, "limit_hit": limit_hit}})
    };
    let shown = snapshot(json!({"findings": [
        finding(json!({"state": "complete", "status": "reclassified"}), Value::Null),
    ]}));
    assert_eq!(shown.findings[0].triage_state(), "unknown");
    assert!(!detectors(&detect(&shown, &[])).contains(&"triage"));

    let shown = snapshot(json!({"findings": [
        finding(json!({"state": "resumed", "status": null}), json!("oom")),
    ]}));
    assert_eq!(shown.findings[0].triage_state(), "unknown");
    let signals = detect(&shown, &[]);
    let triage = of(&signals, "triage");
    assert_eq!(triage.len(), 1);
    assert_eq!(triage[0].title, "triage of get hit oom");
    assert_eq!(triage[0].severity, Severity::Warning);

    let shown = snapshot(json!({"findings": [
        finding(json!({"state": "complete", "status": "reproduced"}), json!("gpu-limit")),
    ]}));
    assert!(!detectors(&detect(&shown, &[])).contains(&"triage"));
}

#[test]
fn an_unknown_class_on_an_earlier_attempt_holds_the_job() {
    let mut retried = job("r", "get", 0, "pass", None);
    retried["result"]["attempt"] = json!(2);
    retried["attempts"] = json!([
        {"number": 1, "attempt": "r-0001", "intent_ms": 1, "finished_ms": 2,
         "finished": {"class": "reshaped"}},
        {"number": 2, "attempt": "r-0002", "intent_ms": 3, "finished_ms": 4,
         "finished": {"class": "pass"}},
    ]);
    let shown = snapshot(json!({"jobs": [retried, job("ok", "get", 1, "pass", None)]}));
    let signals = detect(&shown, &[]);
    let held = of(&signals, "held-record");
    assert_eq!(held.len(), 1, "{held:?}");
    assert_eq!(held[0].subjects, vec!["jobs/r"]);
}

#[test]
fn a_held_running_row_raises_no_stuck_attempt() {
    let finished = json!({"id": "f", "profile": "long", "campaign": "c", "run": 0, "state": "running",
                          "attempts": [{"number": 1, "attempt": "f-0001", "intent_ms": 1_000,
                                        "finished_ms": 2_000, "finished": {"class": "pass"}}]});
    let shown = snapshot(json!({
        "config": {"verified": {"config": {"wall": 1800}}},
        "jobs": [finished],
    }));
    let signals = detect(&shown, &[]);
    assert!(
        !detectors(&signals).contains(&"stuck-attempt"),
        "{signals:?}"
    );
    assert_eq!(of(&signals, "held-record")[0].subjects, vec!["jobs/f"]);
}

#[test]
fn a_running_job_with_a_held_attempt_history_raises_no_stuck_attempt() {
    let gapped = json!({"id": "g", "profile": "long", "campaign": "c", "run": 0, "state": "running",
                        "attempts": [{"number": 1, "attempt": "g-0001", "intent_ms": 1_000}],
                        "attempts_held": {"held": "attempt history has gaps or duplicates"}});
    let shown = snapshot(json!({
        "config": {"verified": {"config": {"wall": 1800}}},
        "jobs": [gapped],
    }));
    let signals = detect(&shown, &[]);
    assert!(
        !detectors(&signals).contains(&"stuck-attempt"),
        "{signals:?}"
    );
    assert_eq!(of(&signals, "held-record")[0].subjects, vec!["jobs/g"]);
}

#[test]
fn a_zero_wall_limit_raises_no_stuck_attempt() {
    let running = json!({"id": "old", "profile": "long", "campaign": "c", "run": 0, "state": "running",
                         "attempts": [{"number": 1, "attempt": "old-0001", "intent_ms": 1_000}]});
    let shown = snapshot(json!({
        "config": {"verified": {"config": {"wall": 0}}},
        "jobs": [running],
    }));
    let signals = detect(&shown, &[]);
    assert!(
        !detectors(&signals).contains(&"stuck-attempt"),
        "{signals:?}"
    );
    assert_eq!(of(&signals, "held-record")[0].subjects, vec!["config.json"]);
}

#[test]
fn an_attempt_row_without_its_identity_is_a_held_record() {
    let mut unnamed = job("u", "get", 0, "pass", None);
    unnamed["attempts"][0]
        .as_object_mut()
        .unwrap()
        .remove("attempt");
    let shown = snapshot(json!({"jobs": [unnamed, job("ok", "get", 1, "pass", None)]}));
    let signals = detect(&shown, &[]);
    let held = of(&signals, "held-record");
    assert_eq!(held.len(), 1, "{held:?}");
    assert_eq!(held[0].subjects, vec!["jobs/u"]);
}

#[test]
fn a_verified_job_without_its_run_is_held_and_leaves_the_matrix() {
    let mut unnumbered = job("n", "get", 0, "pass", None);
    unnumbered.as_object_mut().unwrap().remove("run");
    let shown = snapshot(json!({"jobs": [unnumbered, job("ok", "get", 1, "pass", None)]}));
    assert_eq!(Outcome::of_job(&shown.jobs[0]).label, "held");
    let signals = detect(&shown, &[]);
    assert_eq!(of(&signals, "held-record")[0].subjects, vec!["jobs/n"]);
    let built = crate::model::matrix(&shown);
    assert_eq!(built.runs, vec![1]);
}

#[test]
fn a_verified_job_without_its_profile_is_held() {
    let mut blank = job("b", "get", 0, "pass", None);
    blank.as_object_mut().unwrap().remove("profile");
    let shown = snapshot(json!({"jobs": [blank, job("ok", "get", 1, "pass", None)]}));
    assert_eq!(Outcome::of_job(&shown.jobs[0]).label, "held");
    let signals = detect(&shown, &[]);
    let held = of(&signals, "held-record");
    assert_eq!(held.len(), 1, "{held:?}");
    assert_eq!(held[0].subjects, vec!["jobs/b"]);
}

#[test]
fn attempts_throttled_past_a_quarter_of_their_usage_raise_one_host_info() {
    let throttle = |id: &str, profile: &str, usage: u64, throttled: u64| {
        let mut row = job(id, profile, 0, "pass", None);
        row["attempts"][0]["finished"]["kernel"] =
            json!({"cpu_usage_usec": usage, "cpu_throttled_usec": throttled});
        row
    };
    let shown = snapshot(json!({"jobs": [
        throttle("t", "busy", 1_000, 251),
        throttle("x", "busy", 1_000, u64::MAX),
        throttle("m", "busy", u64::MAX, 1 << 62),
        throttle("q", "calm", 1_000, 250),
        throttle("n", "calm", u64::MAX, (1 << 62) - 1),
    ]}));
    let signals = detect(&shown, &[]);
    let signals = of(&signals, "throttling");
    assert_eq!(signals.len(), 1);
    assert_eq!(signals[0].domain, Domain::Host);
    assert!(
        signals[0].title.starts_with("3 attempt(s)"),
        "{}",
        signals[0].title
    );
    assert!(signals[0].detail.ends_with("profiles busy"));
    let calm = snapshot(json!({"jobs": [job("c", "calm", 0, "pass", None)]}));
    assert!(!detectors(&detect(&calm, &[])).contains(&"throttling"));
}

#[test]
fn a_thousand_retained_probes_raise_an_info_and_fewer_do_not() {
    let many = snapshot(json!({"probes": 1000}));
    assert!(detectors(&detect(&many, &[])).contains(&"probes"));
    let few = snapshot(json!({"probes": 999}));
    assert!(!detectors(&detect(&few, &[])).contains(&"probes"));
}

#[test]
fn a_projection_past_u64_or_against_a_future_sample_raises_no_warning() {
    let shown = snapshot(json!({"observed_ms": 1u64 << 24, "space": space_facts(1 << 40)}));
    let past = Sample {
        observed_ms: 0,
        free_bytes: Some((1 << 40) + 1),
        ..Sample::default()
    };
    assert!(!detectors(&detect(&shown, std::slice::from_ref(&past))).contains(&"space"));
    let future = Sample {
        observed_ms: u64::MAX,
        free_bytes: Some(u64::MAX),
        ..Sample::default()
    };
    assert!(!detectors(&detect(&shown, &[past, future])).contains(&"space"));
}

#[test]
fn signal_keys_ignore_subject_order_and_change_with_the_subjects_and_detector() {
    let signal = |detector: &'static str, subjects: &[&str]| Signal {
        severity: Severity::Info,
        domain: Domain::Host,
        detector,
        title: String::new(),
        detail: String::new(),
        subjects: subjects
            .iter()
            .map(|subject| (*subject).to_owned())
            .collect(),
        group: None,
    };
    let keyed = |subjects: &[&str]| signal("space", subjects);
    assert_eq!(keyed(&["a", "b"]).key(), keyed(&["b", "a"]).key());
    assert_ne!(keyed(&["a", "b"]).key(), keyed(&["a", "c"]).key());
    assert_eq!(keyed(&[]).key(), "space:cbf29ce484222325");
    assert_ne!(keyed(&["a\nb"]).key(), keyed(&["a", "b"]).key());
    assert_ne!(keyed(&[]).key(), keyed(&[""]).key());
    assert_eq!(signal("probes", &[]).key(), "probes:cbf29ce484222325");
}

#[test]
fn lists_name_six_items_then_print_the_total() {
    assert_eq!(list(Vec::<u64>::new()), "");
    assert_eq!(list(1..=6), "1, 2, 3, 4, 5, 6");
    assert_eq!(list(1..=7), "1, 2, 3, 4, 5, 6, ... (7 total)");
}

#[test]
fn durations_and_sizes_print_in_the_largest_whole_unit() {
    assert_eq!(duration(5_150), "5.1s");
    assert_eq!(duration(125_000), "2m05s");
    assert_eq!(duration(3_660_000), "1h01m");
    assert_eq!(duration(90_000_000), "1d01h");
    assert_eq!(bytes(512), "512 B");
    assert_eq!(bytes(119 << 20), "119.0 MiB");
}
