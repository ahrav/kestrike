use std::ffi::{OsStr, OsString};
use std::process::{Command, Stdio};

use crate::hook::guard::CHAOS_RECORD;
use crate::hook::members::{Members, link_inputs, verus_sources};
use crate::hook::reads::spans;
use crate::hook::table::{Check, Held, LAUNCHER, ORDER, checks_for};
use crate::hook::{Plan, account_number, host_value, ignored_tests, record_values, shown};
use crate::restart::{Start, started_again};
use crate::rust_text::FUNCTION;
use crate::text::Text;

#[cfg(target_os = "linux")]
#[test]
fn an_absent_chaos_digest_list_refuses_the_push_before_its_checks() {
    const ROLE: &str = "KESTRIKE_HOOK_MISSING_DIGEST";
    const LIBRARY: &str = "KESTRIKE_HOOK_TEST_MISSING_LIBRARY";
    if let Some(place) = started_again(ROLE) {
        let missing = match std::env::var(LIBRARY).unwrap().as_str() {
            "harness" => crate::hook::table::digest_inputs("absent-harness", "chaos_judges"),
            "judges" => crate::hook::table::digest_inputs("chaos_harness", "absent-judges"),
            _ => panic!("unknown missing library"),
        };
        assert!(missing.is_err());
        crate::hook::table::SHARED_INPUTS
            .set(missing)
            .expect("a fresh hook process");
        std::process::exit(i32::from(crate::tools::pre_push_checks::run(&place, &[])));
    }
    for missing in ["harness", "judges"] {
        let mut command = Command::new(std::env::current_exe().expect("the test executable"));
        command
            .args([
                "--exact",
                "hook::tests::an_absent_chaos_digest_list_refuses_the_push_before_its_checks",
                "--nocapture",
            ])
            .env(LIBRARY, missing)
            .stdin(Stdio::null());
        let start = Start::of(&mut command, ROLE);
        command.env("TMPDIR", start.place());
        let output = crate::restart::bounded(command, std::time::Duration::from_secs(30));
        start.expect_taken();
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        assert_eq!(
            output.stderr,
            format!("pre-push: the build lists no source files for the chaos {missing} digest\n")
                .as_bytes()
        );
    }
}

#[test]
fn each_chaos_digest_input_selects_the_contract_and_judges_individually() {
    let none = Members::default();
    let files = ["chaos_harness", "chaos_judges"].map(|library| {
        let paths = crate::judges::files(library).expect("the build lists the digest inputs");
        assert!(!paths.is_empty());
        paths
    });
    let mut missed = Vec::new();
    for file in files.into_iter().flatten() {
        let path = crate::judges::below_top(file);
        let affected = crate::hook::validator_change(&[&path], &[]).expect("the build inventories");
        let checks = checks_for(
            &[&path],
            Some(&none),
            Some(&none),
            false,
            affected,
            Held::default(),
        );
        for required in [Check::Contract, Check::Judges] {
            if !checks.contains(&required) {
                missed.push(format!("{path}: missing {required:?}"));
            }
        }
    }
    assert!(missed.is_empty(), "{}", missed.join("\n"));
}

/// Each `Check` indexes its `ORDER` row, whose `argv` holds the arguments the hook runs.
#[test]
fn the_rows_hold_the_hooks_checks_in_run_order() {
    let argvs: Vec<&[&str]> = ORDER.iter().map(|row| row.argv).collect();
    let expected: [&[&str]; 13] = [
        &["bash", "scripts/tool.sh", "select-tests", "check"],
        &["bash", "scripts/tool.sh", "verify-receipts", "admit"],
        &["bash", "scripts/tool.sh", "judge-verus", "reconcile"],
        &["bash", "scripts/tool.sh", "model-links", "check"],
        &[
            "cargo",
            "test",
            "--locked",
            "--package",
            "kestrike-tools",
            "--lib",
            "--test",
            "tools",
            "--",
            "links::",
            "model_links::",
        ],
        &[
            "bash",
            "scripts/tool.sh",
            "chaos-validate-contract",
            "chaos/ledger.json",
            "--root",
            ".",
            "--project",
            "chaos/project.yaml",
            "--receipts",
            "chaos/receipts",
            "--check-claim",
            "chaos/READINESS.md",
        ],
        &["bash", "scripts/tool.sh", "chaos-receipt-replay"],
        &[
            "cargo",
            "test",
            "--locked",
            "--package",
            "kestrike-tools",
            "--lib",
            "--",
            "chaos_",
        ],
        &[
            "cargo",
            "test",
            "--locked",
            "--package",
            "kestrike-tools",
            "--lib",
            "--test",
            "tools",
            "--",
            "gameday::",
            "gameday_judge::",
        ],
        &[
            "cargo",
            "test",
            "--locked",
            "--package",
            "kestrike-tools",
            "--test",
            "tools",
            "--",
            "host_stop::",
            "host_stop_checks::",
            "host_stop_controller::",
            "host_stop_support::",
        ],
        &[
            "cargo",
            "test",
            "--locked",
            "--package",
            "kestrike-tools",
            "--test",
            "tools",
            "--",
            "suite_with_selection::",
        ],
        &[
            "cargo",
            "test",
            "--locked",
            "--package",
            "kestrike-tools",
            "--lib",
            "--test",
            "tools",
            "--",
            "tla_check::",
            "judge_tlc::",
            "verify_tlc::",
        ],
        &[
            "cargo",
            "test",
            "--locked",
            "--package",
            "kestrike-tools",
            "--test",
            "tools",
            "--",
            "cell_start_scan::",
        ],
    ];
    assert_eq!(argvs, expected);
    for (at, row) in ORDER.iter().enumerate() {
        assert_eq!(row.check as usize, at);
        assert_eq!(
            row.image,
            matches!(
                row.check,
                Check::SelectTests | Check::Admit | Check::Reconcile | Check::Links | Check::Replay
            ),
            "{:?}",
            row.check
        );
        if row.image {
            let tool = row.argv.strip_prefix(&LAUNCHER[..]);
            assert!(tool.is_some_and(|tool| !tool.is_empty()), "{:?}", row.argv);
        }
    }
}

#[test]
fn a_tip_without_the_inventory_skips_the_selection_check() {
    let none = Members::default();
    let path = ["verification/control-less.json"];
    let unheld = Held {
        select_tests: false,
        ..Held::default()
    };
    let skipped = checks_for(&path, Some(&none), Some(&none), false, false, unheld);
    assert_eq!(skipped, [Check::Admit]);
    let held = checks_for(
        &path,
        Some(&none),
        Some(&none),
        false,
        false,
        Held::default(),
    );
    assert_eq!(held, [Check::SelectTests, Check::Admit]);
}

