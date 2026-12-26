use std::os::unix::fs::symlink;
use std::time::Duration;

use kestrike_tools::json::Value;
use kestrike_tools::python::hexdigest;

use crate::pre_push_checks::push::top;
use crate::rust_lane::receipt::{credit, items, member, parsed, string};
use crate::rust_lane::suite::{first, made};
use crate::rust_lane::{Lane, tool};
use crate::rust_lane_deadline::{cut, lane_script};
use crate::rust_lane_hosts::new_file;

fn workspace_credit(lane: &Lane, file: &str, bytes: Option<&[u8]>, about: &str) -> Vec<String> {
    symlink(top().join("scripts"), lane.path("scripts")).expect("link the checkout's scripts");
    new_file(&lane.path("evidence/exit.txt"), b"0\n");
    new_file(&lane.path("evidence/report.json"), b"{\"code\": 0}\n");
    let credited = credit(lane, "workspace");
    let receipt = parsed(&lane.read("evidence/receipt.json"));
    assert_eq!(string(member(&receipt, "completion")), "completed");
    let Value::Object(inputs) = member(&receipt, "inputs") else {
        panic!("expected receipt input digests: {receipt:?}");
    };
    assert_eq!(
        inputs.get(file).map(string),
        bytes.map(hexdigest),
        "the receipt binds the tested bytes of {file}"
    );
    items(member(&credited, "refusals"))
        .iter()
        .filter(|row| string(member(row, "code")) == "missing-result")
        .map(|row| string(member(row, "reason")))
        .filter(|reason| reason.contains(about))
        .collect()
}

#[test]
fn the_contract_step_fails_a_run_that_selects_no_case() {
    let script = lane_script();
    let guard = first(
        "(?m)^  grep [^\n]*\"\\$EVIDENCE/contract\\.txt\".*\n.*\n",
        &script,
    );
    let case = &first(r"(?m)^CONTRACT_CASE=(\S+)$", &script)[1];
    let empty = "\nrunning 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 41 filtered out\n";
    for (name, text, code) in [
        ("no case", Some(empty.into()), 1),
        ("failed", Some(format!("test {case} ... FAILED\n")), 1),
        (
            "a word behind the line",
            Some(format!("test {case} ... ok (cached)\n")),
            1,
        ),
        (
            "a longer case name",
            Some(format!("test outer::{case} ... ok\n")),
            1,
        ),
        (
            "carriage returns",
            Some(format!("test {case} ... ok\r\n")),
            1,
        ),
        ("no file", None, 1),
        ("passed", Some(format!("test {case} ... ok\n")), 0),
    ] {
        let lane = Lane::new();
        made(&lane.path("evidence"));
        let data = text.as_deref().map(str::as_bytes);
        if let Some(data) = data {
            new_file(&lane.path("evidence/contract.txt"), data);
        }
        let mut bash = lane.command("bash");
        bash.args([
            "-c",
            &format!(
                "fail() {{ echo \"$1\" >&2; exit 1; }}\nCONTRACT_CASE={case}\n{}",
                &guard[0]
            ),
        ]);
        let ran = lane.run_within(bash, Duration::from_secs(30));
        assert_eq!(ran.code, Some(code), "{name}: {ran:?}");
        let refusals = workspace_credit(&lane, "contract.txt", data, "contract.txt");
        let reason = format!(
            "the protocol contract case {case} has no passing line in the contract.txt the receipt binds"
        );
        assert_eq!(
            refusals,
            if code == 0 { vec![] } else { vec![reason] },
            "{name}"
        );
    }
}

const RAN: &str = "     Running unittests src/lib.rs (target/debug/deps/kestrike-0a1b)\n\
                   \x20    Running tests/net_unit.rs (target/debug/deps/net_unit-6a7b)\n\
                   \x20    Running tests/failover_unit.rs (target/debug/deps/failover_unit-8c9d)\n\
                   \x20    Running tests/storage_unit.rs (target/debug/deps/storage_unit-0e1f)\n\
                   \x20    Running tests/cell_unit.rs (target/debug/deps/cell_unit-2a3b)\n";

