//! `kestrike-client` refuses its words before any effect, answers `check`
//! with one line, runs the stop's words and reads the end record, and ends
//! a start whose mappings are absent ahead of any stage. These tests spawn
//! the built binary through `CARGO_BIN_EXE_kestrike-client`; a start that
//! comes up needs a device, and runs in the host exercise.
#![cfg(all(target_os = "linux", target_pointer_width = "64"))]

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

#[path = "../src/scratch.rs"]
mod scratch;

fn scratch(name: &str) -> PathBuf {
    scratch::own_dir(&std::env::temp_dir(), &format!("client-cli-{name}"), 0o700)
}

fn client(args: &[&OsStr]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_kestrike-client"))
        .env_clear()
        .args(args)
        .output()
        .unwrap()
}

/// The words of `step` for the client `state` addresses, with `mappings` and one routed peer.
fn start<'a>(step: &'a str, state: &'a Path, mappings: &'a Path) -> Vec<&'a OsStr> {
    let words = [
        "--peer",
        "10.0.2.7:9000",
        "--pool",
        "packet-receive:1024x16384",
        "--pool",
        "packet-header:512x4096",
        "--page",
        "2M",
        "--node",
        "0",
        "--reserve",
        "600",
        "--descriptors",
        "256",
        "--batch",
        "8",
        "--port",
        "9000",
        "--hugepage-dir",
        "/dev/hugepages",
        "--recovery-ms",
        "30000",
        "--teardown-ms",
        "60000",
        "--no-iommu",
        "refused",
    ];
    let head = [
        step.as_ref(),
        "--state".as_ref(),
        state.as_os_str(),
        "--mappings".as_ref(),
        mappings.as_os_str(),
    ];
    head.into_iter()
        .chain(words.into_iter().map(OsStr::new))
        .collect()
}

/// The free hugepages of each page size as an end record holds them, read
/// as the program reads them; `None` where this host shows no readable count.
fn host_count() -> Option<String> {
    let mut sizes = Vec::new();
    for entry in fs::read_dir("/sys/kernel/mm/hugepages").ok()? {
        let entry = entry.ok()?;
        let name = entry.file_name().into_string().ok()?;
        let size: u64 = name
            .strip_prefix("hugepages-")?
            .strip_suffix("kB")?
            .parse()
            .ok()?;
        let count = fs::read_to_string(entry.path().join("free_hugepages")).ok()?;
        sizes.push((size, count.trim().parse::<u64>().ok()?));
    }
    sizes.sort_unstable();
    let pairs = sizes
        .iter()
        .map(|(size, count)| format!("{size}kB:{count}"));
    Some(pairs.collect::<Vec<_>>().join(","))
}

/// An end record of a `word` start with the three counts `counts`, in
/// order, and `held` as the release's outcome.
fn end_record(state: &Path, word: &str, counts: [&str; 3], held: &str) {
    let [first, second, third] = counts;
    let ready = word == "serve";
    let failed = if ready { "none" } else { "Stations" };
    let text = format!(
        "format=1\nword={word}\nready={ready}\nfailed={failed}\nheld={held}\nfirst={first}\nsecond={second}\nthird={third}\nok=true\n"
    );
    fs::write(state.join("end"), text).unwrap();
}

fn result(ok: bool, reason: &str) -> String {
    format!(
        "RESULT {{\"ok\": {ok}, \"open\": null, \"reason_code\": {reason}, \"format_version\": null, \"first_hit_ms\": null, \"refill_s\": null}}\n"
    )
}

