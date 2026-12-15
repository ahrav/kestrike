//! The program's steps over scripted stages and a scripted count reader:
//! the words, the three counts with the place each is read at and the
//! status each step ends at, the two records, the check's line, and, each
//! in a process of its own, the service manager's ready and stop reaching a
//! served start.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::os::fd::AsRawFd;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixDatagram};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

use super::bringup::{ReleaseStage, Stage};
use super::bringup_tests::{self, Plant, Process};
use super::dataplane_tests::mappings;
use super::hosted::{
    Free, Kind, Start, Step, check, free_hugepages, guarded, notified, parse, started,
};
use crate::storage::test_platform::TestPlatform;

/// The libtest IDs of the cases that take SIGTERM, under which a child process runs each body.
const SERVED: &str =
    "native::hosted_tests::the_service_manager_s_ready_and_stop_reach_a_served_start";
const EARLY: &str = "native::hosted_tests::a_stop_asked_for_ahead_of_ready_ends_a_served_start_behind_its_ready_line";
const UNTOLD: &str = "native::hosted_tests::a_served_start_that_cannot_tell_the_service_manager_releases_and_ends_at_one";
const DEADLINE: Duration = Duration::from_secs(60);

/// A peer the fixture's inventory records a next hop for, and one it records none for.
const ROUTED: &str = "10.0.2.7:9000";
const UNROUTED: &str = "10.0.3.3:9000";

/// The acquisition and release steps the scripted stages record for a
/// start that came up and stopped; the program's own stage records none.
const UPS: usize = 14;
const DOWNS: usize = 10;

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