fn row(process: &str, kib: i64) -> String {
    format!("{process}\texit 0\t{kib}\t{kib}\n")
}

fn tree_row(process: &str, tree: i64, own: i64) -> String {
    format!("{process}\texit 0\t{tree}\t{own}\n")
}

#[test]
fn the_peak_bound_fails_on_an_empty_list_of_processes_where_the_script_s_list_passes() {
    let Some(host) = tool::host() else { return };
    let script = lane_script();
    let bound = cut(&script, &["peak_bound"]);
    let listed = &first(r"(?m)^UNIT_TEST_PROCESSES=\([^()]+\)$", &script)[0];
    let record = [
        "kestrike-0a1b",
        "net_unit-6a7b",
        "failover_unit-8c9d",
        "storage_unit-0e1f",
        "cell_unit-2a3b",
    ]
    .map(|process| row(process, 1024))
    .concat();
    for (processes, code, said) in [
        (listed, 0, None),
        (
            "UNIT_TEST_PROCESSES=()",
            1,
            Some("scripts/rust-lane.sh lists no test process in UNIT_TEST_PROCESSES\n"),
        ),
    ] {
        let lane = Lane::new();
        made(&lane.path("evidence"));
        new_file(&lane.path("evidence/peak-rss.txt"), record.as_bytes());
        let fixture = lane.path("workspace");
        tool::stand_in_peak(&fixture, &host, None);
        let mut bash = lane.command("bash");
        bash.current_dir(fixture).args(["-c", &format!(
            "fail() {{ echo \"$1\"; exit 1; }}\nsummary() {{ :; }}\nLIBRARY_PEAK_MIB=64\nLIBRARY_TREE_PEAK_MIB=128\n{processes}\n{bound}\npeak_bound\n"
        )]);
        let judged = lane.run(bash);
        assert_eq!(
            (judged.code, judged.stderr.as_str()),
            (Some(code), ""),
            "{processes}: {judged:?}"
        );
        if let Some(said) = said {
            assert_eq!(judged.stdout, said, "{processes}");
        }
    }
}

#[test]
fn each_setting_that_credit_reads_is_read_only_behind_its_declaration_and_each_listed_write_ends_the_script()
 {
    let script = lane_script();
    let group = [
        "LIBRARY_PEAK_MIB",
        "LIBRARY_TREE_PEAK_MIB",
        "UNIT_TEST_PROCESSES",
    ];
    for (name, write) in [
        ("CONTRACT_CASE", "printf -v CONTRACT_CASE x"),
        ("LIBRARY_PEAK_MIB", "(( LIBRARY_PEAK_MIB += 1 ))"),
        ("LIBRARY_TREE_PEAK_MIB", "LIBRARY_TREE_PEAK_MIB\\\n=1"),
        ("UNIT_TEST_PROCESSES", "UNIT_TEST_PROCESSES[0]=x"),
        ("MOUNT_CASE", "read -r MOUNT_CASE <<< x"),
    ] {
        let declared = format!("\n{name}=");
        assert_eq!(script.matches(&declared).count(), 1, "{name}");
        let from = script.find(&declared).expect("the declaration") + 1;
        let mut block = String::new();
        let mut lines = script[from..].lines();
        let mut open = false;
        let locked = lines.by_ref().find(|line| {
            block.push_str(line);
            block.push('\n');
            let other = group
                .iter()
                .any(|other| line.starts_with(&format!("{other}=")));
            let first = block.lines().count() == 1;
            open = (open || ((first || other) && line.ends_with('('))) && *line != ")";
            let kept = first || open || *line == ")";
            !(kept || other || line.starts_with('#'))
        });
        let locked = locked.unwrap_or_else(|| panic!("{name}: no line behind the declaration"));
        let words: Vec<&str> = locked.split(' ').collect();
        assert!(
            words[0] == "readonly" && words[1..].contains(&name),
            "{name}: {locked}"
        );
        let lane = Lane::new();
        let mut bash = lane.command("bash");
        bash.env("LC_ALL", "C").args([
            "-c",
            &format!("set -Eeuo pipefail\n{block}{write}\necho survived\n"),
        ]);
        let ran = lane.run_within(bash, Duration::from_secs(30));
        assert!(
            ran.code != Some(0) && !ran.stdout.contains("survived"),
            "{name}: {ran:?}"
        );
        assert!(ran.stderr.contains("readonly variable"), "{name}: {ran:?}");
    }
}

