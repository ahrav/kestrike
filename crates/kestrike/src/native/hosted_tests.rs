//! The program's steps over scripted stages and a scripted count reader:
//! the words, the three counts with the status each step ends at, the two
//! records, the check's line, and, in a process of its own, the service
//! manager's ready and stop reaching a served start.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::bringup::{ReleaseStage, Stage};
use super::bringup_tests::{self, Plant, Process};
use super::dataplane_tests::mappings;
use super::hosted::{Free, Start, Step, check, free_hugepages, guarded, parse, started};
use crate::storage::test_platform::TestPlatform;

/// The libtest ID of the case that takes SIGTERM, under which a child process runs its body.
const SERVED: &str =
    "native::hosted_tests::the_service_manager_s_ready_and_stop_reach_a_served_start";
/// The libtest ID of the case whose start cannot tell the service manager.
const UNTOLD: &str = "native::hosted_tests::a_served_start_that_cannot_tell_the_service_manager_releases_and_ends_at_one";
const DEADLINE: Duration = Duration::from_secs(60);

/// A peer the fixture's inventory records a next hop for, and one it records none for.
const ROUTED: &str = "10.0.2.7:9000";
const UNROUTED: &str = "10.0.3.3:9000";

fn scratch(name: &str) -> PathBuf {
    crate::scratch::own_dir(&std::env::temp_dir(), &format!("hosted-{name}"), 0o700)
}

/// The words of `step` for the client `state` addresses and `peer`, with
/// the size words of the bring-up cases' configuration.
fn words(step: &str, state: &Path, peer: &str) -> Vec<OsString> {
    let state = state.to_str().unwrap();
    let words = [
        step,
        "--state",
        state,
        "--mappings",
        "/var/lib/kestrike/client/mappings",
        "--peer",
        peer,
        "--pool",
        "read-response:8x16384",
        "--pool",
        "packet-receive:8x16384",
        "--pool",
        "packet-header:8x4096",
        "--page",
        "2M",
        "--node",
        "0",
        "--reserve",
        "2",
        "--descriptors",
        "6",
        "--batch",
        "4",
        "--port",
        "7000",
        "--hugepage-dir",
        "/dev/hugepages",
        "--recovery-ms",
        "60000",
        "--teardown-ms",
        "45000",
        "--no-iommu",
        "refused",
    ];
    words.map(OsString::from).to_vec()
}

fn start_of(step: &str, state: &Path, peer: &str) -> Start {
    match parse(words(step, state, peer)) {
        Ok(Step::Serve(start) | Step::StartFail(start)) => start,
        other => panic!("the words name a start: {other:?}"),
    }
}

/// A count of `pages` free 2 MiB pages and no free 1 GiB page.
fn free(pages: u64) -> Option<Free> {
    Some(Free::from([(2048, pages), (1_048_576, 0)]))
}

/// The pairs of `state`'s record `name`, in the file's order.
fn record(state: &Path, name: &str) -> Vec<(String, String)> {
    let text = std::fs::read_to_string(state.join(name)).unwrap();
    let pair = |line: &str| {
        let (key, value) = line.split_once('=').unwrap();
        (key.to_owned(), value.to_owned())
    };
    text.lines().map(pair).collect()
}

fn value(record: &[(String, String)], key: &str) -> String {
    let found = record.iter().find(|(name, _)| name == key);
    found.map_or_else(
        || panic!("the record holds {key}"),
        |(_, value)| value.clone(),
    )
}

/// One start of `step` over fresh scripted stages with `fail` and `plant`,
/// reading `counts` in order: whether it ended by its rule for 0, and
/// whether its ready step ran. `ready` is what that step answers.
fn run_start(
    step: &str,
    state: &Path,
    peer: &str,
    (fail, plant): (Option<Stage>, Option<Plant>),
    counts: &[Option<Free>],
    ready: bool,
) -> (bool, bool) {
    let mut process = Process::new();
    process.script.fail.set(fail);
    process.script.plant.set(plant);
    let mut counts = VecDeque::from(counts.to_vec());
    let mut read = || counts.pop_front().expect("a count the case scripted");
    let mut reported = false;
    let (_, ok) = started(
        step == "serve",
        &start_of(step, state, peer),
        &mappings(false),
        &mut process.stages,
        TestPlatform::heap(4096),
        process.supervisor.clone(),
        &mut read,
        |_| {
            reported = true;
            ready
        },
    );
    assert!(counts.is_empty(), "the start read every scripted count");
    (ok, reported)
}

