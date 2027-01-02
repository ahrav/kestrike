//! The order of a sweep's and a fuzz run's argument checks and their
//! search for a cgroup root, and the result of a scoped command's end.

use super::*;
use crate::store::fixture::Case;

/// The sweep arguments `line` holds beside a root, an archive and the
/// campaign `host`.
fn swept(case: &Case, line: &[(&str, &str)]) -> Result<serde_json::Value, Error> {
    let mut words: Vec<OsString> = Vec::new();
    for (key, value) in [
        ("--root", case.root.join("sweep").into_os_string()),
        ("--archive", case.root.join("archive").into_os_string()),
        ("--campaign", "host".into()),
    ] {
        words.extend([key.into(), value]);
    }
    for (key, value) in line {
        words.extend([key.into(), value.into()]);
    }
    sweep_campaign("sweep", &Args::parse("sweep", &words)?)
}

/// A sweep checks the ranges of its arguments before it looks for a cgroup
/// root, so a refused one is a rejection whether or not a root is named
/// and on a host that can start no scope: zero workers here.
#[test]
fn a_sweep_with_no_workers_is_rejected_before_a_cgroup_root_is_sought() {
    let case = Case::new();
    let swept = swept(&case, &[("--profiles", "upload"), ("--workers", "0")]);
    assert!(
        matches!(&swept, Err(Error::Rejected(reason)) if reason.contains("1 to 1024 workers")),
        "{swept:?}"
    );
}

/// A fuzz run checks its ranges and the bytes of its root and archive
/// paths before it looks for a cgroup root, so each refusal is a
/// rejection on a host that can start no scope, with the root unmade: no
/// `--for`, a value one past either end of each range, and a root path
/// with a space, which the merge's shell line would split. The spaced
/// root carries a `--scope` value the cgroup search refuses with its own
/// reason, so the byte check is seen to come first on any host. Each
/// range's two ends pass the checks and meet that `--scope` refusal.
#[test]
fn a_fuzz_run_refuses_its_arguments_before_a_cgroup_root_is_sought() {
    let case = Case::new();
    let seconds = "it takes 1 to 2147483647 seconds";
    let workers = "it takes 1 to 1024 workers";
    let processes = "it takes 1 to 4194304 processes";
    for (name, line, reason) in [
        ("fuzz", vec![], "missing --for"),
        (
            "fuzz",
            vec!["--for", "0"],
            "--for 0 is refused: it takes 1 to 2147483647 seconds",
        ),
        ("fuzz", vec!["--for", "2147483648"], seconds),
        (
            "fuzz",
            vec!["--for", "60", "--workers", "0"],
            "--workers 0 is refused: it takes 1 to 1024 workers",
        ),
        ("fuzz", vec!["--for", "60", "--workers", "1025"], workers),
        (
            "fuzz",
            vec!["--for", "60", "--memory", "0"],
            "--memory 0 is refused: it takes 1 byte or more",
        ),
        (
            "fuzz",
            vec!["--for", "60", "--processes", "0"],
            "--processes 0 is refused: it takes 1 to 4194304 processes",
        ),
        (
            "fuzz",
            vec!["--for", "60", "--processes", "4194305"],
            processes,
        ),
        (
            "fuzz root",
            vec!["--for", "60", "--scope", "elsewhere"],
            "A-Za-z0-9/._=,-",
        ),
        (
            "fuzz",
            vec![
                "--for",
                "1",
                "--workers",
                "1",
                "--memory",
                "1",
                "--processes",
                "1",
                "--scope",
                "elsewhere",
            ],
            "--scope takes the value own",
        ),
        (
            "fuzz",
            vec![
                "--for",
                "2147483647",
                "--workers",
                "1024",
                "--processes",
                "4194304",
                "--scope",
                "elsewhere",
            ],
            "--scope takes the value own",
        ),
    ] {
        let root = case.root.join(name);
        let mut words: Vec<OsString> = vec![
            "--root".into(),
            root.clone().into_os_string(),
            "--archive".into(),
            case.root.join("archive").into_os_string(),
        ];
        words.extend(line.into_iter().map(OsString::from));
        let ran = fuzz_campaign("fuzz", &Args::parse("fuzz", &words).unwrap());
        assert!(
            matches!(&ran, Err(Error::Rejected(found)) if found.contains(reason)),
            "{reason}: {ran:?}"
        );
        assert!(!root.exists(), "{reason}");
    }
}