#[test]
fn the_peak_bound_and_credit_give_one_verdict_on_each_peak_record() {
    let Some(host) = tool::host() else { return };
    let script = lane_script();
    let bound = cut(&script, &["peak_bound"]);
    let mib: i64 = first(r"(?m)^LIBRARY_PEAK_MIB=(\d+)$", &script)[1]
        .parse()
        .expect("a count in MiB");
    let processes = &first(r"(?m)^UNIT_TEST_PROCESSES=\([^()]+\)$", &script)[0];
    let tree_mib: i64 = first(r"(?m)^LIBRARY_TREE_PEAK_MIB=(\d+)$", &script)[1]
        .parse()
        .expect("a count in MiB");
    assert_eq!(
        (mib, tree_mib),
        (4096, 7168),
        "the lane script holds a test process to 4096 MiB and its tree's largest process to 7168"
    );
    let tree_at = tree_mib.checked_mul(1024).expect("the bound fits in KiB");
    let at = mib.checked_mul(1024).expect("the bound fits in KiB");
    let over = at.checked_add(1).expect("one more KiB fits");
    let half = at / 2;
    let lib = |kib| row("kestrike-0a1b", kib);
    let net = |kib| row("net_unit-6a7b", kib);
    let failover = |kib| row("failover_unit-8c9d", kib);
    let storage = |kib| row("storage_unit-0e1f", kib);
    let cell = |kib| row("cell_unit-2a3b", kib);
    let within = net(half) + &failover(half) + &storage(half) + &cell(half);
    let other = row("sim_worker-4e5f", 1024);
    let valid = lib(at) + &within;
    let mut invalid = valid.clone().into_bytes();
    invalid.extend_from_slice(b"\xff\xfe\texit 0\t1\n");
    let records = [
        (
            "half the bound",
            Some((lib(half) + &within).into_bytes()),
            0,
        ),
        ("the bound", Some(valid.clone().into_bytes()), 0),
        (
            "a tree over the process's bound and at the tree's",
            Some((tree_row("kestrike-0a1b", tree_at, half) + &within).into_bytes()),
            0,
        ),
        (
            "a tree one KiB over the tree's bound",
            Some((tree_row("kestrike-0a1b", tree_at + 1, half) + &within).into_bytes()),
            1,
        ),
        (
            "a row with no own peak",
            Some((format!("kestrike-0a1b\texit 0\t{half}\n") + &within).into_bytes()),
            1,
        ),
        (
            "an own peak above its tree's",
            Some((tree_row("kestrike-0a1b", half, half + 1) + &within).into_bytes()),
            1,
        ),
        (
            "an own peak beside a signal's end",
            Some((format!("kestrike-0a1b\tsignal 9\t{half}\t{half}\n") + &within).into_bytes()),
            1,
        ),
        (
            "one KiB over the bound",
            Some((lib(over) + &within).into_bytes()),
            1,
        ),
        (
            "another process over the bound",
            Some((valid.clone() + &row("kestrike_bind-2c3d", over)).into_bytes()),
            0,
        ),
        (
            "a second row of the library over the bound",
            Some((valid.clone() + &row("kestrike-4e5f", over)).into_bytes()),
            1,
        ),
        (
            "net_unit at the bound",
            Some(
                (lib(half) + &net(at) + &failover(half) + &storage(half) + &cell(half))
                    .into_bytes(),
            ),
            0,
        ),
        (
            "net_unit over the bound",
            Some(
                (lib(half) + &net(over) + &failover(half) + &storage(half) + &cell(half))
                    .into_bytes(),
            ),
            1,
        ),
        (
            "failover_unit at the bound",
            Some(
                (lib(half) + &net(half) + &failover(at) + &storage(half) + &cell(half))
                    .into_bytes(),
            ),
            0,
        ),
        (
            "failover_unit over the bound",
            Some(
                (lib(half) + &net(half) + &failover(over) + &storage(half) + &cell(half))
                    .into_bytes(),
            ),
            1,
        ),
        (
            "storage_unit at the bound",
            Some(
                (lib(half) + &net(half) + &failover(half) + &storage(at) + &cell(half))
                    .into_bytes(),
            ),
            0,
        ),
        (
            "storage_unit over the bound",
            Some(
                (lib(half) + &net(half) + &failover(half) + &storage(over) + &cell(half))
                    .into_bytes(),
            ),
            1,
        ),
        (
            "cell_unit at the bound",
            Some(
                (lib(half) + &net(half) + &failover(half) + &storage(half) + &cell(at))
                    .into_bytes(),
            ),
            0,
        ),
        (
            "cell_unit over the bound",
            Some(
                (lib(half) + &net(half) + &failover(half) + &storage(half) + &cell(over))
                    .into_bytes(),
            ),
            1,
        ),
        (
            "no row of cell_unit",
            Some((lib(half) + &net(half) + &failover(half) + &storage(half) + &other).into_bytes()),
            1,
        ),
        (
            "no row of the library",
            Some((within.clone() + &other).into_bytes()),
            1,
        ),
        (
            "no row of net_unit",
            Some(
                (lib(half) + &failover(half) + &storage(half) + &cell(half) + &other).into_bytes(),
            ),
            1,
        ),
        (
            "no row of failover_unit",
            Some((lib(half) + &net(half) + &storage(half) + &cell(half) + &other).into_bytes()),
            1,
        ),
        (
            "no row of storage_unit",
            Some((lib(half) + &net(half) + &failover(half) + &cell(half) + &other).into_bytes()),
            1,
        ),
        ("an empty record", Some(vec![]), 1),
        (
            "a row cut short",
            Some((within.clone() + lib(at).trim_end_matches('\n')).into_bytes()),
            1,
        ),
        ("a negative peak", Some((lib(-1) + &within).into_bytes()), 1),
        (
            "carriage returns",
            Some(valid.replace('\n', "\r\n").into_bytes()),
            1,
        ),
        ("bytes that are no UTF-8", Some(invalid), 1),
        ("no file", None, 1),
    ];
    for (name, data, code) in records {
        let lane = Lane::new();
        made(&lane.path("evidence"));
        if let Some(data) = &data {
            new_file(&lane.path("evidence/peak-rss.txt"), data);
        }
        new_file(&lane.path("evidence/run.txt"), RAN.as_bytes());
        let fixture = lane.path("workspace");
        tool::stand_in_peak(&fixture, &host, None);
        let mut bash = lane.command("bash");
        bash.current_dir(fixture).args(["-c", &format!(
            "fail() {{ echo \"$1\"; exit 1; }}\nsummary() {{ echo \"${{1#- }}\"; }}\nLIBRARY_PEAK_MIB={mib}\nLIBRARY_TREE_PEAK_MIB={tree_mib}\n{processes}\n{bound}\npeak_bound\n"
        )]);
        let judged = lane.run(bash);
        assert_eq!(
            (judged.code, judged.stderr.as_str()),
            (Some(code), ""),
            "{name}: {judged:?}"
        );
        let refusals = workspace_credit(
            &lane,
            "peak-rss.txt",
            data.as_deref(),
            "peak-rss.txt that the receipt binds",
        );
        let mut reason =
            "no peak-rss.txt that the receipt binds shows each library test process within its bounds"
                .to_string();
        if code != 0 && data.is_some() {
            let said = judged
                .stdout
                .lines()
                .last()
                .expect("the lane gives a reason");
            if name == "bytes that are no UTF-8" {
                let prefix = "peak-rss.txt is not UTF-8 text: ";
                assert!(
                    said.strip_prefix(prefix)
                        .is_some_and(|detail| !detail.is_empty()),
                    "{said}"
                );
                assert_eq!(refusals.len(), 1, "{refusals:?}");
                let credit_prefix = format!("{reason}: {prefix}");
                assert!(
                    refusals[0]
                        .strip_prefix(&credit_prefix)
                        .is_some_and(|detail| !detail.is_empty()),
                    "{refusals:?}"
                );
                continue;
            }
            reason.push_str(&format!(": {said}"));
        }
        assert_eq!(
            refusals,
            if code == 0 { vec![] } else { vec![reason] },
            "{name}"
        );
    }
}