/// A start's words give every field of the bring-up cases' configuration,
/// and each step refuses a missing, repeated, unknown or malformed word.
#[test]
fn a_start_s_words_give_the_configuration_and_each_malformed_word_is_refused() {
    let state = Path::new("/var/lib/kestrike/client/state");
    let start = start_of("serve", state, ROUTED);
    assert_eq!(start.config(), bringup_tests::config());
    assert_eq!(start.state, state);
    let fail = parse(words("start-fail", state, UNROUTED));
    assert!(matches!(fail, Ok(Step::StartFail(_))), "{fail:?}");

    let good = words("serve", state, ROUTED);
    let name_of = |at: usize| good[at].to_str().unwrap().to_owned();
    // Each option of a start, taken out with its value, and given a second time.
    for at in (1..good.len()).step_by(2) {
        let mut without = good.clone();
        without.drain(at..at + 2);
        let repeats = good[1..]
            .chunks(2)
            .filter(|pair| pair[0] == good[at])
            .count();
        assert_eq!(
            parse(without).is_err(),
            repeats == 1,
            "without {}",
            name_of(at)
        );
        let mut twice = good.clone();
        twice.extend_from_slice(&good[at..at + 2]);
        let many = ["--peer", "--pool"].contains(&name_of(at).as_str());
        assert_eq!(parse(twice).is_ok(), many, "a second {}", name_of(at));
    }
    let with = |name: &str, value: &str| {
        let mut words = good.clone();
        let at = words.iter().position(|word| word == name).unwrap();
        words[at + 1] = value.into();
        parse(words)
    };
    for (name, value) in [
        ("--mappings", "/var/lib/kestrike/client/other"),
        ("--peer", "10.0.2.7"),
        ("--peer", "10.0.2:9000"),
        ("--pool", "packets:8x16384"),
        ("--pool", "read-response:8"),
        ("--page", "4K"),
        ("--node", "100000"),
        ("--reserve", "-1"),
        ("--batch", "four"),
        ("--port", "70000"),
        ("--recovery-ms", "1s"),
        ("--no-iommu", "maybe"),
    ] {
        assert!(with(name, value).is_err(), "{name} {value}");
    }
    let line = |words: &[&str]| parse(words.iter().map(OsString::from));
    for refused in [
        &[][..],
        &["run"],
        &["serve", "--state"],
        &["serve", "--verbose", "1"],
        &["stop", "--state", "/s"],
        &["stop", "--state", "/s", "--"],
        &["stop", "--", "true"],
        &["check"],
        &["check", "--state", "/s", "--", "true"],
        &["check", "--state", "/s", "--state", "/t"],
    ] {
        assert!(line(refused).is_err(), "{refused:?}");
    }
    let mut behind = good.clone();
    behind.extend(["--", "true"].map(OsString::from));
    assert!(parse(behind).is_err(), "a start takes no words behind --");
    let stop = line(&["stop", "--state", "/s", "--", "systemctl", "stop", "unit"]);
    let words = ["systemctl", "stop", "unit"].map(OsString::from).to_vec();
    let state = PathBuf::from("/s");
    assert_eq!(stop, Ok(Step::Stop { state, words }));
    let state = PathBuf::from("/s");
    assert_eq!(line(&["check", "--state", "/s"]), Ok(Step::Check { state }));
}