/// A fuzz run whose control was missed has the exit 1 verdict, as has
/// the recorded exit 1 of a scoped one, and a scoped fuzz run's exit 1 is
/// that verdict only beside the record its run wrote for this command's
/// token. Every other ending of a run is a success.
#[test]
fn a_fuzz_run_has_a_verdict_for_a_missed_control() {
    use serde_json::json;
    use std::os::unix::process::ExitStatusExt;

    let missed = json!({"run": 3, "ending": "control missed"});
    assert!(is_verdict("fuzz", &missed) && is_verdict("fuzz", &json!({"exit": 1})));
    assert!(!is_verdict("fuzz-status", &missed));
    // The command's output carries the verdict the exit code is read from.
    assert!(matches!(output("fuzz", missed.clone()), Output::Verdict(_)));
    for command in ["fuzz-status", "confirm"] {
        let plain = output(command, missed.clone());
        assert!(matches!(plain, Output::Value(_)), "{command}");
    }
    for ending in ["deadline", "signal", "failed workers", "key table full"] {
        assert!(!is_verdict("fuzz", &json!({"ending": ending})), "{ending}");
    }
    let case = Case::new();
    let token = OsString::from("7-11");
    let ended = || scoped("fuzz", ExitStatus::from_raw(1 << 8), &case.root, &token);
    // A scoped run records its verdict for its token alone and for a
    // missed control alone.
    record(
        "fuzz",
        &case.root,
        Some(&token),
        &json!({"ending": "deadline"}),
    )
    .unwrap();
    record("fuzz", &case.root, None, &missed).unwrap();
    assert!(matches!(ended(), Err(Error::Held(_))));
    record("fuzz", &case.root, Some(&token), &missed).unwrap();
    assert_eq!(ended().unwrap(), json!({"exit": 1}));
    // A fuzz run refuses a token given without `--scope`, as a sweep does.
    let words: Vec<OsString> = [
        "--root",
        "/r",
        "--archive",
        "/a",
        "--for",
        "9",
        "--verdict",
        "7-11",
    ]
    .map(OsString::from)
    .to_vec();
    let refused = fuzz_campaign("fuzz", &Args::parse("fuzz", &words).unwrap());
    assert!(
        matches!(&refused, Err(Error::Rejected(reason)) if reason.contains("--verdict")),
        "{refused:?}"
    );
}

/// `fuzz-status` on a root no run has written is a rejection, and it
/// leaves the absent root unmade.
#[test]
fn the_status_of_a_root_without_a_run_is_rejected() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    let words: Vec<OsString> = vec!["--root".into(), root.clone().into_os_string()];
    let status = fuzz_campaign("fuzz-status", &Args::parse("fuzz-status", &words).unwrap());
    assert!(
        matches!(&status, Err(Error::Rejected(reason)) if reason.contains("no fuzz run")),
        "{status:?}"
    );
    assert!(!root.exists());
}

/// A count or a profile name the sweep refuses without its archive is
/// rejected before a scope is made for a sweep with no cgroup root: a
/// `root` count and a profile name that is a path here.
#[test]
fn a_sweep_admission_would_refuse_is_rejected_before_a_scope_is_made() {
    let case = Case::new();
    for line in [
        [("--profiles", "upload"), ("--set", "root=1")],
        [("--profiles", "a/b"), ("--set", "turns=64")],
    ] {
        let swept = swept(&case, &line);
        assert!(matches!(&swept, Err(Error::Rejected(_))), "{swept:?}");
    }
}