/// A judge script, the Kani judge's library or a checker's `expected.json` selects the test
/// selection: a name part is word characters, outside ASCII too, or `-`, and the path may end in
/// one line feed; the values are the interpreter's for the hook's pattern.
#[test]
fn a_judge_script_change_runs_selection_checks() {
    let none = Members::default();
    let selects = |path: &str| {
        checks_for(
            &[path],
            Some(&none),
            Some(&none),
            false,
            false,
            Held::default(),
        )
        .contains(&Check::SelectTests)
    };
    for (path, expected) in [
        ("scripts/judge-kani.py", true),
        ("scripts/judge-kani.py\n", true),
        ("scripts/judge-kani.py\n\n", false),
        ("crates/kestrike-tools/src/kani/judge.rs", true),
        ("scripts/judge-caf\u{e9}.py", true),
        ("scripts/judge-\u{663}.py", true),
        ("scripts/judge-.py", false),
        ("scripts/judge--.py", true),
        ("verification/a-b_c/expected.json", true),
        ("verification/a/b/expected.json", false),
        ("scripts/judge-a.b.py", false),
        ("scripts/judge-a b.py", false),
        ("xscripts/judge-a.py", false),
    ] {
        assert_eq!(selects(path), expected, "{path:?}");
    }
}

/// A record path matches whole, with `.` and `[^/]` taking a line feed; the values are the interpreter's
/// for the hook's pattern.
#[test]
fn a_chaos_record_path_matches_whole_with_line_feeds_inside() {
    for (path, expected) in [
        ("chaos/receipts/a.json", true),
        ("chaos/receipts/a\nb.json", true),
        ("chaos/receipts/.json", false),
        ("chaos/receipts/x/y.json", true),
        ("chaos/runs/r/run.json", true),
        ("chaos/runs/r/s/run.json", false),
        ("chaos/runs/a\nb/run.json", true),
        ("chaos/tests/runs/r/run.json", true),
        ("chaos/tests/receipts/x.json", true),
        ("chaos/runs//run.json", false),
        ("chaos/receipts/a.json\n", false),
        ("chaos/runs/r/history.jsonl", false),
    ] {
        assert_eq!(CHAOS_RECORD.is_match(path), expected, "{path:?}");
    }
}

/// Every tracked file named `run.json` under `chaos/runs` and `chaos/tests/runs` has a path the record
/// pattern matches: one directory stands between the root and the file, as in `chaos/runs/r/run.json`.
/// A tracked `chaos/runs/run.json` or `chaos/runs/r/s/run.json` fails the case. The listing ends each
/// path with a NUL, and one that ends inside a path fails the case too.
#[test]
fn every_tracked_run_record_matches_the_record_pattern() {
    let top = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut command = std::process::Command::new("git");
    command
        .args(["ls-files", "-z", "--", "chaos/runs", "chaos/tests/runs"])
        .current_dir(&top);
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            command.env_remove(name);
        }
    }
    let listed = command.output().expect("git starts");
    assert!(
        listed.status.success(),
        "{}",
        String::from_utf8_lossy(&listed.stderr)
    );
    let listed = String::from_utf8(listed.stdout).expect("the tracked paths are UTF-8");
    let records: Vec<&str> = match listed.strip_suffix('\0') {
        Some(paths) => paths
            .split('\0')
            .filter(|path| path.rsplit('/').next() == Some("run.json"))
            .collect(),
        None => {
            assert!(listed.is_empty(), "the listing ends inside a path");
            Vec::new()
        }
    };
    for under in ["chaos/runs/", "chaos/tests/runs/"] {
        assert!(
            records.iter().any(|path| path.starts_with(under)),
            "no tracked run record under {under}"
        );
    }
    let unmatched: Vec<&&str> = records
        .iter()
        .filter(|path| !CHAOS_RECORD.is_match(path))
        .collect();
    assert!(unmatched.is_empty(), "{unmatched:?}");
}

/// A failure names a printable path as it is and quotes any other; the values are the interpreter's.
#[test]
fn a_record_path_with_a_control_character_is_quoted() {
    for (path, expected) in [
        ("a b", "a b"),
        ("a\tb", "'a\\tb'"),
        ("caf\u{e9}", "caf\u{e9}"),
        ("a\u{a0}b", "'a\\xa0b'"),
        ("\u{200b}", "'\\u200b'"),
        ("a\u{7f}", "'a\\x7f'"),
        ("", ""),
    ] {
        assert_eq!(shown(path), expected, "{path:?}");
    }
}

fn members(texts: &[&str]) -> Members {
    texts.iter().collect()
}