/// A `serve` that comes up and is stopped reads its three counts, publishes
/// the ready record with each stage's time and the end record, and ends by
/// its rule for 0: the second count lower, the third equal to the first.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_serve_that_comes_up_and_stops_records_its_three_counts_and_ends_at_zero() {
    let state = scratch("serve");
    let counts = [free(10), free(6), free(10)];
    let (ok, reported) = run_start("serve", &state, ROUTED, (None, None), &counts, true);
    assert!(ok && reported);
    let ready = record(&state, "ready");
    let keys: Vec<_> = ready.iter().map(|(key, _)| key.as_str()).collect();
    let stages: Vec<_> = bringup_tests::UP
        .map(|stage| format!("us.{stage:?}"))
        .to_vec();
    let head = ["format", "word", "first", "second", "start_us"];
    let expected: Vec<_> = head
        .into_iter()
        .chain(stages.iter().map(String::as_str))
        .collect();
    assert_eq!(
        keys, expected,
        "the ready record names each stage, in order"
    );
    assert_eq!(value(&ready, "first"), "2048kB:10,1048576kB:0");
    assert_eq!(value(&ready, "second"), "2048kB:6,1048576kB:0");
    let numbers = ready[4..]
        .iter()
        .all(|(_, value)| value.parse::<u64>().is_ok());
    assert!(numbers, "each time is a count of microseconds: {ready:?}");
    let end = record(&state, "end");
    let read = |key| value(&end, key);
    let facts = ["format", "word", "ready", "failed", "held", "third", "ok"].map(read);
    let expected = [
        "1",
        "serve",
        "true",
        "none",
        "none",
        "2048kB:10,1048576kB:0",
        "true",
    ];
    assert_eq!(facts, expected);
    assert_eq!(read("first"), value(&ready, "first"));
    assert_eq!(read("second"), value(&ready, "second"));
    let _ = std::fs::remove_dir_all(&state);
}

/// A `serve` ends otherwise than at 0 where a count did not return or was
/// unread, where the second count is no lower, where ready went unreported
/// and where the release held; the end record says which.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_serve_whose_counts_do_not_return_or_whose_release_holds_ends_at_one() {
    let held = Some(Plant::Refuse(ReleaseStage::HeaderPool));
    let rows = [
        ([free(10), free(6), free(9)], None, true, "none"),
        ([free(10), free(10), free(10)], None, true, "none"),
        ([free(10), free(11), free(10)], None, true, "none"),
        ([free(10), None, free(10)], None, true, "none"),
        ([None, free(6), free(10)], None, true, "none"),
        ([free(10), free(6), None], None, true, "none"),
        ([free(10), free(6), free(10)], None, false, "none"),
        ([free(10), free(6), free(10)], held, true, "HeaderPool"),
    ];
    for (counts, plant, ready, holds) in rows {
        let state = scratch("serve-refused");
        let (ok, reported) = run_start("serve", &state, ROUTED, (None, plant), &counts, ready);
        assert!(!ok && reported, "{counts:?} {plant:?}");
        let end = record(&state, "end");
        let facts = ["ready", "held", "ok"].map(|key| value(&end, key));
        assert_eq!(facts, [&ready.to_string(), holds, "false"], "{counts:?}");
        let _ = std::fs::remove_dir_all(&state);
    }
}

/// A `start-fail`, a start whose peer has no recorded next hop, fails at
/// the stations stage behind the started port, reads its second count
/// where the release begins, publishes no ready record and ends by its rule
/// for 0. A start that fails elsewhere, one that comes up and one whose
/// counts do not return end otherwise.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_whose_peer_has_no_next_hop_fails_at_its_stations_and_ends_at_zero() {
    let state = scratch("start-fail");
    let counts = [free(10), free(6), free(10)];
    let (ok, reported) = run_start("start-fail", &state, UNROUTED, (None, None), &counts, true);
    assert!(ok && !reported);
    assert!(
        !state.join("ready").exists(),
        "a failed start reports no ready"
    );
    let end = record(&state, "end");
    let read = |key| value(&end, key);
    let facts = ["word", "ready", "failed", "held", "second", "ok"].map(read);
    let expected = [
        "start-fail",
        "false",
        "Stations",
        "none",
        "2048kB:6,1048576kB:0",
        "true",
    ];
    assert_eq!(facts, expected);
    let timed: Vec<_> = end
        .iter()
        .filter(|(key, _)| key.starts_with("us."))
        .collect();
    assert_eq!(timed.len(), 13, "the stages ahead of the stations: {end:?}");
    let _ = std::fs::remove_dir_all(&state);

    let view = Some(Stage::View);
    let environment = Some(Stage::Environment);
    let rows = [
        // The start comes up: its body returns at once, and no stage failed.
        (ROUTED, None, &[free(10), free(6), free(10)][..], "none"),
        // The start fails at another stage behind the caller's attach.
        (UNROUTED, view, &[free(10), free(6), free(10)], "View"),
        // The start fails ahead of the caller's attach, so no second count is read.
        (UNROUTED, environment, &[free(10), free(10)], "Environment"),
        (UNROUTED, None, &[free(10), free(6), free(9)], "Stations"),
        (UNROUTED, None, &[free(10), free(10), free(10)], "Stations"),
    ];
    for (peer, fail, counts, failed) in rows {
        let state = scratch("start-fail-refused");
        let (ok, reported) = run_start("start-fail", &state, peer, (fail, None), counts, true);
        assert!(!ok && !reported, "{peer} {fail:?} {counts:?}");
        let end = record(&state, "end");
        let facts = ["failed", "ok"].map(|key| value(&end, key));
        assert_eq!(facts, [failed, "false"], "{peer} {fail:?} {counts:?}");
        let _ = std::fs::remove_dir_all(&state);
    }
}