/// `systemd-run` exits 1 also when it starts no scope, so a scoped
/// `sweep`'s exit 1 is a verdict only when its run recorded it for this
/// command's token. A scoped `confirm` that exits 1 is a hold, and so is
/// a scoped `sweep` whose root holds no verdict or the verdict of a run
/// another command named. Every other end is the one
/// [`scope::ended`](super::super::scope::ended) gives it.
#[test]
fn a_scoped_sweeps_exit_1_is_a_verdict_only_beside_its_record() {
    use std::os::unix::process::ExitStatusExt;

    let case = Case::new();
    let exited = |code: i32| ExitStatus::from_raw(code << 8);
    let token = OsString::from("7-11");
    let scoped = |command: &str, status| scoped(command, status, &case.root, &token);
    let held = |command: &str| matches!(scoped(command, exited(1)), Err(Error::Held(_)));
    assert_eq!(
        scoped("sweep", exited(0)).unwrap(),
        serde_json::json!({"exit": 0})
    );
    assert!(matches!(
        scoped("sweep", exited(2)),
        Err(Error::Rejected(_))
    ));
    assert!(held("sweep") && held("confirm"));
    let record = |token: &str| {
        super::super::scope::record_verdict(&case.root, &OsString::from(token)).unwrap();
    };
    record("7-12");
    assert!(held("sweep") && held("confirm"));
    // The verdict of another command's run, recorded after this one's,
    // leaves this one's in place.
    record("7-11");
    record("7-13");
    assert!(held("confirm"));
    assert_eq!(
        scoped("sweep", exited(1)).unwrap(),
        serde_json::json!({"exit": 1})
    );
    // The command that read its verdict removed it.
    assert!(held("sweep"));
}

/// `sweep-status` and `confirm` can read the totals even when `sweep`
/// issues a verdict for an alarm or a profile with zero passes.
#[test]
fn a_sweep_has_a_verdict_for_an_alarm_or_a_profile_with_no_pass() {
    use serde_json::json;

    let no_pass = json!({"runs": 64, "no_pass": ["upload"]});
    let alarm = json!({"runs": 64, "alarm": "1 control runs were missed"});
    for value in [&no_pass, &alarm, &json!({"exit": 1})] {
        assert!(is_verdict("sweep", value), "{value}");
        assert!(!is_verdict("sweep-status", value), "{value}");
        assert!(!is_verdict("confirm", value), "{value}");
    }
    for value in [json!({"runs": 64}), json!({"exit": 0}), json!(null)] {
        assert!(!is_verdict("sweep", &value), "{value}");
    }
}

#[test]
fn a_sweep_prints_totals_that_report_unlisted_uncaught_texts_as_a_value() {
    let reported = serde_json::json!({
        "runs": 64,
        "unlisted_uncaught": {"boundary": ["an unexpected binding"]},
    });
    assert!(!is_verdict("sweep", &reported));
    assert!(matches!(output("sweep", reported), Output::Value(_)));
}

/// A status read preserves access to totals that caused a sweep verdict.
#[test]
fn a_sweep_has_a_verdict_for_an_unreached_event() {
    let totals = serde_json::json!({"unreached": {"cluster-pressure": ["misses"]}});
    assert!(is_verdict("sweep", &totals));
    assert!(!is_verdict("sweep-status", &totals));
}

/// A sweep whose totals list a planned crash window under `no_window`
/// has a verdict, prints them as one and exits 1; `sweep-status` prints
/// the same totals as a value and exits 0. `windows_missing` alone is no
/// verdict, and a sweep that prints it exits 0.
#[test]
fn a_sweep_has_a_verdict_for_a_planned_window_at_zero() {
    use crate::exit::Exit;

    let code = |printed: Output| Exit::Supervisor(printed.exit()).code();
    let totals = serde_json::json!({
        "windows_missing": {"recovery-512": ["b"]},
        "no_window": {"recovery-512": ["b"]},
    });
    assert!(is_verdict("sweep", &totals));
    assert!(!is_verdict("sweep-status", &totals));
    assert!(
        matches!(output("sweep", totals.clone()), Output::Verdict(printed) if printed == totals)
    );
    assert!(
        matches!(output("sweep-status", totals.clone()), Output::Value(printed) if printed == totals)
    );
    assert_eq!(code(output("sweep", totals.clone())), 1);
    assert_eq!(code(output("sweep-status", totals)), 0);
    let diagnostic = serde_json::json!({"windows_missing": {"recovery-512": ["b"]}});
    assert!(!is_verdict("sweep", &diagnostic));
    assert!(matches!(
        output("sweep", diagnostic.clone()),
        Output::Value(_)
    ));
    assert_eq!(code(output("sweep", diagnostic)), 0);
}