/// The inventory names its `sources` keys, the items of a `sources` list and the code points of a
/// `sources` string; a `sources` of another shape, an inventory that is no object and a text that is no
/// JSON or no UTF-8 read as `None`. The values are the interpreter's for the hook's read.
#[test]
fn a_malformed_verus_inventory_reads_as_none_for_each_shape() {
    for (text, expected) in [
        ("{}", Some(members(&[]))),
        (r#"{"sources": {"a": 1}}"#, Some(members(&["a"]))),
        (r#"{"sources": "ab"}"#, Some(members(&["a", "b"]))),
        (
            r#"{"sources": {"a": 1}, "sources": ["b"]}"#,
            Some(members(&["b"])),
        ),
        (r#"{"sources": 3}"#, None),
        (r#"{"sources": null}"#, None),
        (r#"{"sources": [["a"]]}"#, None),
        (r#"{"sources": [{}]}"#, None),
        ("[]", None),
        (r#""x""#, None),
        ("not json", None),
    ] {
        assert_eq!(verus_sources(text.as_bytes()), expected, "{text}");
    }
    let mixed = verus_sources(br#"{"sources": ["a", 1, null]}"#).expect("the list reads");
    assert_eq!(mixed, members(&["a"]));
    assert_eq!(verus_sources(b"{\"sources\": {\"\xff\": 1}}"), None);
}

#[test]
fn an_unreadable_links_registry_runs_the_links_check_for_each_shape() {
    let valid = r#"{"models":[{"path":"tla/Lifecycle.tla","kinds":["action"]}],"rows":[{"model":"tla/Lifecycle.tla","kind":"action","name":"A","note":"fixture","anchors":[{"path":"c","quote":"text"}]}]}"#;
    assert_eq!(
        link_inputs(valid.as_bytes()),
        Some(members(&[
            "verification/models/links.json",
            "tla/Lifecycle.tla",
            "c",
        ]))
    );
    for (text, expected) in [
        (r#"{"models": [], "rows": []}"#, None),
        (r#"{"models": {}, "rows": ""}"#, None),
        (r#"{"models": "", "rows": {}}"#, None),
        (r#"{"models": [], "rows": [{}]}"#, None),
        (r#"{"models": [], "rows": [{"anchors": ""}]}"#, None),
        (r#"{"models": "x", "rows": []}"#, None),
        (r#"{"models": {"k": 1}, "rows": []}"#, None),
        (r#"{"models": [{}], "rows": []}"#, None),
        (r#"{"models": [{"path": ["a"]}], "rows": []}"#, None),
        (r#"{"models": [], "rows": [[]]}"#, None),
        (r#"{"models": [], "rows": [{"anchors": null}]}"#, None),
        (r#"{"models": [], "rows": [{"anchors": "ab"}]}"#, None),
        (r#"{"models": []}"#, None),
        (r#"{"rows": []}"#, None),
        ("[]", None),
        (r#"{"models": 1, "rows": []}"#, None),
        (r#"{"models": ["a"], "rows": []}"#, None),
    ] {
        assert_eq!(link_inputs(text.as_bytes()), expected, "{text}");
    }
    assert_eq!(
        link_inputs(br#"{"models": [{"path": 1}], "rows": []}"#),
        None
    );
}

#[test]
fn a_repeated_link_path_runs_the_links_check() {
    let valid = r#"{"models":[{"path":"tla/Lifecycle.tla","kinds":["action"]}],"rows":[]}"#;
    let duplicate = valid.replacen(
        r#""path":"tla/Lifecycle.tla""#,
        r#""path":"tla/Other.tla","path":"tla/Lifecycle.tla""#,
        1,
    );
    assert_ne!(duplicate, valid);
    let none = Members::default();
    let path = ["crates/uncited.rs"];
    let inputs = link_inputs(valid.as_bytes()).expect("valid registry");
    assert!(selected(&path, Some(&none), Some(&inputs)).is_empty());
    let inputs = link_inputs(duplicate.as_bytes());
    assert!(inputs.is_none());
    assert_eq!(
        selected(&path, Some(&none), inputs.as_ref()),
        [Check::Links]
    );
}

/// The two samples a chaos test keeps, a run of 12 digits between spaces and three groups of four, match.
#[test]
fn the_account_pattern_matches_the_samples_a_chaos_test_keeps() {
    assert!(account_number(&Text::from("a 123456789012 b")));
    assert!(account_number(&Text::from("account 1234-5678-9012")));
    assert!(!account_number(&Text::from("a 12345678901 b")));
}

/// A repeated key's earlier value is read, so a record that repeats `a` after an account number holds one.
#[test]
fn a_chaos_record_with_an_account_number_under_a_repeated_key_is_refused() {
    let values = record_values(r#"{"a": 123456789012, "a": 0}"#).expect("the record is JSON");
    assert_eq!(
        values,
        ["0", "a", "123456789012", "a"].map(Text::from).to_vec()
    );
    assert!(values.iter().any(account_number));
}

#[test]
fn a_record_with_an_absolute_path_or_a_user_s_number_in_any_field_holds_a_value_of_the_host() {
    for text in [
        r#"{"root": "/data/worker/roots/run-1"}"#,
        r#"{"commands": {"sweep": ["campaign", "--root", "/mnt/roots/run-1"]}}"#,
        r#"{"commands": [{"sweep": "campaign --root /mnt/roots/run-1"}]}"#,
        r#"{"commands": ["--root=/mnt/roots/run-1"]}"#,
        r#"{"error": "cannot read '/mnt/archive/build': it does not exist"}"#,
        r#"{"error": "a line\n/mnt/archive"}"#,
        r#"{"error": "at:/mnt/archive"}"#,
        r#"{"link": "file:///mnt/archive"}"#,
        r#"{"root": "//mnt/archive"}"#,
        r#"{"root": "\u002fmnt"}"#,
        r#"{"root": "/"}"#,
        r#"{"/mnt/archive": 1}"#,
        r#"{"root": "/mnt", "root": "roots"}"#,
        r#"{"cgroup_root": "user.slice/user-1001.slice/campaign"}"#,
        r#"{"cgroup_root": "user@1001.service/campaign"}"#,
        r#"{"identity": {"output": "uid=1001(worker) gid=1001(worker)"}}"#,
        r#"{"identity": {"uid": 1001}}"#,
        r#"{"identity": {"name": "a", "gid": 1001}}"#,
        r#"["/mnt/archive"]"#,
        r#"{"root": "/@worker/run"}"#,
        r#"{"commands": {"sweep": {"root": "/@worker/run"}}}"#,
        r#"{"commands": [["campaign", "/@worker/run"]]}"#,
        r#"{"root": "/+run"}"#,
        r#"{"root": "/<run>"}"#,
        r#"{"root": "/ run"}"#,
        r#"{"root": "/\u00e9/run"}"#,
        r#"{"error": "cannot read '/@worker/run'"}"#,
        r#"{"commands": ["--root=/@worker/run"]}"#,
        r#"{"error": "at:/@worker/run"}"#,
        r#"{"uid": "1000"}"#,
        r#"{"identity": {"name": "a", "uid": "1000"}}"#,
        r#"{"identity": [1, [{"uid": "1000"}]]}"#,
        r#"{"identity": {"gid": " 1000\n"}}"#,
    ] {
        assert!(host_value(text), "{text}");
    }
}

#[test]
fn unhosted_names_each_path_and_user_s_number_by_a_word_and_keeps_the_words_around_them() {
    for (text, cleared) in [
        (
            "exceeds the limit of /sys/fs/cgroup/user.slice/user-1000.slice",
            "exceeds the limit of <path>",
        ),
        (
            "/mnt/campaigns is no root\nat:/x and '/y z' end",
            "<path> is no root\nat:<path> and '<path> z' end",
        ),
        (
            "uid=1000 gid=1000 of user-1000 and EUID@7",
            "uid=<user> gid=<user> of user-<user> and EUID@<user>",
        ),
        (
            "see https://example.com/a/b, roots/run-1 and 2 of 3 / 4",
            "see https://example.com/a/b, roots/run-1 and 2 of 3 / 4",
        ),
    ] {
        let got = crate::hook::unhosted(text);
        assert_eq!(got, cleared, "{text}");
        let record = crate::json::dump(&crate::json::Value::String(got.as_str().into()));
        assert!(!host_value(&format!("[{record}]")), "{record}");
    }
}

#[test]
fn unhosted_names_each_account_number_and_each_keyed_user_s_number_by_a_word() {
    let twelve = "1234".repeat(3);
    let rows = [
        (
            format!("arn:aws:sts::{twelve}:assumed-role/r and 1234-5678-9012."),
            "arn:aws:sts::<account>:assumed-role/r and <account>.".to_owned(),
        ),
        (twelve.clone(), "<account>".to_owned()),
        (
            format!("x{twelve} {twelve}5 1234-5678-9012-3 uid={twelve}"),
            format!("x{twelve} {twelve}5 1234-5678-9012-3 uid=<user>"),
        ),
        (
            r#"{"uid": 1000, "egid":"1000", "user" : " 7 ", "gid": -5}"#.to_owned(),
            r#"{"uid": <user>, "egid":"<user>", "user" : " <user> ", "gid": -<user>}"#.to_owned(),
        ),
        (
            r#"{"kind": "user", "1000": 1, "uid": "x1", "guid": 5}"#.to_owned(),
            r#"{"kind": "user", "1000": 1, "uid": "x1", "guid": 5}"#.to_owned(),
        ),
    ];
    for (text, cleared) in rows {
        let got = crate::hook::unhosted(&text);
        assert_eq!(got, cleared, "{text}");
        assert!(!account_number(&Text::from(got.as_str())), "{got}");
        let record = crate::json::dump(&crate::json::Value::String(got.as_str().into()));
        assert!(!host_value(&format!("[{record}]")), "{record}");
    }
    let keyed = r#"{"uid": "1000", "user": " 7 "}"#;
    let cleared = crate::hook::unhosted(keyed);
    assert_eq!(cleared, r#"{"uid": "<user>", "user": " <user> "}"#);
    assert!(host_value(keyed) && !host_value(&cleared), "{cleared}");
}

#[test]
fn a_record_with_a_number_or_a_slash_of_another_kind_holds_no_value_of_the_host() {
    for text in [
        r#"{"root": "roots/run-1", "archive": "archive", "cgroup_root": "campaign"}"#,
        r#"{"commands": {"sweep": ["roots/run-1.harness/campaign", "--root", "roots/run-1"]}}"#,
        r#"{"runs": {"upload": {"first": 0, "next": 1001}}, "workers": 28, "seconds": 124.567}"#,
        r#"{"detail": "upload 1001 pass of 64 required, 75 replays; 2 of 3 / 4"}"#,
        r#"{"environment": ["HOME", "USER", "XDG_RUNTIME_DIR"], "user": "<user>"}"#,
        r#"{"output": "arn:aws:sts::<account>:assumed-role/<role>/<instance> on volume/*"}"#,
        r#"{"output": "Go to https://console.example.com/iam/home?region=r#/details/a1 for more"}"#,
        r#"{"output": "names an earlier run: chaos/receipts/fences exists"}"#,
        r#"{"output": "superuser-12 and multi-user/1"}"#,
        r#"{"started": "2026-12-17T21:28:41Z", "run_id": "reach-live-1217b"}"#,
        r#"{"root": "/mnt/archive""#,
        r#"{"link": "https://example.com/@worker/run"}"#,
        r#"{"links": [{"link": "http://[::1]:80/@worker/run"}]}"#,
        r#"{"next": "1000", "counts": {"runs": ["1000", 1000]}}"#,
        r#"{"kind": "user", "1000": 1}"#,
        r#"{"user": "", "uid": "1000 runs", "gid": null}"#,
    ] {
        assert!(!host_value(text), "{text}");
    }
}

/// `selected` is `checks_for` of `paths` with `sources`, `links` and the default `Held`.
fn selected(paths: &[&str], sources: Option<&Members>, links: Option<&Members>) -> Vec<Check> {
    checks_for(paths, sources, links, false, false, Held::default())
}

/// The launcher and the receipt verifier select `Check::TlaCheck` where the tip holds the row and
/// leave it out where `tla_check` is false; a path under `tests/restart/` selects it in both.
#[test]
fn the_launcher_the_verifier_and_the_restart_helper_select_the_tlc_row() {
    let none = Members::default();
    let unheld = Held {
        tla_check: false,
        ..Held::default()
    };
    for path in [
        "scripts/tool.sh",
        "crates/kestrike-tools/src/verify_receipts/checker.rs",
        "crates/kestrike-tools/src/control_text/mod.rs",
        "crates/kestrike-tools/src/tools/verify_receipts.rs",
    ] {
        let held = selected(&[path], Some(&none), Some(&none));
        assert!(held.contains(&Check::TlaCheck), "{path}");
        let checks = checks_for(&[path], Some(&none), Some(&none), false, false, unheld);
        assert!(!checks.contains(&Check::TlaCheck), "{path}");
    }
    let helper = "crates/kestrike-tools/tests/restart/bounded.rs";
    let checks = checks_for(&[helper], Some(&none), Some(&none), false, false, unheld);
    assert!(checks.contains(&Check::TlaCheck), "{checks:?}");
}

/// Each row's `held` path names a regular file of this checkout, so moving that file fails the case
/// until the table names its new path. The directory of the host stop cases is the control.
#[test]
fn each_held_path_names_a_regular_file_of_the_checkout() {
    let top = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let regular =
        |path: &str| std::fs::symlink_metadata(top.join(path)).is_ok_and(|found| found.is_file());
    let held: Vec<&str> = ORDER.iter().filter_map(|row| row.held).collect();
    assert_eq!(held.len(), 12, "{held:?}");
    for path in held {
        assert!(regular(path), "{path}");
    }
    assert!(!regular("crates/kestrike-tools/tests/host_stop_controller"));
}

/// Each row names the file whose presence at the tip the plan reads for its check, and no other row does.
#[test]
fn each_row_names_the_file_the_plan_asks_the_tip_for() {
    let held: Vec<(Check, Option<&str>)> = ORDER.iter().map(|row| (row.check, row.held)).collect();
    assert_eq!(
        held,
        [
            (Check::SelectTests, Some("scripts/test-inventory.json")),
            (
                Check::Admit,
                Some("crates/kestrike-tools/src/tools/verify_receipts.rs"),
            ),
            (Check::Reconcile, None),
            (
                Check::Links,
                Some("crates/kestrike-tools/src/tools/model_links/mod.rs")
            ),
            (
                Check::LinksSelfTest,
                Some("crates/kestrike-tools/tests/model_links/mod.rs")
            ),
            (Check::Contract, Some("chaos/ledger.json")),
            (Check::Replay, Some("chaos/ledger.json")),
            (
                Check::Judges,
                Some("crates/kestrike-tools/src/chaos_judges/mod.rs")
            ),
            (
                Check::Gameday,
                Some("crates/kestrike-tools/tests/gameday_judge.rs")
            ),
            (
                Check::HostStop,
                Some("crates/kestrike-tools/tests/host_stop_controller/mod.rs")
            ),
            (
                Check::Suite,
                Some("crates/kestrike-tools/tests/suite_with_selection/mod.rs")
            ),
            (
                Check::TlaCheck,
                Some("crates/kestrike-tools/src/tla_check/mod.rs")
            ),
            (
                Check::CellStarts,
                Some("crates/kestrike-tools/tests/cell_start_scan/mod.rs")
            ),
        ]
    );
}

/// The landing gate's suite, `cargo test --workspace --no-fail-fast`, runs each test target of each
/// package of the workspace, so a row whose command is a `cargo test` of such a package judges nothing
/// that the suite's pass does not hold: its first two words are `cargo test`, and its word behind
/// `--package` names a directory of `crates/`, the workspace's members, whose manifest gives a package
/// that name. Each other row stands in the table under "A landing gate outside the workflow" of
/// `docs/agents/ci.md`: one Cover cell holds the row's words as a code span, alone or with options
/// behind them, and says in one of the table's four phrasings which cover the command has. `RUN` holds
/// the two by which a cell says that the gate runs its command at each landing, `every landing` and
/// `At each landing run`, and `NOT_RUN` the two by which a cell names an entry the gate does not run
/// yet, `Not run by the gate today` and `Not run at a landing today`. A row that joins the hook and no
/// such cell fails the case by its check and its command, and so does a row whose cell states its
/// cover in a fifth phrasing. The control is `bash scripts/rust-lane.sh workspace`, which a cell names
/// as a run of every two hours and so in none of the four.
#[test]
fn each_row_outside_the_suite_stands_in_the_table_of_the_landing_gate() {
    const RUN: [&str; 2] = ["every landing", "At each landing run"];
    const NOT_RUN: [&str; 2] = ["Not run by the gate today", "Not run at a landing today"];
    let top = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let read = |path: &str| std::fs::read_to_string(top.join(path));
    let workspace = read("Cargo.toml").expect("the workspace's manifest reads");
    assert!(
        workspace
            .lines()
            .any(|line| line == r#"members = ["crates/*"]"#),
        "the workspace's members are the packages under crates/"
    );
    let member = |name: &str| {
        let named = format!("name = \"{name}\"");
        read(&format!("crates/{name}/Cargo.toml"))
            .is_ok_and(|manifest| manifest.lines().any(|line| line == named))
    };
    let of_the_suite = |argv: &[&str]| {
        argv.starts_with(&["cargo", "test"])
            && argv
                .windows(2)
                .any(|pair| pair[0] == "--package" && member(pair[1]))
    };
    assert!(of_the_suite(Check::Judges.row().argv));
    // `tools` names a test target of this package and no package, and `cargo build` runs no test.
    assert!(!of_the_suite(&["cargo", "test", "--package", "tools"]));
    assert!(!of_the_suite(&[
        "cargo",
        "build",
        "--package",
        "kestrike-tools"
    ]));
    let guide = read("docs/agents/ci.md").expect("the guide reads");
    let (_, section) = guide
        .split_once("\n### A landing gate outside the workflow\n")
        .expect("the guide holds the section");
    let section = section.split("\n## ").next().expect("the section has text");
    let section = section
        .split("\n### ")
        .next()
        .expect("the section has text");
    let (_, table) = section
        .split_once("\n| Job | Judgment | Cover |\n| --- | --- | --- |\n")
        .expect("the section holds the table");
    let covers: Vec<&str> = table
        .lines()
        .take_while(|line| line.starts_with("| "))
        .map(|row| row.splitn(4, '|').nth(3).expect("a row has a Cover cell"))
        .collect();
    let stands = |command: &str| {
        covers.iter().any(|cover| {
            let says = RUN
                .iter()
                .chain(&NOT_RUN)
                .any(|words| cover.contains(words));
            let names = cover.split('`').skip(1).step_by(2).any(|span| {
                span.strip_prefix(command)
                    .is_some_and(|behind| behind.is_empty() || behind.starts_with(" --"))
            });
            says && names
        })
    };
    assert!(!stands("bash scripts/rust-lane.sh workspace"));
    let lacking: Vec<String> = ORDER
        .iter()
        .filter(|row| !of_the_suite(row.argv))
        .map(|row| (row.check, row.argv.join(" ")))
        .filter(|(_, command)| !stands(command))
        .map(|(check, command)| format!("{check:?}: `{command}`"))
        .collect();
    assert!(
        lacking.is_empty(),
        "the table under \"A landing gate outside the workflow\" of docs/agents/ci.md holds no Cover \
         cell that names the command as a code span beside one of {RUN:?}, for a command the gate \
         runs at each landing, or of {NOT_RUN:?}, for an entry it does not run yet, for these rows \
         of the hook:\n{}",
        lacking.join("\n")
    );
}

/// Each selection input, each path under the intake directory and each path under the selector
/// library's directory selects the test selection and the receipt admission; a directory that only starts
/// like the intake directory or the selector's selects neither. The inputs that the suite tool's cases
/// read select those cases too at a tip that holds them, so the selection is taken at a tip that holds
/// none.
#[test]
fn each_admission_input_runs_its_checks() {
    let none = Members::default();
    let both = [Check::SelectTests, Check::Admit];
    for path in [
        "scripts/test-inventory.json",
        "scripts/test-registry.json",
        "verification/obligations.json",
        "verification/control-less.json",
        ".github/workflows/agent-checks.yml",
        "verification/atomics/census.json",
        "quint/session.qnt",
        "tla/Lifecycle.cfg",
        "verification/intake/dsw-4.json",
        "verification/intake/exclusions/old/notes.md",
        "verification/intake/old\nrow.md",
    ] {
        let unheld = Held {
            gameday: false,
            host_stop: false,
            suite: false,
            tla_check: false,
            ..Held::default()
        };
        let checks = checks_for(&[path], Some(&none), Some(&none), false, false, unheld);
        assert_eq!(checks, both, "{path:?}");
    }
    for path in [
        "crates/kestrike-tools/src/verify_receipts/catalog.rs",
        "crates/kestrike-tools/src/control_text/walk.rs",
    ] {
        let checks = checks_for(
            &[path],
            Some(&none),
            Some(&none),
            false,
            false,
            Held::default(),
        );
        assert!(
            both.iter().all(|check| checks.contains(check)),
            "{path:?}: {checks:?}"
        );
    }
    let outside = "crates/kestrike-tools/src/verify_receiptsx/catalog.rs";
    let checks = checks_for(
        &[outside],
        Some(&none),
        Some(&none),
        false,
        false,
        Held::default(),
    );
    assert!(!checks.contains(&Check::Admit), "{checks:?}");
    let inventory = selected(
        &["verification/verus/inventory.json"],
        Some(&none),
        Some(&none),
    );
    assert_eq!(
        inventory,
        [Check::SelectTests, Check::Admit, Check::Reconcile]
    );
    assert!(
        selected(
            &["crates/kestrike-tools/src/tla_check/mod.rs"],
            Some(&none),
            Some(&none)
        )
        .starts_with(&both)
    );
    for path in [
        "crates/kestrike-tools/src/selector/mod.rs",
        "crates/kestrike-tools/src/selector/samples.json",
    ] {
        assert!(
            selected(&[path], Some(&none), Some(&none)).starts_with(&both),
            "{path}"
        );
        let unheld = Held {
            suite: false,
            ..Held::default()
        };
        let checks = checks_for(&[path], Some(&none), Some(&none), false, false, unheld);
        assert!(checks.contains(&Check::Suite), "{path}: {checks:?}");
    }
    let beside = selected(
        &["crates/kestrike-tools/src/selector_tests.rs"],
        Some(&none),
        Some(&none),
    );
    assert!(!beside.contains(&Check::SelectTests), "{beside:?}");
    assert!(!beside.contains(&Check::Suite), "{beside:?}");
    for path in [
        "crates/kestrike-tools/src/classify_atomics",
        "crates/kestrike-tools/src/classify_atomics/judge.rs",
        "crates/kestrike-tools/src/control_text/reader.rs",
        "crates/kestrike-tools/src/tools/classify_atomics.rs",
        "crates/kestrike-tools/src/production_text.rs",
        "crates/kestrike-tools/src/rust_text.rs",
        "crates/kestrike-tools/src/bounded_start.rs",
        "crates/kestrike-tools/src/tools/bounded_start.rs",
    ] {
        let checks = selected(&[path], Some(&none), Some(&none));
        let verifier = path.starts_with("crates/kestrike-tools/src/control_text/");
        let expected: &[Check] = if verifier {
            &[
                Check::SelectTests,
                Check::Admit,
                Check::Links,
                Check::TlaCheck,
            ]
        } else {
            &[Check::SelectTests, Check::Admit, Check::Links]
        };
        assert_eq!(checks, expected, "{path:?}");
    }
    for path in [
        "crates/kestrike-tools/src/classify_atomics_x.rs",
        "crates/kestrike-tools/src/classes.rs",
        "crates/kestrike-tools/src/bounded_start_tests.rs",
    ] {
        let checks = selected(&[path], Some(&none), Some(&none));
        assert_eq!(checks, [Check::Links], "{path:?}");
    }
    let outside = selected(
        &["verification/intake-old/dsw-4.json"],
        Some(&none),
        Some(&none),
    );
    assert_eq!(outside, []);
}

/// A path at or under `crates/kestrike-tools/src/tla_check/` or
/// `crates/kestrike-tools/src/judge_quint/` selects `Check::SelectTests` and `Check::Admit`: the
/// receipt admission takes its TLC control texts and its model rule from `tla_check` and its blocked
/// Quint cases from `judge_quint`, both of its own image. Each path then selects `Check::Links`, and
/// a path at or under `tla_check/` selects `Check::TlaCheck` as well.
#[test]
fn each_module_the_admission_reads_in_its_own_process_runs_the_admission() {
    let none = Members::default();
    let tlc = [
        Check::SelectTests,
        Check::Admit,
        Check::Links,
        Check::TlaCheck,
    ];
    let quint = [Check::SelectTests, Check::Admit, Check::Links];
    for (path, expected) in [
        ("crates/kestrike-tools/src/tla_check/lifecycle.rs", &tlc[..]),
        ("crates/kestrike-tools/src/tla_check", &tlc[..]),
        (
            "crates/kestrike-tools/src/judge_quint/registry.rs",
            &quint[..],
        ),
        ("crates/kestrike-tools/src/judge_quint", &quint[..]),
    ] {
        let checks = selected(&[path], Some(&none), Some(&none));
        assert_eq!(checks, expected, "{path:?}");
    }
}

/// Each of the four paths holds the name `tla_check` or `judge_quint` with further characters ahead
/// of the next `/` or `.`, so each path belongs to the tools library outside both modules.
#[test]
fn a_path_beside_a_module_the_admission_reads_selects_the_links_check_alone() {
    let none = Members::default();
    for path in [
        "crates/kestrike-tools/src/tla_check_tests.rs",
        "crates/kestrike-tools/src/judge_quint_tests.rs",
        "crates/kestrike-tools/src/tla_checks/lifecycle.rs",
        "crates/kestrike-tools/src/judge_quintet/registry.rs",
    ] {
        let checks = selected(&[path], Some(&none), Some(&none));
        assert_eq!(checks, [Check::Links], "{path:?}");
    }
}

/// The suite tool's cases read the inventory, the registry and the catalog at the selector's own paths,
/// so those paths are suite inputs.
#[test]
fn the_suite_inputs_are_the_selector_s_three_files() {
    for path in [
        crate::selector::INVENTORY,
        crate::selector::REGISTRY,
        crate::selector::CATALOG,
    ] {
        assert!(crate::hook::table::suite_input(path), "{path}");
    }
}

/// A path the inventory names or one under `verification/verus/` runs reconciliation, and an inventory
/// that could not be read runs it on any change but none for no change.
#[test]
fn a_verus_source_change_runs_reconciliation() {
    let none = Members::default();
    let sources = members(&["crates/v.rs"]);
    assert_eq!(
        selected(&["crates/v.rs"], Some(&sources), Some(&none)),
        [Check::Reconcile]
    );
    assert_eq!(
        selected(&["crates/plain.rs"], Some(&sources), Some(&none)),
        []
    );
    assert_eq!(
        selected(&["verification/verus/x.rs"], Some(&none), Some(&none)),
        [Check::Reconcile]
    );
    assert_eq!(
        selected(&["crates/plain.rs"], None, Some(&none)),
        [Check::Reconcile]
    );
    assert_eq!(selected(&[], None, None), []);
}

/// A path the registry names selects the links check, and a registry that
/// could not be read selects it on any change. The TLC runner script, one of those files, selects the
/// cases of its library module behind the links check at a tip that holds them.
/// A change at or under the tools crate's library sources
/// selects `Check::Links`, because that directory holds the check's own code and the crate modules it
/// calls; where the path is also one of the links module, its tool root or the module's unit cases, it
/// selects `Check::LinksSelfTest` beside it. A change at or under the links cases' directories selects
/// only `Check::LinksSelfTest`, and a path that shares only a textual prefix with the library's directory
/// or with a cases' directory selects an empty list.
/// The links cases import helpers from three files in other case modules. Changing any of those
/// files selects only `Check::LinksSelfTest`, and a change under `tests/process_support/` selects
/// the host stop cases beside it.
#[test]
fn each_links_input_runs_its_checks_by_the_selection() {
    let none = Members::default();
    let links = members(&["tla/M.tla", "scripts/judge-cited.py"]);
    assert_eq!(
        selected(&["tla/M.tla"], Some(&none), Some(&links)),
        [Check::SelectTests, Check::Admit, Check::Links]
    );
    for path in ["tla/Other.tla", "tla/config/base"] {
        assert_eq!(
            selected(&[path], Some(&none), Some(&links)),
            [Check::SelectTests, Check::Admit],
            "{path}"
        );
    }
    assert_eq!(
        selected(&["scripts/judge-cited.py"], Some(&none), Some(&links)),
        [Check::SelectTests, Check::Admit, Check::Links]
    );
    assert_eq!(
        selected(&["scripts/judge-other.py"], Some(&none), Some(&none)),
        [Check::SelectTests, Check::Admit]
    );
    assert_eq!(
        selected(&["crates/plain.rs"], Some(&none), None),
        [Check::Links]
    );
    for path in [
        "crates/kestrike-tools/src/links",
        "crates/kestrike-tools/src/links/check.rs",
        "crates/kestrike-tools/src/links_tests.rs",
        "crates/kestrike-tools/src/tools/model_links",
        "crates/kestrike-tools/src/tools/model_links/command.rs",
    ] {
        assert_eq!(
            selected(&[path], Some(&none), Some(&links)),
            [Check::Links, Check::LinksSelfTest],
            "{path}"
        );
    }
    for path in [
        "crates/kestrike-tools/tests/links/support.rs",
        "crates/kestrike-tools/tests/model_links/mod.rs",
        "crates/kestrike-tools/tests/chaos_receipt_replay/streams.rs",
        "crates/kestrike-tools/tests/pre_push_checks/file_size.rs",
        "crates/kestrike-tools/tests/pre_push_checks/push.rs",
    ] {
        assert_eq!(
            selected(&[path], Some(&none), Some(&links)),
            [Check::LinksSelfTest],
            "{path}"
        );
    }
    assert_eq!(
        selected(
            &["crates/kestrike-tools/tests/process_support/mod.rs"],
            Some(&none),
            Some(&links)
        ),
        [Check::LinksSelfTest, Check::HostStop]
    );
    for path in [
        "crates/kestrike-tools/src",
        "crates/kestrike-tools/src/classes.rs",
        "crates/kestrike-tools/src/linksx/check.rs",
        "crates/kestrike-tools/src/links_tests.rs.orig",
        "crates/kestrike-tools/src/tools/model_linksx/a.rs",
    ] {
        assert_eq!(
            selected(&[path], Some(&none), Some(&links)),
            [Check::Links],
            "{path}"
        );
    }
    for path in [
        "tlax/Model.tla",
        "docs/tla/Model.tla",
        "crates/kestrike-tools/srcx/classes.rs",
        "crates/kestrike-tools/Cargo.toml",
        "crates/kestrike-tools/tests/model_links.rs",
        "crates/kestrike-tools/tests/linksx/a.rs",
        "crates/kestrike-tools/tests/chaos_receipt_replay/mod.rs",
        "crates/kestrike-tools/tests/pre_push_checks/exits.rs",
        "crates/kestrike-tools/tests/pre_push_checks/push.rs.orig",
    ] {
        assert_eq!(selected(&[path], Some(&none), Some(&links)), [], "{path}");
    }
}

/// A change at or under either directory of the start helper selects the links cases at any tip and
/// the game-day cases at a tip that holds them. The helper's module lies under the library's sources
/// and selects the links check with them; the helper of the `tools` test executable selects the host
/// stop cases with them. Both helper-directory rules match `restart` as a complete path component.
#[test]
fn a_change_to_the_start_helper_runs_the_rows_whose_unit_cases_start_through_it() {
    let none = Members::default();
    let unheld = Held {
        gameday: false,
        ..Held::default()
    };
    for path in [
        "crates/kestrike-tools/src/restart",
        "crates/kestrike-tools/src/restart/mod.rs",
        "crates/kestrike-tools/src/restart/guard.rs",
    ] {
        assert_eq!(
            selected(&[path], Some(&none), Some(&none)),
            [
                Check::Links,
                Check::LinksSelfTest,
                Check::Judges,
                Check::Gameday
            ],
            "{path}"
        );
        assert_eq!(
            checks_for(&[path], Some(&none), Some(&none), false, false, unheld),
            [Check::Links, Check::LinksSelfTest, Check::Judges],
            "{path}"
        );
    }
    for path in [
        "crates/kestrike-tools/tests/restart",
        "crates/kestrike-tools/tests/restart/token.rs",
        "crates/kestrike-tools/tests/restart/ran.rs",
        "crates/kestrike-tools/tests/restart/sigchld.rs.orig",
        "crates/kestrike/src/restart",
        "crates/kestrike/src/restart/own.rs",
        "crates/kestrike/src/restart/token.rs",
    ] {
        assert_eq!(
            selected(&[path], Some(&none), Some(&none)),
            [
                Check::LinksSelfTest,
                Check::Judges,
                Check::Gameday,
                Check::HostStop,
                Check::TlaCheck
            ],
            "{path}"
        );
        assert_eq!(
            checks_for(&[path], Some(&none), Some(&none), false, false, unheld),
            [
                Check::LinksSelfTest,
                Check::Judges,
                Check::HostStop,
                Check::TlaCheck
            ],
            "{path}"
        );
    }
    for path in [
        "crates/kestrike-tools/tests/stand_in",
        "crates/kestrike-tools/tests/stand_in/mod.rs",
        "crates/kestrike-tools/tests/stand_in/stage.rs",
        "crates/kestrike-tools/tests/restart/sigchld.rs",
    ] {
        assert_eq!(
            selected(&[path], Some(&none), Some(&none)),
            [
                Check::LinksSelfTest,
                Check::Judges,
                Check::Gameday,
                Check::HostStop,
                Check::Suite,
                Check::TlaCheck
            ],
            "{path}"
        );
        assert_eq!(
            checks_for(&[path], Some(&none), Some(&none), false, false, unheld),
            [
                Check::LinksSelfTest,
                Check::Judges,
                Check::HostStop,
                Check::Suite,
                Check::TlaCheck
            ],
            "{path}"
        );
    }
    assert_eq!(
        selected(
            &["crates/kestrike-tools/src/restarts/guard.rs"],
            Some(&none),
            Some(&none)
        ),
        [Check::Links]
    );
    assert_eq!(
        selected(
            &["crates/kestrike-tools/tests/restarts/token.rs"],
            Some(&none),
            Some(&none)
        ),
        []
    );
}

#[test]
fn a_chaos_change_at_a_tip_that_holds_the_receipt_replay_runs_it() {
    let none = Members::default();
    let held = Held {
        replay: true,
        ..Held::default()
    };
    assert_eq!(
        checks_for(
            &["scripts/chaos-receipt-replay.py"],
            Some(&none),
            Some(&none),
            false,
            false,
            held
        ),
        []
    );
    let chaos = checks_for(
        &["chaos/survey.md"],
        Some(&none),
        Some(&none),
        false,
        false,
        held,
    );
    assert_eq!(chaos, [Check::Contract, Check::Replay]);
    assert_eq!(
        selected(&["chaos/survey.md"], Some(&none), Some(&none)),
        [Check::Contract]
    );
}

/// Each ignore attribute's span runs through the name of the next fn past the attributes between them, a
/// later attribute takes a new fn once the found one starts before its end, and an attribute with no fn
/// after it spans to the end of the text.
#[test]
fn the_ignore_spans_end_at_the_fn_each_attribute_precedes() {
    let text = "#[ignore]\nfn a() {}\n#[cfg_attr(\n    miri,\n    ignore = \"slow\"\n)]\n\
                #[should_panic(expected = \"fn sentinel\")]\nfn b() {}\n#[ignore]\nconst N: u8 = 1;\n";
    let spans = ignored_tests(text);
    assert_eq!(spans.len(), 3);
    assert_eq!(spans[0], "#[ignore]\nfn a");
    assert!(
        spans[1].starts_with("#[cfg_attr(") && spans[1].ends_with("fn sentinel\")]\nfn b"),
        "{spans:?}"
    );
    assert_eq!(spans[2], "#[ignore]\nconst N: u8 = 1;\n");
    assert_eq!(ignored_tests("fn plain() {}\n"), Vec::<&str>::new());
}

/// The span search reads the raw text: a `fn` name in a comment ends the span there, and so does a `]`
/// inside an attribute's string followed by `fn` and a name, so renaming the real test leaves both spans
/// as they were.
#[test]
fn a_fn_name_in_a_comment_or_after_a_bracket_in_a_string_ends_the_span() {
    let commented = |name: &str| format!("#[ignore]\n// fn stale\nfn {name}() {{}}\n");
    let (old, new) = (commented("a"), commented("b"));
    assert_eq!(ignored_tests(&old), ["#[ignore]\n// fn stale"]);
    assert_eq!(ignored_tests(&old), ignored_tests(&new));
    let quoted = |name: &str| {
        format!("#[ignore]\n#[should_panic(expected = \"]fn stale\")]\nfn {name}() {{}}\n")
    };
    let (old, new) = (quoted("a"), quoted("b"));
    assert_eq!(
        ignored_tests(&old),
        ["#[ignore]\n#[should_panic(expected = \"]fn stale"]
    );
    assert_eq!(ignored_tests(&old), ignored_tests(&new));
}

/// The record read takes nesting up to the reader's 1,000 levels and refuses deeper.
#[test]
fn a_record_nested_past_the_readers_depth_is_not_json() {
    let nested = |depth: usize| "[".repeat(depth) + &"]".repeat(depth);
    assert_eq!(record_values(&nested(1000)), Some(Vec::new()));
    assert_eq!(record_values(&nested(1001)), None);
}

/// The attributes that end before a found fn's match starts share its search, and an attribute the match
/// starts before searches again: three attributes before `a` and two before `b`, each behind a comment
/// the fn's match cannot span, search twice, and the spans run through each attribute's own fn.
#[test]
fn the_attributes_before_one_fn_share_its_search() {
    let text = "#[ignore]\n// a\n#[ignore]\n// b\n#[ignore]\n// c\nfn a() {}\n#[ignore]\n// d\n#[ignore]\n// e\nfn b() {}\n";
    let mut searches = 0;
    let found = spans(text, |from| {
        searches += 1;
        FUNCTION.find_at(text, from)
    });
    assert_eq!(searches, 2);
    assert_eq!(found.len(), 5);
    assert!(found[..3].iter().all(|span| span.ends_with("fn a")));
    assert!(found[3..].iter().all(|span| span.ends_with("fn b")));
}

const PLAN_ROLE: &str = "KESTRIKE_HOOK_PLAN_ROLE";

#[test]
fn a_plan_holds_the_push_environment_and_debug_leaves_it_out() {
    const MARK: &str = "a-value-the-plan-holds";
    if let Some(place) = started_again(PLAN_ROLE) {
        let plan =
            Plan::new(OsStr::new(""), || Ok(())).expect("an empty destination reads no remote");
        let pair = |name: &str, value: &str| (OsString::from(name), OsString::from(value));
        assert_eq!(
            plan.environ(),
            &vec![
                pair("A", MARK),
                (OsString::from(PLAN_ROLE), place.into_os_string()),
                pair("GIT_NO_REPLACE_OBJECTS", "1"),
            ]
        );
        let shown = format!("{plan:?}");
        assert!(!shown.contains(MARK), "{shown}");
        assert!(!shown.contains("GIT_NO_REPLACE_OBJECTS"), "{shown}");
        return;
    }
    let (_, module) = module_path!()
        .split_once("::")
        .expect("the module lies under the crate");
    let name = format!("{module}::a_plan_holds_the_push_environment_and_debug_leaves_it_out");
    let mut command = Command::new(std::env::current_exe().expect("the test executable"));
    command
        .args([name.as_str(), "--exact", "--nocapture", "--test-threads=1"])
        .env_clear()
        .env("A", MARK)
        .env("GIT_GLOB_PATHSPECS", "1")
        .stdin(Stdio::null());
    let start = Start::of(&mut command, PLAN_ROLE);
    let output = command.output().expect("the role starts");
    let shown = format!(
        "{}\n{}{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{shown}");
    assert!(shown.contains("1 passed"), "{shown}");
    start.expect_taken();
}

#[cfg(target_os = "linux")]
#[test]
fn the_plan_role_runs_only_with_the_token_of_its_start() {
    crate::restart::runs_its_own_rows(
        module_path!(),
        "a_plan_holds_the_push_environment_and_debug_leaves_it_out",
        PLAN_ROLE,
        &[],
        1,
    );
}