fn start_of(step: &str, state: &Path, peer: &str) -> (Kind, Start) {
    match parse(words(step, state, peer)) {
        Ok(Step::Start(kind, start)) => (kind, start),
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

/// What one scripted start showed.
struct Shown {
    /// Whether the start ended by its rule for 0.
    ok: bool,
    /// Whether its ready step ran.
    reported: bool,
    /// The acquisition and release steps the scripted stages had recorded at each count read, in order.
    reads: Vec<(usize, usize)>,
}

/// One start of `step` over fresh scripted stages with `fail` and `plant`,
/// reading `counts` in order. `ready` is what its ready step answers.
fn run_start(
    step: &str,
    state: &Path,
    peer: &str,
    (fail, plant): (Option<Stage>, Option<Plant>),
    counts: &[Option<Free>],
    ready: bool,
) -> Shown {
    let mut process = Process::new();
    process.script.fail.set(fail);
    process.script.plant.set(plant);
    let script = Rc::clone(&process.script);
    let mut counts = VecDeque::from(counts.to_vec());
    let mut reads = Vec::new();
    let mut read = || {
        reads.push(script.steps());
        counts.pop_front().expect("a count the case scripted")
    };
    let mut reported = false;
    let (kind, start) = start_of(step, state, peer);
    let (_, ok) = started(
        kind,
        &start,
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
    Shown {
        ok,
        reported,
        reads,
    }
}

/// A start's words give every field of the bring-up cases' configuration,
/// and each step refuses a missing, repeated, unknown or malformed word and
/// a state directory or mappings file that is no absolute path.
#[test]
fn a_start_s_words_give_the_configuration_and_each_malformed_word_is_refused() {
    let state = Path::new("/var/lib/kestrike/client/state");
    let (kind, start) = start_of("serve", state, ROUTED);
    assert_eq!(kind, Kind::Serve);
    assert_eq!(start.config(), bringup_tests::config());
    assert_eq!(start.state, state);
    assert_eq!(start_of("start-fail", state, UNROUTED).0, Kind::StartFail);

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
        ("--state", "state"),
        ("--state", ""),
        ("--mappings", "mappings"),
        ("--mappings", "/var/lib/kestrike/client/other"),
        ("--mappings", "/var/lib/kestrike/client/mappings/"),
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
        let refused = with(name, value).expect_err("a word outside its grammar");
        assert!(refused.starts_with(name), "{name} {value}: {refused}");
    }
    let named = with("--pool", "packets:8x16384").unwrap_err();
    assert_eq!(named, "--pool does not take \"packets:8x16384\"");
    let line = |words: &[&str]| parse(words.iter().map(OsString::from));
    for refused in [
        &[][..],
        &["run"],
        &["run", "--state", "/s"],
        &["serve", "--state"],
        &["serve", "--verbose", "1"],
        &["stop", "--state", "/s"],
        &["stop", "--state", "/s", "--"],
        &["stop", "--state", "s", "--", "true"],
        &["stop", "--", "true"],
        &["check"],
        &["check", "--state", "s"],
        &["check", "--state", "/s", "--", "true"],
        &["check", "--state", "/s", "--state", "/t"],
    ] {
        assert!(line(refused).is_err(), "{refused:?}");
    }
    let mut behind = good.clone();
    behind.extend(["--", "true"].map(OsString::from));
    assert!(parse(behind).is_err(), "a start takes no words behind --");
    let stop = line(&["stop", "--state", "/s", "--", "systemctl", "stop", "unit"]);
    let stopped = Step::Stop {
        state: PathBuf::from("/s"),
        program: "systemctl".into(),
        arguments: ["stop", "unit"].map(OsString::from).to_vec(),
    };
    assert_eq!(stop, Ok(stopped));
    let state = PathBuf::from("/s");
    assert_eq!(line(&["check", "--state", "/s"]), Ok(Step::Check { state }));
}

/// A `serve` that comes up and is stopped reads its first count ahead of
/// its first stage, its second at ready with no release step run, and its
/// third behind the release. It publishes the ready record with each
/// stage's time and the end record, and ends by its rule for 0: the second
/// count lower, the third equal to the first.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_serve_that_comes_up_and_stops_records_its_three_counts_and_ends_at_zero() {
    let state = scratch("serve");
    let counts = [free(10), free(6), free(10)];
    let shown = run_start("serve", &state, ROUTED, (None, None), &counts, true);
    assert!(shown.ok && shown.reported);
    assert_eq!(shown.reads, [(0, 0), (UPS, 0), (UPS, DOWNS)]);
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

/// A `serve` ends otherwise than at 0 where a count did not return, rose
/// or was unread, where the second count is no lower on every page size or
/// names other sizes, where ready went unreported and where the release
/// held; the end record says which.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_serve_whose_counts_do_not_return_or_whose_release_holds_ends_at_one() {
    let held = Some(Plant::Refuse(ReleaseStage::HeaderPool));
    let sizes = |sizes: &[(u64, u64)]| Some(sizes.iter().copied().collect::<Free>());
    let rows = [
        ([free(10), free(6), free(9)], None, true, "none"),
        ([free(10), free(6), free(11)], None, true, "none"),
        ([free(10), free(10), free(10)], None, true, "none"),
        ([free(10), free(11), free(10)], None, true, "none"),
        // One page size lower and the other higher.
        (
            [free(10), sizes(&[(2048, 6), (1_048_576, 1)]), free(10)],
            None,
            true,
            "none",
        ),
        // A page size missing from the second count.
        (
            [free(10), sizes(&[(2048, 6)]), free(10)],
            None,
            true,
            "none",
        ),
        ([free(10), None, free(10)], None, true, "none"),
        ([None, free(6), free(10)], None, true, "none"),
        ([free(10), free(6), None], None, true, "none"),
        ([free(10), free(6), free(10)], None, false, "none"),
        ([free(10), free(6), free(10)], held, true, "HeaderPool"),
    ];
    for (counts, plant, ready, holds) in rows {
        let state = scratch("serve-refused");
        let shown = run_start("serve", &state, ROUTED, (None, plant), &counts, ready);
        assert!(!shown.ok && shown.reported, "{counts:?} {plant:?}");
        let end = record(&state, "end");
        let facts = ["ready", "held", "ok"].map(|key| value(&end, key));
        assert_eq!(facts, [&ready.to_string(), holds, "false"], "{counts:?}");
        let _ = std::fs::remove_dir_all(&state);
    }
    // A state directory that is absent takes no ready record: the start reports no ready and releases.
    let state = scratch("serve-absent");
    let absent = state.join("absent");
    let counts = [free(10), free(6), free(10)];
    let shown = run_start("serve", &absent, ROUTED, (None, None), &counts, true);
    assert!(!shown.ok && !shown.reported);
    assert_eq!(shown.reads, [(0, 0), (UPS, 0), (UPS, DOWNS)]);
    // A failed start that met its rule and could not publish its end record ends otherwise than at 0.
    let shown = run_start("start-fail", &absent, UNROUTED, (None, None), &counts, true);
    assert!(!shown.ok && !shown.reported);
    let _ = std::fs::remove_dir_all(&state);
}

/// A `start-fail`, a start whose peer has no recorded next hop, fails at
/// the stations stage behind the started port, reads its second count
/// where the release begins, with no release step run, publishes no ready
/// record and ends by its rule for 0. A start that fails elsewhere, one
/// that comes up and one whose counts do not return end otherwise, and a
/// start refused ahead of the caller's attach asks for no second count.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_whose_peer_has_no_next_hop_fails_at_its_stations_and_ends_at_zero() {
    let state = scratch("start-fail");
    let counts = [free(10), free(6), free(10)];
    let shown = run_start("start-fail", &state, UNROUTED, (None, None), &counts, true);
    assert!(shown.ok && !shown.reported);
    // Twelve acquisition steps through the stations' refusal; the burst
    // never stood, so the release records one step fewer.
    assert_eq!(shown.reads, [(0, 0), (12, 0), (12, DOWNS - 1)]);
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
    let timed = end.iter().filter(|(key, _)| key.starts_with("us.")).count();
    assert_eq!(timed, 13, "the stages ahead of the stations: {end:?}");
    let _ = std::fs::remove_dir_all(&state);

    let view = Some(Stage::View);
    let environment = Some(Stage::Environment);
    let three = [free(10), free(6), free(10)];
    let rows = [
        // The start comes up: its body returns at once, and no stage failed.
        (ROUTED, None, &three[..], "none", "2048kB:6,1048576kB:0"),
        // The start fails at another stage behind the caller's attach.
        (UNROUTED, view, &three, "View", "2048kB:6,1048576kB:0"),
        // The start fails ahead of the caller's attach.
        (
            UNROUTED,
            environment,
            &[free(10), free(10)],
            "Environment",
            "unasked",
        ),
        (
            UNROUTED,
            None,
            &[free(10), free(6), free(9)],
            "Stations",
            "2048kB:6,1048576kB:0",
        ),
        (
            UNROUTED,
            None,
            &[free(10), None, free(10)],
            "Stations",
            "unread",
        ),
        // A second count that is read and no lower.
        (
            UNROUTED,
            None,
            &[free(10), free(10), free(10)],
            "Stations",
            "2048kB:10,1048576kB:0",
        ),
    ];
    for (peer, fail, counts, failed, second) in rows {
        let state = scratch("start-fail-refused");
        let shown = run_start("start-fail", &state, peer, (fail, None), counts, true);
        assert!(!shown.ok && !shown.reported, "{peer} {fail:?} {counts:?}");
        let end = record(&state, "end");
        let facts = ["failed", "second", "ok"].map(|key| value(&end, key));
        assert_eq!(facts, [failed, second, "false"], "{peer} {fail:?}");
        let _ = std::fs::remove_dir_all(&state);
    }
}