/// Recording needs both the command's token and verdict totals. The outer
/// command consumes the matching record once to distinguish exit 1 from a hold.
#[test]
fn a_scoped_sweep_records_the_verdict_of_its_totals() {
    use serde_json::json;
    use std::os::unix::process::ExitStatusExt;

    let case = Case::new();
    let token = OsString::from("7-11");
    let ended = || scoped("sweep", ExitStatus::from_raw(1 << 8), &case.root, &token);
    let no_pass = json!({"runs": 64, "no_pass": ["upload"]});
    let alarm = json!({"runs": 64, "alarm": "1 control runs were missed"});
    record("sweep", &case.root, Some(&token), &json!({"runs": 64})).unwrap();
    assert!(matches!(ended(), Err(Error::Held(_))));
    for totals in [
        &no_pass,
        &alarm,
        &json!({"unreached": {"cluster-pressure": ["misses"]}}),
        &json!({"no_window": {"recovery-512": ["b"]}}),
    ] {
        record("sweep", &case.root, None, totals).unwrap();
        assert!(matches!(ended(), Err(Error::Held(_))), "{totals}");
        record("sweep", &case.root, Some(&token), totals).unwrap();
        assert_eq!(ended().unwrap(), json!({"exit": 1}), "{totals}");
        assert!(matches!(ended(), Err(Error::Held(_))), "{totals}");
    }
}

/// A process limit past the largest a cgroup takes is a refused argument,
/// as it is for a supervised attempt, so the sweep exits as a rejection
/// before it claims its root or makes a scope.
#[test]
fn a_sweep_with_a_process_limit_past_the_cgroup_bound_is_rejected() {
    let case = Case::new();
    let swept = swept(
        &case,
        &[("--profiles", "upload"), ("--processes", "4194305")],
    );
    assert!(
        matches!(&swept, Err(Error::Rejected(reason)) if reason.contains("4194304 processes")),
        "{swept:?}"
    );
    assert!(!case.root.join("sweep").exists());
}

/// A `--scope` value other than `own` is refused: the option marks the
/// run a sweep makes of itself inside a scope, and names nothing else.
#[test]
fn a_scope_value_other_than_own_is_rejected() {
    let case = Case::new();
    let swept = swept(&case, &[("--profiles", "upload"), ("--scope", "other")]);
    assert!(
        matches!(&swept, Err(Error::Rejected(reason)) if reason.contains("--scope")),
        "{swept:?}"
    );
    assert!(!case.root.join("sweep").exists());
}

/// `--verdict` names the record of a scoped run's verdict, so a sweep
/// refuses one given without `--scope`, and one that is no token: a file
/// name of the root is made from it.
#[test]
fn a_verdict_token_is_rejected_outside_a_scoped_sweep_or_malformed() {
    let case = Case::new();
    for line in [
        vec![("--profiles", "upload"), ("--verdict", "7-11")],
        vec![
            ("--profiles", "upload"),
            ("--scope", "own"),
            ("--verdict", "../7"),
        ],
    ] {
        let swept = swept(&case, &line);
        assert!(
            matches!(&swept, Err(Error::Rejected(reason)) if reason.contains("--verdict")),
            "{swept:?}"
        );
    }
    assert!(!case.root.join("sweep").exists());
}

#[test]
fn sweep_status_prints_the_summary_lines_under_its_flag_alone() {
    let case = Case::new();
    let upload = serde_json::json!({
        "next": 5, "runs": 5, "pass": 5, "uncredited": {}, "suspects": 0,
        "replays": 0, "turns": 0, "operations": 0, "decisions": 0,
        "faults_delivered": 0, "active_us": 0, "skipped_s": 0, "skipped_us": 0,
        "busy_us": 0, "history": false,
    });
    let progress = serde_json::json!({
        "build": "b".repeat(64), "campaign": "host", "counts": {}, "archive": "kept",
        "profiles": {"upload": upload}, "elapsed_ms": 7000,
    });
    let bytes = serde_json::to_vec(&progress).unwrap();
    crate::store::replace_host(&case.root.join("sweep.json"), &bytes).unwrap();
    let words = |root: &Path, rest: &[&str]| {
        let mut words: Vec<OsString> = vec!["--root".into(), root.into()];
        words.extend(rest.iter().map(OsString::from));
        words
    };
    assert!(matches!(
        execute("sweep-status", &words(&case.root, &[])),
        Ok(Output::Value(status)) if status["runs"] == 5
    ));
    let Ok(Output::Lines(text)) = execute("sweep-status", &words(&case.root, &["--summary"]))
    else {
        panic!("the flag prints lines");
    };
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines[..3],
        [
            "root: campaign \"host\", counts none, 5 runs in 7 s, 0 replays",
            "verdict keys: none",
            "suspects: 0, 0 new, 0 under known rows",
        ]
    );
    assert!(matches!(
        execute("sweep-status", &words(&case.root, &["--summary", "--summary"])),
        Err(Error::Rejected(reason)) if reason == "repeated --summary"
    ));
    assert!(matches!(
        execute("sweep-status", &words(&case.state, &["--summary"])),
        Err(Error::Rejected(reason)) if reason == "the root holds no sweep"
    ));
    assert!(matches!(
        execute("sweep", &words(&case.root, &["--summary"])),
        Err(Error::Rejected(reason)) if reason == "each option requires a value"
    ));
}