/// `check` prints one line whose `ok` is true only where it read the host's
/// count and the end record, the host's count equals the recorded first
/// count and the record reads a release that ran to its end; `reason_code`
/// names the first of these that fails.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn check_prints_ok_only_for_an_equal_count_and_a_complete_release() {
    let line = |state: &Path, host: Option<Free>| {
        let mut out = Vec::new();
        assert_eq!(check(state, host.as_ref(), &mut out), 0);
        String::from_utf8(out).unwrap()
    };
    let result = |ok: bool, reason: &str| {
        format!(
            "RESULT {{\"ok\": {ok}, \"open\": null, \"reason_code\": {reason}, \"format_version\": null, \"first_hit_ms\": null, \"refill_s\": null}}\n"
        )
    };
    let empty = scratch("check-empty");
    assert_eq!(line(&empty, free(10)), result(false, "\"check:record\""));
    assert_eq!(line(&empty, None), result(false, "\"check:count\""));
    std::fs::write(empty.join("end"), "format=2\nword=serve\n").unwrap();
    let other = line(&empty, free(10));
    assert_eq!(other, result(false, "\"check:record\""), "another format");
    let _ = std::fs::remove_dir_all(&empty);

    let served = scratch("check-served");
    let counts = [free(10), free(6), free(10)];
    assert!(run_start("serve", &served, ROUTED, (None, None), &counts, true).0);
    assert_eq!(line(&served, free(10)), result(true, "null"));
    assert_eq!(line(&served, free(9)), result(false, "\"check:unequal\""));
    let sizes = Some(Free::from([(2048, 10)]));
    assert_eq!(line(&served, sizes), result(false, "\"check:unequal\""));
    assert_eq!(line(&served, None), result(false, "\"check:count\""));
    let _ = std::fs::remove_dir_all(&served);

    let held = scratch("check-held");
    let plant = Some(Plant::Refuse(ReleaseStage::Undo));
    assert!(!run_start("serve", &held, ROUTED, (None, plant), &counts, true).0);
    assert_eq!(line(&held, free(10)), result(false, "\"check:release\""));
    let _ = std::fs::remove_dir_all(&held);

    let unread = scratch("check-unread");
    let counts = [None, free(6), free(10)];
    assert!(!run_start("serve", &unread, ROUTED, (None, None), &counts, true).0);
    assert_eq!(line(&unread, free(10)), result(false, "\"check:first\""));
    let _ = std::fs::remove_dir_all(&unread);
}

