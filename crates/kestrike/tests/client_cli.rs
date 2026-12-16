//! `kestrike-client` refuses its words before any effect, answers `check`
//! with one line, runs the stop's words for a served start that is up and
//! reads the end record behind them, and ends a start that cannot read its
//! mappings ahead of any stage. These tests spawn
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

/// Writes at `path` an end record of a `word` start with the three counts
/// `counts`, in order, and `held` as the release's outcome.
fn end_record(path: &Path, word: &str, counts: [&str; 3], held: &str) {
    let [first, second, third] = counts;
    let ready = word == "serve";
    let failed = if ready { "none" } else { "Stations" };
    let text = format!(
        "format=1\nword={word}\nready={ready}\nfailed={failed}\nheld={held}\nfirst={first}\nsecond={second}\nthird={third}\nok=true\n"
    );
    fs::write(path, text).unwrap();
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
/// a stop without its words, and a check with a word it does not take or
/// with a state directory that is no absolute path.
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
        vec!["check".as_ref(), "--state".as_ref(), "state".as_ref()],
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

/// `count` with one page fewer on its first page size that has one;
/// `None` for a count with no free page.
fn lowered(count: &str) -> Option<String> {
    let mut lowered = None;
    let pairs = count.split(',').map(|pair| {
        let (size, pages) = pair.split_once("kB:").unwrap();
        let pages: u64 = pages.parse().unwrap();
        if pages > 0 && lowered.is_none() {
            lowered = Some(());
            return format!("{size}kB:{}", pages - 1);
        }
        pair.to_owned()
    });
    let pairs = pairs.collect::<Vec<_>>().join(",");
    lowered.map(|()| pairs)
}

/// `check` exits 0 with one `RESULT` line. Over a state directory with no
/// end record `ok` is false. Over the record of a served start whose first
/// count is the host's, whose second is lower and whose release ran to its
/// end it is true; where this host has no free hugepage, so that no second
/// count can be lower, the same record reads a start that did not meet its
/// rule. A first count that differs from the host's makes it false with
/// its reason. A host that shows no readable count answers every record
/// with `check:count`.
#[test]
fn check_prints_one_result_line_and_exits_zero() {
    let dir = scratch("check");
    let end = dir.join("end");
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
    let other = format!("{host},1kB:1");
    end_record(&end, "serve", [&other, &other, &other], "none");
    assert_eq!(check(), result(false, "\"check:unequal\""));
    // Another process of the host can take or return a hugepage between the
    // two reads; the equal case holds on a turn the host's count stood still.
    let mut equal = None;
    for _ in 0..5 {
        let first = host_count().unwrap();
        let (second, expected) = match lowered(&first) {
            Some(second) => (second, result(true, "null")),
            None => (first.clone(), result(false, "\"check:start\"")),
        };
        end_record(&end, "serve", [&first, &second, &first], "none");
        let line = check();
        if host_count().as_deref() == Some(first.as_str()) {
            equal = Some((line, expected));
            break;
        }
    }
    let (line, expected) = equal.expect("the host's count stood still on one of five turns");
    assert_eq!(line, expected);
    let _ = fs::remove_dir_all(&dir);
}

/// `stop` runs the words behind `--` only where a served start is up, with
/// its ready record standing and no end record, and exits 0 only where the
/// words ended at 0 and the end record they left reads a served start
/// whose release ran to its end, whose third count equals the first and
/// whose second is lower. No ready record, an end record that stands ahead
/// of the words, words that end otherwise or cannot run, no end record
/// behind them, a failed start's record, a start that reported no ready, a
/// held release and counts that did not return each end it at 1.
#[test]
fn stop_runs_its_words_for_a_served_start_and_reads_the_end_record_behind_them() {
    let dir = scratch("stop");
    let (ready, end, planted) = (dir.join("ready"), dir.join("end"), dir.join("planted"));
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
    // The words a unit's stop stands for here: they leave the planted end record.
    let ended: [&OsStr; 3] = ["cp".as_ref(), planted.as_os_str(), end.as_os_str()];
    let (ten, six, nine) = (
        "2048kB:10,1048576kB:0",
        "2048kB:6,1048576kB:0",
        "2048kB:9,1048576kB:0",
    );
    end_record(&planted, "serve", [ten, six, ten], "none");
    assert_eq!(stop(&ended), Some(1), "no ready record: no start is up");
    assert!(!end.exists(), "the words did not run");
    fs::write(&ready, "format=1\nword=serve\n").unwrap();
    assert_eq!(stop(&ended), Some(0));
    assert!(end.exists(), "the words ran");
    assert_eq!(
        stop(&ended),
        Some(1),
        "an end record stands ahead of the words"
    );
    fs::remove_file(&end).unwrap();
    // Words that leave the same end record and end at 1.
    let failing = "cp \"$1\" \"$2\"; exit 1";
    let failed: [&OsStr; 5] = [
        "sh".as_ref(),
        "-c".as_ref(),
        failing.as_ref(),
        "sh".as_ref(),
        planted.as_os_str(),
    ];
    let failed: Vec<&OsStr> = failed.into_iter().chain([end.as_os_str()]).collect();
    assert_eq!(stop(&failed), Some(1), "the words ended at 1");
    assert!(end.exists(), "the failing words left the record");
    fs::remove_file(&end).unwrap();
    let absent = dir.join("no-such-program");
    assert_eq!(stop(&[absent.as_os_str()]), Some(1), "the words cannot run");
    assert_eq!(
        stop(&["true".as_ref()]),
        Some(1),
        "no end record behind the words"
    );
    for (word, counts, held) in [
        ("start-fail", [ten, six, ten], "none"),
        ("serve", [ten, six, ten], "PortStop"),
        ("serve", [ten, six, nine], "none"),
        ("serve", [ten, ten, ten], "none"),
        ("serve", ["unread", six, ten], "none"),
        ("serve", [ten, "unasked", ten], "none"),
    ] {
        end_record(&planted, word, counts, held);
        assert_eq!(stop(&ended), Some(1), "{word} {counts:?} {held}");
        fs::remove_file(&end).unwrap();
    }
    end_record(&planted, "serve", [ten, six, ten], "none");
    let unready = fs::read_to_string(&planted)
        .unwrap()
        .replace("ready=true", "ready=false");
    fs::write(&planted, unready).unwrap();
    assert_eq!(stop(&ended), Some(1), "a start that reported no ready");
    let _ = fs::remove_dir_all(&dir);
}

/// A start that cannot run ends at 1 ahead of any stage and prints nothing
/// on standard output, for `serve` and for `start-fail` alike. One whose
/// mappings' directory holds no `mappings` file removes, under the lock it
/// took, the records an earlier start left, and publishes none, with or
/// without such records. One whose mappings' directory is absent takes no
/// lock and leaves the records. One whose state directory is absent says
/// so. One refused by the lock another holder has leaves the records as
/// they are.
#[test]
fn a_start_that_cannot_run_ends_at_one_ahead_of_any_stage() {
    let dir = scratch("unbound");
    let bound = dir.join("bound");
    fs::create_dir(&bound).unwrap();
    let state = dir.join("state");
    fs::create_dir(&state).unwrap();
    let counts = ["2048kB:10", "2048kB:6", "2048kB:10"];
    let plant = || {
        end_record(&state.join("end"), "serve", counts, "none");
        fs::write(state.join("ready"), "format=1\nword=serve\n").unwrap();
    };
    let refused = |step: &str, state: &Path, mappings: &Path, reason: &str| {
        let output = client(&start(step, state, mappings));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{step}: {stderr}");
        assert!(stderr.contains(reason), "{step}: {stderr}");
        assert!(output.stdout.is_empty(), "{step}");
    };
    for step in ["serve", "start-fail"] {
        for (mappings, reason) in [
            (bound.join("mappings"), "the mappings: "),
            (dir.join("absent/mappings"), "the mappings' directory: "),
        ] {
            // A start removes the records under the lock alone: one that cannot take the lock leaves them.
            let locked = mappings.parent().unwrap().is_dir();
            for planted in [true, false] {
                if planted {
                    plant();
                }
                refused(step, &state, &mappings, reason);
                let left: &[&str] = if planted && !locked {
                    &["end", "ready"]
                } else {
                    &[]
                };
                assert_eq!(entries(&state), left, "{step} {reason}");
                for name in left {
                    fs::remove_file(state.join(name)).unwrap();
                }
            }
        }
        let absent = dir.join("no-state");
        refused(
            step,
            &absent,
            &bound.join("mappings"),
            "--state names no directory",
        );
        assert!(!absent.exists(), "{step}");
        // Another start, here this process, holds the lock of the mappings' directory.
        let held = kestrike::bind::OwnerLock::acquire(&bound).unwrap();
        plant();
        refused(
            step,
            &state,
            &bound.join("mappings"),
            "another holder has the lock",
        );
        assert_eq!(entries(&state), ["end", "ready"], "{step}");
        drop(held);
    }
    let _ = fs::remove_dir_all(&dir);
}