/// The option keys each command's parser takes, written out by hand from
/// the commands' own descriptions; `corpus` is its two forms.
const TABLE: [(&str, &[&str]); 17] = [
    (
        "admit",
        &[
            "--target",
            "--suffixes",
            "--siblings",
            "--explore",
            "--state",
            "--archive",
            "--profile",
            "--campaign",
            "--run",
            "--attempts",
            "--watchdog",
            "--cgroup-root",
            "--set",
        ],
    ),
    ("configure", &["--state", "--set"]),
    ("show", &["--state"]),
    ("status", &["--state"]),
    (
        "dispatch",
        &[
            "--state",
            "--archive",
            "--cgroup-root",
            "--for",
            "--max-attempts",
            "--poll",
            "--kill-wait",
        ],
    ),
    ("findings", &["--state"]),
    (
        "dispose",
        &["--state", "--finding", "--disposition", "--evidence"],
    ),
    (
        "triage",
        &[
            "--state",
            "--from-run",
            "--step",
            "--archive",
            "--cgroup-root",
        ],
    ),
    (
        "calibrate",
        &[
            "--state",
            "--archive",
            "--profile",
            "--run",
            "--watchdog",
            "--cgroup-root",
            "--set",
        ],
    ),
    ("report", &["--state"]),
    (
        "corpus",
        &[
            "--state",
            "--archive",
            "--bundle",
            "--milestone",
            "--cgroup-root",
            "--asset",
        ],
    ),
    ("collect", &["--state", "--dry-run"]),
    (
        "sweep",
        &[
            "--root",
            "--archive",
            "--campaign",
            "--profiles",
            "--workers",
            "--batch",
            "--wall",
            "--for",
            "--memory",
            "--processes",
            "--cgroup-root",
            "--scope",
            "--verdict",
            "--set",
        ],
    ),
    ("sweep-status", &["--root", "--summary"]),
    (
        "confirm",
        &["--root", "--archive", "--slots", "--cgroup-root", "--scope"],
    ),
    (
        "fuzz",
        &[
            "--root",
            "--archive",
            "--for",
            "--workers",
            "--memory",
            "--processes",
            "--cgroup-root",
            "--scope",
            "--verdict",
        ],
    ),
    ("fuzz-status", &["--root"]),
];

/// The words of `text` that open with `--`, each cut at its first
/// character that no option key holds.
fn named(text: &str) -> std::collections::BTreeSet<&str> {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .filter(|word| word.starts_with("--"))
        .collect()
}

/// `<command> --help` alone exits 0 for each of the 17 commands, the
/// parser's table holds exactly the keys written out above, and the usage
/// line of a command names each key of that table with what it takes.
#[test]
fn each_command_answers_help_and_names_each_key_of_its_table() {
    use super::super::usage::line;
    use std::collections::BTreeSet;
    let asked = ["--help".into()];
    for (command, keys) in TABLE {
        assert_eq!(run(command, &asked), Supervisor::Success, "{command}");
        let forms: &[&str] = match command {
            "corpus" => &["corpus-add", "corpus-remove"],
            command => &[command],
        };
        let mut parsed = BTreeSet::new();
        for form in forms {
            let table = Args::keys(form).expect("the form has a table");
            parsed.extend(table.iter().copied());
            let usage = line(form, table);
            assert!(
                usage.starts_with(&format!("usage: campaign {form} --")),
                "{usage}"
            );
            assert_eq!(named(&usage), table.iter().copied().collect(), "{usage}");
        }
        assert_eq!(parsed, keys.iter().copied().collect(), "{command}");
        for more in [&["--help", "--help"][..], &["--help", "1"], &[]] {
            let words: Vec<OsString> = more.iter().map(OsString::from).collect();
            assert_eq!(run(command, &words), Supervisor::Rejected, "{command}");
        }
    }
    for (command, usage) in [
        ("collect", "usage: campaign collect --state VALUE --dry-run"),
        (
            "configure",
            "usage: campaign configure --state VALUE --set KEY=COUNT",
        ),
        (
            "sweep-status",
            "usage: campaign sweep-status --root VALUE --summary",
        ),
    ] {
        assert_eq!(line(command, Args::keys(command).unwrap()), usage);
    }
    assert!(Args::keys("corpus").is_none() && Args::keys("sim").is_none());
}