/// The free hugepages are read for each page size of the kernel's
/// directory; an entry that is no pool, an unreadable count and an absent
/// directory read as no count.
#[test]
fn the_free_hugepages_are_read_for_each_page_size() {
    let root = scratch("hugepages");
    let pool = |name: &str, count: &str| {
        std::fs::create_dir(root.join(name)).unwrap();
        std::fs::write(root.join(name).join("free_hugepages"), count).unwrap();
    };
    assert_eq!(free_hugepages(&root), Some(Free::new()));
    pool("hugepages-2048kB", "12\n");
    pool("hugepages-1048576kB", "0\n");
    let expected = Free::from([(2048, 12), (1_048_576, 0)]);
    assert_eq!(free_hugepages(&root), Some(expected));
    pool("hugepages-64kB", "many\n");
    assert_eq!(free_hugepages(&root), None, "a count that is no number");
    std::fs::remove_dir_all(root.join("hugepages-64kB")).unwrap();
    std::fs::create_dir(root.join("hugepages-32768kB")).unwrap();
    assert_eq!(free_hugepages(&root), None, "a pool without its count");
    std::fs::remove_dir_all(root.join("hugepages-32768kB")).unwrap();
    std::fs::create_dir(root.join("other")).unwrap();
    assert_eq!(free_hugepages(&root), None, "an entry that is no pool");
    assert_eq!(free_hugepages(&root.join("absent")), None);
    let _ = std::fs::remove_dir_all(&root);
}

/// In a process of its own, a served start under its SIGTERM guard tells
/// the service manager's notify socket `READY=1` once its ready line is
/// printed, waits, and ends at 0 behind the SIGTERM the manager's stop
/// sends, with its release run and its end line printed. The case binds the
/// socket, waits for the datagram on a second thread and raises the signal
/// there, as the manager does once the unit reported ready.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_service_manager_s_ready_and_stop_reach_a_served_start() {
    crate::exact_child::run(SERVED, DEADLINE, || {
        let state = scratch("served");
        let socket = state.join("notify");
        let manager = UnixDatagram::bind(&socket).unwrap();
        manager.set_read_timeout(Some(DEADLINE)).unwrap();
        let stop = std::thread::spawn(move || {
            let mut datagram = [0; 64];
            let read = manager.recv(&mut datagram).expect("the unit reports ready");
            assert_eq!(&datagram[..read], b"READY=1");
            // SAFETY: raises SIGTERM in this process, whose action is the guard's handler, installed ahead of the start that sent the datagram.
            assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0);
        });
        let mut process = Process::new();
        let mut counts = VecDeque::from([free(10), free(6), free(10)]);
        let mut read = || counts.pop_front().expect("a count the case scripted");
        let mut out = Vec::new();
        let status = guarded(
            true,
            &start_of("serve", &state, ROUTED),
            &mappings(false),
            &mut process.stages,
            TestPlatform::heap(4096),
            process.supervisor.clone(),
            &mut read,
            Some(socket.as_os_str()),
            &mut out,
        );
        stop.join()
            .expect("the manager's thread saw ready and sent the stop");
        assert_eq!(status, 0);
        let out = String::from_utf8(out).unwrap();
        let lines: Vec<_> = out.lines().collect();
        assert_eq!(lines.len(), 2, "{out}");
        assert!(
            lines[0].starts_with("READY format=1 word=serve first="),
            "{out}"
        );
        assert!(
            lines[1].starts_with("END format=1 word=serve ready=true"),
            "{out}"
        );
        assert!(
            lines[1].contains(" held=none ") && lines[1].contains(" ok=true"),
            "{out}"
        );
        assert_eq!(value(&record(&state, "end"), "ok"), "true");
        assert_eq!(process.supervisor.requests(), 0);
        let _ = std::fs::remove_dir_all(&state);
    });
}

/// A served start whose notify socket takes no datagram reports no ready:
/// it does not wait for a stop, releases, and ends otherwise than at 0.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_served_start_that_cannot_tell_the_service_manager_releases_and_ends_at_one() {
    crate::exact_child::run(UNTOLD, DEADLINE, || {
        let state = scratch("untold");
        let mut process = Process::new();
        let mut counts = VecDeque::from([free(10), free(6), free(10)]);
        let mut read = || counts.pop_front().expect("a count the case scripted");
        let mut out = Vec::new();
        let absent = state.join("no-socket");
        let status = guarded(
            true,
            &start_of("serve", &state, ROUTED),
            &mappings(false),
            &mut process.stages,
            TestPlatform::heap(4096),
            process.supervisor.clone(),
            &mut read,
            Some(absent.as_os_str()),
            &mut out,
        );
        assert_eq!(status, 1);
        let end = record(&state, "end");
        let facts = ["ready", "held", "ok"].map(|key| value(&end, key));
        assert_eq!(facts, ["false", "none", "false"]);
        let _ = std::fs::remove_dir_all(&state);
    });
}