/// `check` prints one line whose `ok` is true only where it read the host's
/// count and the end record, the host's count equals the recorded first
/// count, the record reads a release that ran to its end, and the start
/// met its own rule with the host's count as its third; `reason_code`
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

    let three = [free(10), free(6), free(10)];
    let start = |name: &str, step: &str, peer: &str, plant, counts: &[Option<Free>], ready| {
        let state = scratch(name);
        run_start(step, &state, peer, (None, plant), counts, ready);
        state
    };
    let served = start("check-served", "serve", ROUTED, None, &three, true);
    assert_eq!(line(&served, free(10)), result(true, "null"));
    assert_eq!(line(&served, free(9)), result(false, "\"check:unequal\""));
    let sizes = Some(Free::from([(2048, 10)]));
    assert_eq!(line(&served, sizes), result(false, "\"check:unequal\""));
    assert_eq!(line(&served, None), result(false, "\"check:count\""));
    let _ = std::fs::remove_dir_all(&served);

    // A start whose third count fell short inside the process, and the host's count equal to the first behind its exit.
    let short = [free(10), free(6), free(9)];
    let late = start("check-late", "serve", ROUTED, None, &short, true);
    assert_eq!(line(&late, free(10)), result(true, "null"));
    let _ = std::fs::remove_dir_all(&late);

    let failed = start("check-failed", "start-fail", UNROUTED, None, &three, true);
    assert_eq!(line(&failed, free(10)), result(true, "null"));
    let _ = std::fs::remove_dir_all(&failed);

    let refused = Some(Plant::Refuse(ReleaseStage::Undo));
    let held = start("check-held", "serve", ROUTED, refused, &three, true);
    assert_eq!(line(&held, free(10)), result(false, "\"check:release\""));
    let unequal = line(&held, free(9));
    assert_eq!(
        unequal,
        result(false, "\"check:unequal\""),
        "the count first"
    );
    let _ = std::fs::remove_dir_all(&held);

    let unread = [None, free(6), free(10)];
    let unread = start("check-unread", "serve", ROUTED, None, &unread, true);
    assert_eq!(line(&unread, free(10)), result(false, "\"check:first\""));
    let _ = std::fs::remove_dir_all(&unread);

    // A release that ran to its end behind a start that did not meet its rule.
    let flat = [free(10), free(10), free(10)];
    for (step, peer, counts, ready) in [
        ("serve", ROUTED, &three, false),
        ("serve", ROUTED, &flat, true),
        ("start-fail", ROUTED, &three, true),
    ] {
        let unmet = start("check-unmet", step, peer, None, counts, ready);
        let line = line(&unmet, free(10));
        assert_eq!(line, result(false, "\"check:start\""), "{step} {peer}");
        let _ = std::fs::remove_dir_all(&unmet);
    }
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