/// The command list names each of the 17 commands once.
#[test]
fn the_command_list_names_each_command() {
    let list = super::super::usage::COMMANDS;
    let words: Vec<&str> = list.split_whitespace().collect();
    for (command, _) in TABLE {
        assert_eq!(
            words.iter().filter(|word| **word == command).count(),
            1,
            "{command}: {list}"
        );
    }
}

/// Each of a sweep's six range conditions refuses alone, with a line that
/// names its option and the value given, and the sweep's root stays unmade.
#[test]
fn each_sweep_range_refuses_alone_and_names_its_option_and_value() {
    let case = Case::new();
    for (line, reason) in [
        (
            [("--profiles", "upload,,get"), ("--workers", "1")],
            "--profiles upload,,get is refused: it takes profile names with no empty name",
        ),
        (
            [("--profiles", "upload"), ("--workers", "0")],
            "--workers 0 is refused: it takes 1 to 1024 workers",
        ),
        (
            [("--profiles", "upload"), ("--workers", "1025")],
            "--workers 1025 is refused: it takes 1 to 1024 workers",
        ),
        (
            [("--profiles", "upload"), ("--batch", "0")],
            "--batch 0 is refused: it takes more than 0 seconds",
        ),
        (
            [("--profiles", "upload"), ("--wall", "0.0")],
            "--wall 0.0 is refused: it takes more than 0 seconds",
        ),
        (
            [("--profiles", "upload"), ("--memory", "0")],
            "--memory 0 is refused: it takes 1 byte or more",
        ),
        (
            [("--profiles", "upload"), ("--processes", "0")],
            "--processes 0 is refused: it takes 1 to 4194304 processes",
        ),
        (
            [("--profiles", "upload"), ("--processes", "4194305")],
            "--processes 4194305 is refused: it takes 1 to 4194304 processes",
        ),
    ] {
        let swept = swept(&case, &line);
        assert!(
            matches!(&swept, Err(Error::Rejected(found)) if found == reason),
            "{reason}: {swept:?}"
        );
        assert!(!case.root.join("sweep").exists(), "{reason}");
    }
}

/// `--set root=N` is refused where the settings are read, so `sweep`,
/// `admit`, `calibrate` and `configure` each refuse it with one line that
/// names `root`, and none makes its state or its root.
#[test]
fn a_root_setting_is_refused_in_the_same_words_by_each_command_that_takes_settings() {
    let case = Case::new();
    let absent = case.root.join("absent");
    let path = absent.to_str().unwrap();
    let reason = "--set root=1 is refused: a run's root is its seed, which admission derives";
    for (command, line) in [
        (
            "sweep",
            vec![
                "--root",
                path,
                "--archive",
                "/absent",
                "--campaign",
                "host",
                "--profiles",
                "upload",
            ],
        ),
        (
            "admit",
            vec![
                "--state",
                path,
                "--archive",
                "/absent",
                "--campaign",
                "host",
                "--profile",
                "upload",
            ],
        ),
        (
            "calibrate",
            vec![
                "--state",
                path,
                "--archive",
                "/absent",
                "--profile",
                "upload",
            ],
        ),
        ("configure", vec!["--state", path]),
    ] {
        let mut words: Vec<OsString> = line.into_iter().map(OsString::from).collect();
        words.extend(["--set".into(), "root=1".into()]);
        let ran = execute(command, &words);
        assert!(
            matches!(&ran, Err(Error::Rejected(found)) if found == reason),
            "{command}: {:?}",
            ran.as_ref().err()
        );
        assert!(!absent.exists(), "{command}");
    }
}