fn entries(dir: &Path) -> Vec<String> {
    let names = fs::read_dir(dir).unwrap();
    let mut names: Vec<_> = names
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// Every refused command line exits 2 with the usage line, prints nothing
/// on standard output and leaves the state directory it names as it was: no
/// first word, an unknown step, a start without one of its words, with an
/// unknown word, with a word outside its grammar or with words behind `--`,
/// a stop without its words, and a check with a word it does not take.
#[test]
fn every_refused_command_line_exits_two_with_the_usage_before_any_effect() {
    let dir = scratch("refused");
    let mappings = dir.join("mappings");
    let good = start("serve", &dir, &mappings);
    let state = dir.as_os_str();
    let mut lines: Vec<Vec<&OsStr>> = vec![
        vec![],
        vec!["run".as_ref(), "--state".as_ref(), state],
        vec!["serve".as_ref(), "--state".as_ref(), state],
        vec!["stop".as_ref(), "--state".as_ref(), state],
        vec!["stop".as_ref(), "--state".as_ref(), state, "--".as_ref()],
        vec!["stop".as_ref(), "--".as_ref(), "true".as_ref()],
        vec!["check".as_ref()],
        vec![
            "check".as_ref(),
            "--state".as_ref(),
            state,
            "--fast".as_ref(),
        ],
    ];
    let mut without_page = good.clone();
    let at = good.iter().position(|word| *word == "--page").unwrap();
    without_page.drain(at..at + 2);
    lines.push(without_page);
    let mut unknown = good.clone();
    unknown.extend(["--verbose", "1"].map(OsStr::new));
    lines.push(unknown);
    let mut malformed = good.clone();
    malformed[at + 1] = "4K".as_ref();
    lines.push(malformed);
    let mut behind = start("start-fail", &dir, &mappings);
    behind.extend(["--", "true"].map(OsStr::new));
    lines.push(behind);
    for line in lines {
        let output = client(&line);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{line:?}: {stderr}");
        assert!(
            stderr.contains("usage: kestrike-client serve|start-fail"),
            "{line:?}: {stderr}"
        );
        assert!(output.stdout.is_empty(), "{line:?}");
        assert_eq!(entries(&dir), Vec::<String>::new(), "{line:?}");
    }
    let _ = fs::remove_dir_all(&dir);
}

/// `check` exits 0 with one `RESULT` line. Over a state directory with no
/// end record `ok` is false; over the record of a served start whose first
/// count is the host's and whose release ran to its end it is true; a first
/// count that differs from the host's and a held release each make it false
/// with their reason. A host that shows no readable count answers every
/// record with `check:count`.
#[test]
fn check_prints_one_result_line_and_exits_zero() {
    let dir = scratch("check");
    let check = || {
        let output = client(&["check".as_ref(), "--state".as_ref(), dir.as_os_str()]);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(0), "{stderr}");
        String::from_utf8(output.stdout).unwrap()
    };
    let Some(host) = host_count() else {
        assert_eq!(check(), result(false, "\"check:count\""));
        let _ = fs::remove_dir_all(&dir);
        return;
    };
    assert_eq!(check(), result(false, "\"check:record\""));
    end_record(&dir, "serve", [&host, &host, &host], "Undo");
    assert_eq!(check(), result(false, "\"check:release\""));
    let other = format!("{host},1kB:1");
    end_record(&dir, "serve", [&other, &other, &other], "none");
    assert_eq!(check(), result(false, "\"check:unequal\""));
    // Another process of the host can take or return a hugepage between the
    // two reads; the equal case holds on a turn the host's count stood still.
    let mut equal = None;
    for _ in 0..5 {
        let before = host_count().unwrap();
        end_record(&dir, "serve", [&before, &before, &before], "none");
        let line = check();
        if host_count().as_deref() == Some(before.as_str()) {
            equal = Some(line);
            break;
        }
    }
    assert_eq!(equal, Some(result(true, "null")));
    let _ = fs::remove_dir_all(&dir);
}

/// `stop` runs the words behind `--` and exits 0 only where they ended at 0
/// and the end record reads a served start whose release ran to its end,
/// whose third count equals the first and whose second is lower. Words that
/// end otherwise or cannot run, an absent record, a failed start's record,
/// a held release and counts that did not return each end it at 1.
#[test]
fn stop_runs_its_words_and_ends_at_zero_only_behind_a_served_start_that_freed() {
    let dir = scratch("stop");
    let marker = dir.join("stopped");
    let stop = |words: &[&OsStr]| {
        let head = [
            "stop".as_ref(),
            "--state".as_ref(),
            dir.as_os_str(),
            "--".as_ref(),
        ];
        let line: Vec<&OsStr> = head.into_iter().chain(words.iter().copied()).collect();
        let output = client(&line);
        assert!(output.stdout.is_empty());
        output.status.code()
    };
    let (ten, six, nine) = (
        "2048kB:10,1048576kB:0",
        "2048kB:6,1048576kB:0",
        "2048kB:9,1048576kB:0",
    );
    assert_eq!(stop(&["true".as_ref()]), Some(1), "no end record");
    end_record(&dir, "serve", [ten, six, ten], "none");
    assert_eq!(stop(&["touch".as_ref(), marker.as_os_str()]), Some(0));
    assert!(marker.exists(), "the words ran");
    assert_eq!(stop(&["false".as_ref()]), Some(1), "the words ended at 1");
    let absent = dir.join("no-such-program");
    assert_eq!(stop(&[absent.as_os_str()]), Some(1), "the words cannot run");
    for (word, counts, held) in [
        ("start-fail", [ten, six, ten], "none"),
        ("serve", [ten, six, ten], "PortStop"),
        ("serve", [ten, six, nine], "none"),
        ("serve", [ten, ten, ten], "none"),
        ("serve", ["unread", six, ten], "none"),
    ] {
        end_record(&dir, word, counts, held);
        assert_eq!(
            stop(&["true".as_ref()]),
            Some(1),
            "{word} {counts:?} {held}"
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

/// A start whose mappings cannot be read ends at 1 ahead of any stage: it
/// removes the records an earlier start left, publishes none and prints
/// nothing on standard output, whether the mappings' directory is absent or
/// holds no `mappings` file, for `serve` and for `start-fail` alike.
#[test]
fn a_start_whose_mappings_are_absent_removes_the_old_records_and_ends_at_one() {
    let dir = scratch("unbound");
    let bound = dir.join("bound");
    fs::create_dir(&bound).unwrap();
    let state = dir.join("state");
    fs::create_dir(&state).unwrap();
    let counts = ["2048kB:10", "2048kB:6", "2048kB:10"];
    for step in ["serve", "start-fail"] {
        for mappings in [bound.join("mappings"), dir.join("absent/mappings")] {
            end_record(&state, "serve", counts, "none");
            fs::write(state.join("ready"), "format=1\nword=serve\n").unwrap();
            let output = client(&start(step, &state, &mappings));
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert_eq!(output.status.code(), Some(1), "{step}: {stderr}");
            assert!(stderr.contains("the mappings"), "{step}: {stderr}");
            assert!(output.stdout.is_empty(), "{step}");
            assert_eq!(entries(&state), Vec::<String>::new(), "{step}");
        }
    }
    let _ = fs::remove_dir_all(&dir);
}