/// The workspace lane records the commit of the tree it runs in as the last line of its pins,
/// `- commit <id>`, by the two commands of its script that the case cuts out and runs. In a
/// repository with one commit the line names that commit, as Git itself names it to the case,
/// also under a caller's `GIT_DIR` that names a second repository with a commit of its own:
/// a lane that records what the caller's variable names would hold a stored run to another
/// tree's commit. In a directory that is no repository the pins hold their other lines and
/// no such line, and the commands still end well, so a lane that cannot read its commit
/// records none and does not stop.
#[test]
fn the_workspace_lane_records_the_commit_of_its_own_tree_as_the_last_line_of_its_pins() {
    let script = lane_script();
    let recorded = first(
        "(?m)^  made=\\$\\(env [^\n]*\n[^\n]*\n  printf '%s\\\\n' \"\\$\\{PINS\\[@\\]\\}\" [^\n]*\n",
        &script,
    );
    let lane = Lane::new();
    let git = |directory: &str, words: &[&str]| {
        let mut git = std::process::Command::new("git");
        git.arg("-C").arg(lane.path(directory)).args(words);
        git.env_remove("GIT_DIR").env_remove("GIT_WORK_TREE");
        let ended = git.output().expect("git starts");
        assert!(ended.status.success(), "{words:?}: {ended:?}");
        String::from_utf8(ended.stdout).expect("git prints UTF-8")
    };
    let told = [
        "-c",
        "user.name=lane",
        "-c",
        "user.email=lane@example.invalid",
    ];
    for directory in ["tree", "other", "bare"] {
        made(&lane.path(directory));
    }
    for directory in ["tree", "other"] {
        git(directory, &["init", "-q", "--template="]);
        let commit = ["commit", "-q", "--allow-empty", "-m", directory];
        git(directory, &[&told[..], &commit[..]].concat());
    }
    let head = |directory: &str| git(directory, &["rev-parse", "HEAD"]).trim().to_owned();
    assert_ne!(head("tree"), head("other"), "two commits");
    let elsewhere = lane.path("other/.git");
    for (directory, named, wanted) in [
        (
            "tree",
            None,
            format!("- rustc 1.99.0\n- commit {}\n", head("tree")),
        ),
        (
            "tree",
            Some(&elsewhere),
            format!("- rustc 1.99.0\n- commit {}\n", head("tree")),
        ),
        ("bare", None, "- rustc 1.99.0\n".to_owned()),
    ] {
        let evidence = lane.path(&format!("evidence-{directory}-{}", named.is_some()));
        made(&evidence);
        let mut bash = lane.command("bash");
        bash.args([
            "-euo",
            "pipefail",
            "-c",
            &format!("PINS=('- rustc 1.99.0')\nEVIDENCE=$1\n{}", &recorded[0]),
            "bash",
        ]);
        bash.arg(&evidence).current_dir(lane.path(directory));
        bash.env("GIT_CEILING_DIRECTORIES", lane.path(""));
        match named {
            Some(named) => bash.env("GIT_DIR", named),
            None => bash.env_remove("GIT_DIR"),
        };
        let ran = lane.run_within(bash, Duration::from_secs(30));
        assert_eq!(ran.code, Some(0), "{directory}: {ran:?}");
        let pins = std::fs::read_to_string(evidence.join("pins.txt")).expect("the pins read");
        assert_eq!(pins, wanted, "{directory} under {named:?}");
    }
}