/// A held `dispatch` says to raise `backlog`, and `configure` is given that
/// key alone, then the whole map with one key misspelt, one corpus limit
/// alone, two unknown keys or a `backlog` of zero. The map that `show` prints
/// stays as it was. Rejects a sentence that names no key, keys filled in from
/// the old map, and a zero that reads as a key which is missing.
#[test]
fn configure_names_each_key_that_is_missing_or_not_known() {
    let case = Case::new();
    let state = case.root.join("configured");
    let whole = [
        "slots=1",
        "reserve_slots=1",
        "cores=4",
        "memory=8589934592",
        "tree_memory=2147483648",
        "cpu=10",
        "wall=900",
        "processes=256",
        "attempt_output=65536",
        "attempt_inodes=1000",
        "artifact_bytes=68719476736",
        "artifact_inodes=1000000",
        "retained_builds=1",
    ];
    let configure = |settings: &[&str]| {
        let mut words: Vec<OsString> = vec!["--state".into(), state.clone().into()];
        for setting in settings {
            words.extend(["--set".into(), setting.into()]);
        }
        execute("configure", &words)
    };
    let shown = || match execute("show", &["--state".into(), state.clone().into()]) {
        Ok(Output::Value(shown)) => shown["config"]["verified"]["config"].clone(),
        _ => panic!("the configured state is shown"),
    };
    assert!(configure(&[&whole[..], &["backlog=100"]].concat()).is_ok());
    let present = shown();
    assert_eq!(present["backlog"], 100);
    for (settings, faults) in [
        (
            vec!["backlog=200"],
            "lacks slots, reserve_slots, cores, memory, cpu, tree_memory, attempt_output, \
             attempt_inodes, wall, processes, artifact_bytes, artifact_inodes, retained_builds;",
        ),
        (
            [&whole[..], &["backlogs=200"]].concat(),
            "lacks backlog; has no key backlogs;",
        ),
        (
            [&whole[..], &["backlog=200", "corpus_count=1"]].concat(),
            "lacks corpus_bytes;",
        ),
        (
            [&whole[..], &["backlog=200", "corpus_bytes=1"]].concat(),
            "lacks corpus_count;",
        ),
        (
            [&whole[..], &["backlog=200", "burst=1", "depth=1"]].concat(),
            "has no key burst, depth;",
        ),
    ] {
        let line = format!(
            "configuration {faults} configure replaces the whole map, and campaign show prints \
             the present one at config.verified.config"
        );
        let refused = configure(&settings).err();
        assert!(
            matches!(&refused, Some(Error::Rejected(found)) if *found == line),
            "{line}: {refused:?}"
        );
        assert_eq!(shown(), present);
    }
    let refused = configure(&[&whole[..], &["backlog=0"]].concat()).err();
    let line = "configuration requires every positive dispatch setting and paired corpus limits";
    assert!(
        matches!(&refused, Some(Error::Rejected(found)) if found == line),
        "{line}: {refused:?}"
    );
    assert_eq!(shown(), present);
}

/// The words and the command of the step of the guide that configures a state.
fn setup_step() -> (String, &'static str) {
    let guide = include_str!("../../README.md");
    let (_, step) = guide
        .split_once("\n3. **Configure capacity.**")
        .expect("the guide configures a state");
    let (words, block) = step.split_once("```sh\n").expect("the step has a command");
    let (block, _) = block.split_once("```").expect("the command ends");
    let words = words.split_whitespace().collect::<Vec<_>>();
    (words.join(" "), block)
}

/// The setup block of the guide gives the required keys alone, and `configure`
/// replaces the whole map, so a state that holds the two corpus limits loses
/// them where the block runs again. The words ahead of the block say what is
/// required, and what to carry on. Rejects words that name no present map, ones
/// that leave the optional pair out or except it, ones that do not say to change
/// one setting alone, and a count of the required settings that is not the block's.
#[test]
fn the_guide_s_setup_step_carries_the_optional_pair_of_a_state_that_stands() {
    let (words, block) = setup_step();
    assert!(block.contains("campaign configure") && !block.contains("corpus_"));
    let (_, standing) = words
        .split_once("for a state that stands, ")
        .expect("the step speaks of a state that stands");
    for named in [
        "`campaign show` prints at `config.verified.config`",
        "carry every setting on",
        "`corpus_count`",
        "`corpus_bytes`",
    ] {
        assert!(standing.contains(named), "lacks {named}: {standing}");
    }
    let whole = "take the verified map that `campaign show` prints at `config.verified.config`, \
                 carry every setting on, the optional `corpus_count` and `corpus_bytes` with them \
                 where it holds the two, and change the one that is meant.";
    assert_eq!(standing.trim_end(), whole);
    let required = "The fourteen settings of the command below are required, `corpus_count` and \
                    `corpus_bytes` go together or not at all, and each value is positive.";
    assert!(words.starts_with(required), "{words}");
    assert_eq!(block.matches("--set ").count(), 14);
}