/// The ready datagram reaches a notify socket named by a path and one
/// named in the abstract namespace, by a leading `@`; a name nothing is
/// bound to refuses it.
#[test]
fn the_ready_datagram_reaches_a_path_socket_and_an_abstract_one() {
    let dir = scratch("notify");
    // The socket is bound through the directory's descriptor, so its path fits a socket address whatever the scratch root's length.
    let held = std::fs::File::open(&dir).unwrap();
    let path = PathBuf::from(format!("/proc/self/fd/{}/notify", held.as_raw_fd()));
    let by_path = UnixDatagram::bind(&path).unwrap();
    let name = format!("kestrike-hosted-{}", dir.file_name().unwrap().display());
    let address = SocketAddr::from_abstract_name(&name).unwrap();
    let by_name = UnixDatagram::bind_addr(&address).unwrap();
    notified(path.as_os_str()).unwrap();
    notified(format!("@{name}").as_ref()).unwrap();
    for socket in [by_path, by_name] {
        socket.set_read_timeout(Some(DEADLINE)).unwrap();
        let mut datagram = [0; 64];
        let read = socket.recv(&mut datagram).unwrap();
        assert_eq!(&datagram[..read], b"READY=1");
    }
    assert!(notified(dir.join("absent").as_os_str()).is_err());
    assert!(notified(format!("@{name}-absent").as_ref()).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A served start under its guard over fresh scripted stages, with `read`
/// as its count reader and `notify` as its notify socket: its status and
/// the lines it printed.
fn serve_guarded(
    state: &Path,
    read: &mut dyn FnMut() -> Option<Free>,
    notify: Option<&str>,
) -> (u8, Vec<String>) {
    let mut process = Process::new();
    let (kind, start) = start_of("serve", state, ROUTED);
    let mut out = Vec::new();
    let status = guarded(
        kind,
        &start,
        &mappings(false),
        &mut process.stages,
        TestPlatform::heap(4096),
        process.supervisor.clone(),
        read,
        notify.map(AsRef::as_ref),
        &mut out,
    );
    assert_eq!(process.supervisor.requests(), 0);
    let out = String::from_utf8(out).unwrap();
    (status, out.lines().map(str::to_owned).collect())
}

/// Sends this process the SIGTERM the service manager's stop sends its unit.
fn stop_the_unit() {
    // SAFETY: `kill` takes this process's own id and a valid signal number, and reads no memory.
    assert_eq!(unsafe { libc::kill(libc::getpid(), libc::SIGTERM) }, 0);
}

/// In a process of its own, a served start under its SIGTERM guard tells
/// the service manager's notify socket `READY=1` once its ready line is
/// printed, waits for the stop, and ends at 0 behind the SIGTERM the
/// manager's stop sends, with its release run and its end line printed.
/// The case binds the socket in the abstract namespace; a second thread
/// waits for the datagram, sees that the start has read no third count
/// while no stop was asked for, and sends the signal.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_service_manager_s_ready_and_stop_reach_a_served_start() {
    crate::exact_child::run(SERVED, DEADLINE, || {
        let state = scratch("served");
        let name = format!("kestrike-hosted-{}", state.file_name().unwrap().display());
        let address = SocketAddr::from_abstract_name(&name).unwrap();
        let manager = UnixDatagram::bind_addr(&address).unwrap();
        manager.set_read_timeout(Some(DEADLINE / 2)).unwrap();
        let (released, release) = mpsc::channel();
        let stop = std::thread::spawn(move || {
            let mut datagram = [0; 64];
            let read = manager.recv(&mut datagram).expect("the unit reports ready");
            assert_eq!(&datagram[..read], b"READY=1");
            let early = release.recv_timeout(Duration::from_millis(400));
            assert!(early.is_err(), "the start waits for the stop");
            stop_the_unit();
        });
        let mut counts = VecDeque::from([free(10), free(6), free(10)]);
        let mut read = || {
            if counts.len() == 1 {
                // The third read stands behind the release.
                let _ = released.send(());
            }
            counts.pop_front().expect("a count the case scripted")
        };
        let (status, lines) = serve_guarded(&state, &mut read, Some(&format!("@{name}")));
        stop.join()
            .expect("the manager's thread saw ready, the wait and sent the stop");
        assert_eq!(status, 0);
        assert_eq!(lines.len(), 2, "{lines:?}");
        let ready = "READY format=1 word=serve first=";
        assert!(lines[0].starts_with(ready), "{lines:?}");
        let end = "END format=1 word=serve ready=true failed=none held=none";
        assert!(lines[1].starts_with(end), "{lines:?}");
        assert!(lines[1].contains(" ok=true"), "{lines:?}");
        assert_eq!(value(&record(&state, "end"), "ok"), "true");
        let _ = std::fs::remove_dir_all(&state);
    });
}

/// In a process of its own, a stop asked for ahead of ready, under the
/// guard and ahead of the first stage, is kept: a served start with no
/// notify socket prints its ready line, finds the stop asked for, releases
/// and ends at 0.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_stop_asked_for_ahead_of_ready_ends_a_served_start_behind_its_ready_line() {
    crate::exact_child::run(EARLY, DEADLINE, || {
        let state = scratch("early");
        let mut counts = VecDeque::from([free(10), free(6), free(10)]);
        let mut read = || {
            // The first read stands under the guard, ahead of the first stage, and the start then waits for the stop's flag. The third stands behind the release, where the guard still holds the signal: it is raised on this thread, so that its handler has run before the guard ends.
            match counts.len() {
                3 => stop_the_unit(),
                // SAFETY: `raise` takes a valid signal number and reads no memory; the guard's handler stands.
                1 => assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0),
                _ => {}
            }
            counts.pop_front().expect("a count the case scripted")
        };
        let (status, lines) = serve_guarded(&state, &mut read, None);
        assert_eq!(status, 0);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(
            lines[0].starts_with("READY format=1 word=serve"),
            "{lines:?}"
        );
        assert!(lines[1].contains(" ready=true ") && lines[1].contains(" ok=true"));
        let _ = std::fs::remove_dir_all(&state);
    });
}

/// In a process of its own, a served start whose notify socket takes no
/// datagram reports no ready: it does not wait for a stop, releases, and
/// ends otherwise than at 0.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_served_start_that_cannot_tell_the_service_manager_releases_and_ends_at_one() {
    crate::exact_child::run(UNTOLD, DEADLINE, || {
        let state = scratch("untold");
        let mut counts = VecDeque::from([free(10), free(6), free(10)]);
        let mut read = || counts.pop_front().expect("a count the case scripted");
        let absent = state.join("no-socket");
        let (status, lines) = serve_guarded(&state, &mut read, absent.to_str());
        assert_eq!(status, 1);
        assert_eq!(
            lines.len(),
            2,
            "the ready line, then the end line: {lines:?}"
        );
        let end = record(&state, "end");
        let facts = ["ready", "held", "ok"].map(|key| value(&end, key));
        assert_eq!(facts, ["false", "none", "false"]);
        let _ = std::fs::remove_dir_all(&state);
    });
}