/// The guide says which budgets a configuration has to pass. Worked by hand for
/// the command's two shares of 64 MiB of output and 1,000 inodes, with 15 MiB and
/// 17 inodes of records each: 2 x (2 x 64 + 15) is 286 MiB, and 2 x (2 x 1,000 +
/// 17) is 4,034 inodes. Rejects a guide with another charge, a budget that equals
/// its charge and installs, and one that leaves the corpus's reservation out.
#[test]
fn the_guide_s_setup_step_gives_the_budgets_that_a_configuration_has_to_pass() {
    use crate::record::{Configuration, Text};
    let (words, block) = setup_step();
    let charged = "the two shares of the command charge 286 MiB and 4,034 inodes";
    assert!(words.contains(charged), "{words}");
    let given = block.split_whitespace().filter_map(|word| {
        let (key, value) = word.split_once('=')?;
        value.parse::<u64>().ok().map(|value| (key, value))
    });
    let given: Vec<_> = given.collect();
    assert_eq!(given.len(), 14);
    let (bytes, inodes) = (286 << 20, 4_034);
    let corpus = [("corpus_count", 1), ("corpus_bytes", 1_000)];
    for (changed, installs) in [
        (vec![], true),
        (vec![("cores", 2), ("memory", 4 << 30)], true),
        (vec![("cores", 1)], false),
        (vec![("memory", (4 << 30) - 1)], false),
        (vec![("artifact_bytes", bytes)], false),
        (vec![("artifact_bytes", bytes + 1)], true),
        (vec![("artifact_inodes", inodes)], false),
        (vec![("artifact_inodes", inodes + 1)], true),
        (
            [&corpus[..], &[("artifact_bytes", bytes + 1_000)]].concat(),
            false,
        ),
        (
            [&corpus[..], &[("artifact_bytes", bytes + 1_001)]].concat(),
            true,
        ),
    ] {
        let settings = given.iter().chain(&changed);
        let settings = settings.map(|&(key, value)| (Text::new(key).unwrap(), value));
        let installed = Configuration::new(settings.collect());
        assert_eq!(installed.is_ok(), installs, "{changed:?}: {installed:?}");
    }
}

/// A sweep whose totals carry a verdict exits 1 where its standard output
/// takes no bytes, and the stream is still named; totals with no verdict
/// exit 4 there. The line holds none of the words the simulation host's
/// runner reads from a `confirm`'s standard error.
#[test]
fn a_sweep_with_a_verdict_keeps_exit_1_where_its_output_cannot_be_written() {
    use crate::exit::Exit;
    use crate::output::tests::Full;
    let line = "campaign: standard output: No space left on device (os error 28)";
    for (totals, whole, unwritten) in [
        (
            serde_json::json!({"runs": 9, "alarm": "1 control runs were missed"}),
            1,
            1,
        ),
        (serde_json::json!({"runs": 9, "no_pass": ["upload"]}), 1, 1),
        (serde_json::json!({"runs": 9}), 0, 4),
    ] {
        let output = output("sweep", totals);
        let exit = Exit::Supervisor(output.exit());
        assert_eq!(exit.code(), whole);

        let told = crate::output::Told::new();
        let mut out = Vec::new();
        told.write(&mut out, |out| written(&output, out));
        assert!(out.ends_with(b"}\n"));
        assert_eq!(told.line(), None);

        told.write(&mut Full, |out| written(&output, out));
        assert_eq!(told.line(), Some(line));
        assert_eq!(exit.unwritten().code(), unwritten);
    }
    assert!(!line.contains(sim_host::runner::OMITTED_REFUSALS));
    assert!(!sim_host::runner::is_backlog_hold(line));
}
