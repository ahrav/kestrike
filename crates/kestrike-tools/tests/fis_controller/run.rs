//! The cases of one episode's run under a single-attachment profile, from its first target check to
//! the start's acknowledgement, on the plane of [`crate::fis_support::episode`]. Each asserts what the
//! run recorded and the call log to the run's end.

use std::cell::Cell;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::fs::symlink;
use std::path::Path;
use std::time::Duration;

use kestrike_tools::fis_controller::{
    Failure, Judged, Judgment, Launch, MAPPINGS_BYTES, Real, Seam, Stopped,
};
use kestrike_tools::host_stop::{Delivered, Disk, Files, Interrupted, Record, Signal};
use kestrike_tools::json::{Text, Value};

use crate::fis_support::case::Case;
use crate::fis_support::clock::{Clock, Post, nanoseconds};
use crate::fis_support::episode::{
    CREATED, STARTED, Scene, T0, create, describe, describes, start, volume,
};
use crate::fis_support::plane::Plane;
use crate::fis_support::rows::{rows, text};
use crate::fis_support::steps::Steps;

const DESCRIBE: &str = "ec2 describe-volumes";
const CREATE: &str = "fis create-experiment-template";
const START: &str = "fis start-experiment";

fn held() -> (String, String) {
    ("HELD".to_owned(), String::new())
}

/// A run whose first start's reply is lost: the target check before the case, after readiness and
/// after the creation, the lost start, the resend's check and the acknowledged start.
fn lost_start(scene: &mut Scene) {
    let eligible = volume(&[]);
    scene.replies(vec![
        describes(&eligible),
        describes(&eligible),
        create(Some(CREATED), 0.0),
        describes(&eligible),
        start(None, 0.0),
        describes(&eligible),
        start(Some(STARTED), 0.0),
    ]);
    scene.ready_at(T0 + 0.01, 1);
}

/// The targets are described again once the case is ready and once more after the template is
/// created; a volume that lost its disposable tag by the last check is INVALID and nothing is
/// started, with the template the creation named recorded.
#[test]
fn a_target_that_changes_during_the_readiness_wait_is_refused_before_injection() {
    let mut scene = Scene::new("changed-target", "fis-read-latency");
    let eligible = volume(&[]);
    scene.replies(vec![
        describes(&eligible),
        describes(&eligible),
        create(Some(CREATED), 0.0),
        describes(&volume(&[("Tags", "[]")])),
    ]);
    scene.ready_at(T0 + 0.01, 1);
    let ran = scene.run();
    assert_eq!(ran.stopped, None);
    let (verdict, reason) = ran.verdict();
    assert_eq!(verdict, "INVALID");
    assert!(reason.contains("not tagged disposable"), "{reason}");
    assert_eq!(scene.calls(), [DESCRIBE, DESCRIBE, CREATE, DESCRIBE]);
    assert_eq!(ran.text("template_id"), "EXT1");
    assert_eq!(
        ran.template_id.as_ref().map(ToString::to_string).as_deref(),
        Some("EXT1")
    );
    assert_eq!(ran.status(), "NOT_STARTED");
    assert!(ran.started, "the case had started");
    assert_eq!(ran.requested_ns, None, "no start was requested");
}

/// A start whose reply was lost goes out again after a fresh target check; that check is cut at the
/// start window, so the slow describe's limit is what the window leaves, and the window's end is the
/// failure: the experiment did not start.
#[test]
fn a_retry_s_target_check_is_cut_at_the_start_window() {
    let mut scene = Scene::new("retry-cut", "fis-read-latency");
    scene.aws_seconds = 10.0;
    let eligible = volume(&[]);
    scene.replies(vec![
        describes(&eligible),
        describes(&eligible),
        create(Some(CREATED), 0.0),
        describes(&eligible),
        start(None, 0.0),
        describe(
            Some(crate::fis_support::episode::described(&[eligible])),
            3.0,
        ),
    ]);
    scene.ready_at(T0 + 0.01, 1);
    let ran = scene.run();
    assert_eq!(ran.stopped, None);
    assert_eq!(
        ran.verdict(),
        (
            "INCONCLUSIVE".to_owned(),
            "the experiment did not start".to_owned()
        )
    );
    assert_eq!(ran.status(), "FAILED_TO_INJECT");
    assert_eq!(
        scene.calls(),
        [DESCRIBE, DESCRIBE, CREATE, DESCRIBE, START, DESCRIBE]
    );
    let limits: Vec<f64> = scene
        .plane
        .calls
        .log
        .iter()
        .map(|call| call.limit.as_secs_f64())
        .collect();
    assert_eq!(
        limits[0], 10.0,
        "the first check takes the call's own limit"
    );
    assert!(
        limits[5] < limits[4] - 0.04,
        "the resend's check is cut at the start window the first start opened, a poll on: {limits:?}"
    );
    let (check, sent) = (&scene.plane.calls.log[3], &scene.plane.calls.log[4]);
    let reading = ran.requested_ns.expect("a start was requested");
    assert!(
        check.at <= reading && reading < sent.at,
        "the reading stands between the check after the creation and the first start"
    );
}

/// The first start is accepted with its reply lost; the volume loses its disposable tag before the
/// resend, so the resend's check refuses it, and no second start is sent.
#[test]
fn a_start_retry_checks_the_targets_again() {
    let mut scene = Scene::new("retry-checks", "fis-read-latency");
    let eligible = volume(&[]);
    scene.replies(vec![
        describes(&eligible),
        describes(&eligible),
        create(Some(CREATED), 0.0),
        describes(&eligible),
        start(None, 0.0),
        describes(&volume(&[("Tags", "[]")])),
    ]);
    scene.ready_at(T0 + 0.01, 1);
    let ran = scene.run();
    assert_eq!(ran.stopped, None);
    let (verdict, reason) = ran.verdict();
    assert_eq!(verdict, "INVALID");
    assert!(reason.contains("not tagged disposable"), "{reason}");
    assert_eq!(
        scene.sent("start-experiment", "--client-token").len(),
        1,
        "no start after the refusal"
    );
    assert_eq!(scene.calls().last().map(String::as_str), Some(DESCRIBE));
    assert!(
        ran.requested_ns.is_some(),
        "the start that may have been accepted keeps its reading"
    );
    assert_eq!(ran.experiment_id, None);
}

/// The first start is accepted with its reply lost; the case exits while the resend's check is in
/// flight, so no resend is sent and the run ends as a case that ended before the start.
#[test]
fn a_case_that_exits_during_a_retry_s_target_check_gets_no_second_start() {
    let mut scene = Scene::new("exit-during-check", "fis-read-latency");
    let eligible = volume(&[]);
    scene.replies(vec![
        describes(&eligible),
        describes(&eligible),
        create(Some(CREATED), 0.0),
        describes(&eligible),
        start(None, 0.0),
        describe(
            Some(crate::fis_support::episode::described(&[eligible])),
            1.0,
        ),
    ]);
    scene.ready_at(T0 + 0.01, 1);
    let handle = scene.case();
    handle.end_at(T0 + 0.5, 1);
    let ran = scene.run();
    assert_eq!(ran.stopped, None);
    assert_eq!(
        scene.sent("start-experiment", "--client-token").len(),
        1,
        "one start, no resend"
    );
    assert_eq!(
        scene.calls(),
        [DESCRIBE, DESCRIBE, CREATE, DESCRIBE, START, DESCRIBE]
    );
    assert_eq!(
        ran.verdict(),
        (
            "INCONCLUSIVE".to_owned(),
            "the case ended before the experiment started".to_owned()
        )
    );
    assert_eq!(ran.status(), "FAILED_TO_INJECT");
    assert!(
        ran.requested_ns.is_some(),
        "the sent start keeps its reading"
    );
}

/// The marker armed before the creation is the one record a hard kill or a reboot leaves, so it names
/// the start's token, which the start then carries; the plane reads the marker at each call, so the
/// marker stands at the creation's request and at the start's, and at no call before the arming.
#[test]
fn the_armed_marker_names_the_token_the_start_carries() {
    let mut scene = Scene::new("armed-marker", "fis-read-latency");
    let eligible = volume(&[]);
    scene.replies(vec![
        describes(&eligible),
        describes(&eligible),
        create(Some(CREATED), 0.0),
        describes(&eligible),
        start(Some(STARTED), 0.0),
    ]);
    scene.ready_at(T0 + 0.01, 1);
    scene.plane.calls.watched = Some(scene.marker());
    let ran = scene.run();
    assert_eq!(ran.verdict(), held());
    let token = scene.sent("start-experiment", "--client-token");
    assert_eq!(token, [ran.text("start_token")]);
    let tag = scene.sent("create-experiment-template", "--client-token");
    assert_eq!(tag, [ran.text("template_token")]);
    let seen: Vec<Option<String>> = scene
        .plane
        .calls
        .log
        .iter()
        .map(|call| {
            call.seen
                .as_ref()
                .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
        })
        .collect();
    assert_eq!(
        seen[..2],
        [None, None],
        "no marker stands before the arming"
    );
    let at_create = seen[2]
        .as_ref()
        .expect("the marker stands at the creation's request");
    let custody = match crate::fis_support::value(at_create) {
        Value::Object(record) => match record.get("custody") {
            Some(Value::String(custody)) => custody.to_str().expect("UTF-8").to_owned(),
            other => panic!("the marker names its custody: {other:?}"),
        },
        other => panic!("the marker is an object: {other:?}"),
    };
    assert!(
        custody.contains(&format!("start token {}", token[0])),
        "{custody}"
    );
    assert!(
        custody.contains(&format!("tagged request={}", tag[0])),
        "{custody}"
    );
    assert!(
        !custody
            .split("start token")
            .nth(1)
            .unwrap_or("")
            .contains("None")
    );
    assert_eq!(
        seen[4].as_deref(),
        Some(at_create.as_str()),
        "the start's marker is the arming's"
    );
    assert_eq!(
        ran.lost_creation.as_ref().map(|tag| tag.to_string()),
        Some(tag[0].clone())
    );
}

/// A start whose reply is lost goes out again under the same client token and tag, and the run
/// records the experiment the resend names in the section and in the episode's state. The start's
/// reading is the one taken before the first start: behind the end of the check after the creation,
/// which takes 0.1 s, and ahead of the first start's request.
#[test]
fn a_lost_start_response_is_retried_with_one_client_token() {
    let mut scene = Scene::new("lost-start", "fis-read-latency");
    let eligible = volume(&[]);
    scene.replies(vec![
        describes(&eligible),
        describes(&eligible),
        create(Some(CREATED), 0.0),
        describe(
            Some(crate::fis_support::episode::described(
                std::slice::from_ref(&eligible),
            )),
            0.1,
        ),
        start(None, 0.0),
        describes(&eligible),
        start(Some(STARTED), 0.0),
    ]);
    scene.ready_at(T0 + 0.01, 1);
    let ran = scene.run();
    assert_eq!(ran.stopped, None);
    assert_eq!(ran.verdict(), held());
    let tokens = scene.sent("start-experiment", "--client-token");
    assert_eq!(tokens.len(), 2, "the start was retried once");
    assert_eq!(
        tokens[0], tokens[1],
        "both starts carried the same client token"
    );
    assert!(tokens[0].len() <= 64, "a client token fits FIS's limit");
    assert_eq!(tokens[0], ran.text("start_token"));
    assert_eq!(
        scene.sent("start-experiment", "--tags"),
        [
            format!("request={}", tokens[0]),
            format!("request={}", tokens[0])
        ]
    );
    assert_eq!(ran.text("experiment_id"), "EXP1");
    assert_eq!(
        ran.experiment_id.as_ref().map(ToString::to_string),
        Some("EXP1".to_owned()),
        "the episode's state names the experiment"
    );
    assert_eq!(
        scene.plane.calls.left(),
        0,
        "every scripted reply was taken"
    );
    let log = &scene.plane.calls.log;
    let (check, first, resend) = (&log[3], &log[4], &log[6]);
    let reading = ran.requested_ns.expect("a start was requested");
    assert!(
        check.at + 100_000_000 <= reading && reading < first.at,
        "the reading stands behind the check's end and ahead of the first start: {} {reading} {}",
        check.at,
        first.at
    );
    assert!(
        first.at < resend.at,
        "the resend is later than the first start, so its reading would be too"
    );
}

/// A creation and a start that are sent again are sent in the window their first request opened:
/// with a 2 s effect timeout under calls of 10 s, each first request's limit is the whole window,
/// and each resend, a lost reply of 1 s and a poll later, gets what that window leaves.
#[test]
fn a_resent_creation_and_a_resent_start_keep_their_one_effect_window() {
    let mut scene = Scene::new("one-window", "fis-read-latency");
    scene.aws_seconds = 10.0;
    let eligible = volume(&[]);
    scene.replies(vec![
        describes(&eligible),
        describes(&eligible),
        create(None, 1.0),
        create(Some(CREATED), 0.0),
        describes(&eligible),
        start(None, 1.0),
        describes(&eligible),
        start(Some(STARTED), 0.0),
    ]);
    scene.ready_at(T0 + 0.01, 1);
    let ran = scene.run();
    assert_eq!(ran.stopped, None);
    assert_eq!(ran.verdict(), held());
    assert_eq!(
        scene.calls(),
        [
            DESCRIBE, DESCRIBE, CREATE, CREATE, DESCRIBE, START, DESCRIBE, START
        ]
    );
    let limit = |at: usize| scene.plane.calls.log[at].limit.as_secs_f64();
    for (what, first, resend) in [("creation", 2, 3), ("start", 5, 7)] {
        let (first, resend) = (limit(first), limit(resend));
        assert!(
            (1.9..=2.0).contains(&first),
            "the first {what} takes the effect window, not the call's 10 s: {first}"
        );
        assert!(
            (0.8..1.0).contains(&resend),
            "the resent {what} takes what the first window leaves: {resend}"
        );
    }
    assert_eq!(
        scene.sent("create-experiment-template", "--client-token"),
        [ran.text("template_token"), ran.text("template_token")]
    );
    assert_eq!(
        scene.sent("start-experiment", "--client-token"),
        [ran.text("start_token"), ran.text("start_token")]
    );
}

/// The first creation's reply is lost; the creation goes out again with the same client token and
/// the same document, and the run goes on with the template FIS then names.
#[test]
fn a_lost_template_creation_response_is_retried_with_one_client_token() {
    let mut scene = Scene::new("lost-create", "fis-read-latency");
    let eligible = volume(&[]);
    scene.replies(vec![
        describes(&eligible),
        describes(&eligible),
        create(None, 0.0),
        create(Some(CREATED), 0.0),
        describes(&eligible),
        start(Some(STARTED), 0.0),
    ]);
    scene.ready_at(T0 + 0.01, 1);
    let ran = scene.run();
    assert_eq!(ran.verdict(), held());
    let tags = scene.sent("create-experiment-template", "--client-token");
    assert_eq!(tags.len(), 2, "the creation was sent twice");
    assert_eq!(tags[0], tags[1], "one creation token, sent twice");
    assert_eq!(tags[0], ran.text("template_token"));
    let documents = scene.sent("create-experiment-template", "--cli-input-json");
    assert_eq!(documents[0], documents[1], "one document, sent twice");
    assert_eq!(ran.text("experiment_id"), "EXP1");
}

/// A creation or start acknowledgement whose ID is no nonempty string counts as a lost reply: the
/// request goes out again with its one client token, and the run goes on with the ID FIS then names.
#[test]
fn a_create_or_start_reply_without_a_usable_id_counts_as_lost() {
    let eligible = volume(&[]);
    let mut scene = Scene::new("bad-create-id", "fis-read-latency");
    scene.replies(vec![
        describes(&eligible),
        describes(&eligible),
        create(Some(r#"{"experimentTemplate": {"id": 7}}"#), 0.0),
        create(Some(CREATED), 0.0),
        describes(&eligible),
        start(Some(STARTED), 0.0),
    ]);
    scene.ready_at(T0 + 0.01, 1);
    let ran = scene.run();
    assert_eq!(ran.verdict(), held());
    let tags = scene.sent("create-experiment-template", "--client-token");
    assert_eq!(
        (tags.len(), tags[0] == tags[1]),
        (2, true),
        "one creation token, sent twice"
    );
    assert_eq!(ran.text("template_id"), "EXT1");
    let mut scene = Scene::new("bad-start-id", "fis-read-latency");
    scene.replies(vec![
        describes(&eligible),
        describes(&eligible),
        create(Some(CREATED), 0.0),
        describes(&eligible),
        start(Some(r#"{"experiment": {"id": ""}}"#), 0.0),
        describes(&eligible),
        start(Some(STARTED), 0.0),
    ]);
    scene.ready_at(T0 + 0.01, 1);
    let ran = scene.run();
    assert_eq!(ran.verdict(), held());
    let tokens = scene.sent("start-experiment", "--client-token");
    assert_eq!(
        (tokens.len(), tokens[0] == tokens[1]),
        (2, true),
        "one start token, sent twice"
    );
    assert_eq!(ran.text("experiment_id"), "EXP1");
}

/// A link planted under a mark's name in the resolved artifacts directory is the controller's
/// rejection before the case starts, and the file it points at is left as it was.
#[test]
fn a_symlink_planted_under_a_mark_s_name_is_refused_rather_than_followed() {
    for suffix in ["started", "ended", "abandoned"] {
        let mut scene = Scene::new("mark-link", "fis-read-latency");
        let target = scene.scratch.file("elsewhere", b"kept\n");
        fs::create_dir(scene.path("artifacts")).expect("the artifacts directory is made");
        symlink(&target, scene.mark(suffix)).expect("the link is planted");
        scene.replies(vec![describes(&volume(&[]))]);
        let ran = scene.run();
        let Some(Stopped::Rejected(rejected)) = &ran.stopped else {
            panic!("the run is rejected: {:?}", ran.stopped);
        };
        assert_eq!(
            rejected.sentence().to_str(),
            Some(format!("the mark {} is a symlink", scene.mark(suffix).display()).as_str())
        );
        assert_eq!(fs::read_to_string(&target).expect("reads"), "kept\n");
        assert!(
            fs::symlink_metadata(scene.mark(suffix))
                .expect("the link stands")
                .file_type()
                .is_symlink(),
            "the link was not removed"
        );
        assert_eq!(scene.calls(), [DESCRIBE], "nothing was created");
        assert!(scene.plane.starts.log.is_empty(), "no case started");
        assert!(!ran.started);
    }
}

/// The control of the planted link: the same run with a regular file at the mark's name removes the
/// stale mark and starts the case.
#[test]
fn a_stale_regular_mark_is_removed_before_the_case_starts() {
    let mut scene = Scene::new("mark-stale", "fis-read-latency");
    fs::create_dir(scene.path("artifacts")).expect("the artifacts directory is made");
    for suffix in ["started", "ended", "abandoned"] {
        fs::write(scene.mark(suffix), "3").expect("the stale mark is written");
    }
    lost_start(&mut scene);
    scene.plane.starts.watched = ["started", "ended", "abandoned"]
        .map(|suffix| scene.mark(suffix))
        .into_iter()
        .chain([scene.path("mappings")])
        .collect();
    let ran = scene.run();
    assert_eq!(ran.stopped, None);
    assert_eq!(scene.plane.starts.log.len(), 1, "the case started");
    assert_eq!(
        scene.plane.starts.stood,
        [[false, false, false, true]],
        "no mark stood when the case started, beside the mappings file, which did"
    );
    for suffix in ["started", "ended", "abandoned"] {
        assert!(
            crate::fis_support::absent(&scene.mark(suffix)),
            "the stale {suffix} mark was removed"
        );
    }
}

/// A case that exits after its readiness gets no fault: the start finds the case ended before its
/// first request, sends nothing and clears the start's reading.
#[test]
fn a_case_that_exits_after_readiness_gets_no_fault() {
    let mut scene = Scene::new("exits-after-ready", "fis-read-latency");
    let eligible = volume(&[]);
    scene.replies(vec![
        describes(&eligible),
        describes(&eligible),
        create(Some(CREATED), 0.0),
        describes(&eligible),
    ]);
    scene.ready_at(T0 + 0.01, 1);
    let handle = scene.case();
    handle.end_at(T0 + 0.02, 1);
    let ran = scene.run();
    assert_eq!(ran.stopped, None);
    let (verdict, reason) = ran.verdict();
    assert_eq!(
        (verdict.as_str(), ran.status().as_str()),
        ("INCONCLUSIVE", "FAILED_TO_INJECT")
    );
    assert!(reason.contains("the case ended before"), "{reason}");
    assert_eq!(
        scene.calls(),
        [DESCRIBE, DESCRIBE, CREATE, DESCRIBE],
        "the run reached the start and sent none: no fault for a dead case"
    );
    assert_eq!(scene.plane.calls.left(), 0, "every reply was taken");
    assert_eq!(ran.requested_ns, None, "no start was requested");
}

/// A case that ends before it posts its readiness ends the wait at the next turn, well inside the
/// readiness window of 300 s: the run records the stall and creates nothing.
#[test]
fn a_case_that_ends_before_its_readiness_ends_the_wait() {
    let mut scene = Scene::new("ends-unready", "fis-read-latency");
    scene.replies(vec![describes(&volume(&[]))]);
    let handle = scene.case();
    handle.end_at(T0 + 0.2, 1);
    let ran = scene.run();
    assert_eq!(ran.stopped, None);
    assert_eq!(
        ran.verdict(),
        (
            "INCONCLUSIVE".to_owned(),
            "the case ended or stalled before its readiness".to_owned()
        )
    );
    assert_eq!(ran.status(), "NOT_STARTED");
    assert_eq!(scene.calls(), [DESCRIBE], "nothing was created or started");
    let waited = scene.plane.clock.now() as f64 / 1e9 - T0;
    assert!(
        (0.2..1.0).contains(&waited),
        "the wait ended at the case's end, not at its window: {waited}"
    );
}

/// The row "failed to inject": every start is refused, the resend checks the targets, and the start
/// window ends the start; the first failure says it did not start and the status is
/// FAILED_TO_INJECT.
#[test]
fn lost_telemetry_failed_restoration_partial_injection_and_failed_start_earn_no_credit() {
    let mut scene = Scene::new("failed-to-inject", "fis-read-latency");
    let eligible = volume(&[]);
    scene.replies(vec![
        describes(&eligible),
        describes(&eligible),
        create(Some(CREATED), 0.0),
        describes(&eligible),
        start(None, 1.0),
        describes(&eligible),
        start(None, 1.0),
    ]);
    scene.ready_at(T0 + 0.01, 1);
    let ran = scene.run();
    assert_eq!(ran.stopped, None);
    let (verdict, reason) = ran.verdict();
    assert_ne!(verdict, "HELD");
    assert!(reason.contains("did not start"), "{reason}");
    assert_eq!(ran.status(), "FAILED_TO_INJECT");
    assert_eq!(
        scene.plane.calls.left(),
        0,
        "both starts and the resend's check were sent"
    );
}

/// While the first target check describes the volumes, the mappings file changes to list a local
/// NVMe device under the contract's volume. The launch reads the file anew and holds the record to
/// the target check's rule ahead of the facts: the run is INVALID with the record rule's sentence
/// and its status at NOT_STARTED, no start is asked of the plane, and the episode holds no case, no
/// launch identity and no case log.
#[test]
fn a_record_that_turns_local_ahead_of_the_launch_is_invalid_and_starts_no_case() {
    let mut scene = Scene::new("local-ahead-of-launch", "fis-read-latency");
    let eligible = volume(&[]);
    scene.replies(vec![describe(
        Some(crate::fis_support::episode::described(&[eligible])),
        1.0,
    )]);
    scene.plane.clock.post_at(
        T0 + 0.5,
        scene.path("mappings"),
        Post::Replace(recorded("nvme", "1d0f:cd01").into_bytes()),
    );
    scene.ready_at(T0 + 1.5, 1);
    let ran = scene.run();
    assert_eq!(ran.stopped, None);
    assert_eq!(
        ran.verdict(),
        (
            "INVALID".to_owned(),
            "the mappings record kind ['nvme'] on ['1d0f:cd01'], which is no EBS volume".to_owned()
        )
    );
    assert_eq!(
        (ran.started, scene.plane.starts.log.len()),
        (false, 0),
        "the episode holds no case and the plane was asked for no start"
    );
    assert_eq!(
        scene.calls(),
        [DESCRIBE],
        "the first check's describe is the only call"
    );
    assert_eq!(ran.status(), "NOT_STARTED");
    assert_eq!(ran.launch_identity, None);
    assert_eq!(ran.case_log, None);
}

/// The windows of the absent mappings file: each role with the name of its temporary directory
/// and that name as the program writes it, between double quotation marks where a name with an
/// apostrophe can take them, and between apostrophes. The first name holds an apostrophe and a
/// backslash, the second an apostrophe, a tab and two double quotation marks.
const QUOTED: [(&str, &str, Option<&str>, &str); 2] = [
    ("apostrophe", "it's\\so", Some("it's\\\\so"), "it\\'s\\\\so"),
    ("quotes", "it's\t\"so\"", None, "it\\'s\\t\"so\""),
];

/// While the first target check describes the volumes, the mappings file changes to the same record
/// under another volume, to an empty file, or to no file. The launch reads the file anew and takes
/// the target check's verdict and the launch identity's facts from that one read: each run is
/// INVALID with its status at NOT_STARTED, no start is asked of the plane, and the episode holds no
/// case, no launch identity and no case log. Each scene ends with the check's own sentence:
/// `unexpected targets` for the other volume, the record rule's for the empty file, and the read's
/// for the absent file, which names the file as the program writes it: `'<d>/mappings'` stands for
/// the representation of that path under the scene's directory, with the quotation marks the
/// representation takes. In a window of [`QUOTED`], whose temporary directory the role names, the
/// scene of the absent file also holds its whole sentence to the path written out. The window's
/// directory stands in it as the row spells it, with the scene's directory and the file's name
/// behind it: between double quotation marks where the row gives that spelling and no name
/// above the window's directory holds such a mark, and else between apostrophes. The names
/// above the window's directory, which the host gives, stand with a backslash ahead of each
/// backslash and each mark. The observer log of
/// the last refused scene holds a line that is no event, which a read of the frontier would return
/// as the run's error. In the control the file's own bytes are written again at that moment, and
/// the case starts.
#[test]
fn a_mapping_that_changes_ahead_of_the_launch_s_read_is_invalid_and_starts_no_case() {
    let role = crate::fis_support::window::role();
    let quoted = QUOTED.iter().find(|row| Some(row.0) == role.as_deref());
    let slow = || {
        describe(
            Some(crate::fis_support::episode::described(&[volume(&[])])),
            1.0,
        )
    };
    type Change = fn(String) -> Post;
    let changes: [(&str, Change, Option<&[u8]>, &str); 3] = [
        (
            "another volume",
            |own| {
                Post::Replace(
                    own.replace(crate::fis_support::VOLUME, "vol-0fedcba9876543210")
                        .into_bytes(),
                )
            },
            None,
            "unexpected targets ['vol-0123456789abcdef0']",
        ),
        (
            "an empty file",
            |_| Post::Replace(Vec::new()),
            None,
            "the mappings record no volume",
        ),
        (
            "no file",
            |_| Post::Remove,
            Some(b"[1]\n"),
            "the mappings file cannot be read: [Errno 2] No such file or directory: '<d>/mappings'",
        ),
    ];
    for (change, post, observed, sentence) in changes {
        let mut scene = Scene::new("mapping-changed-ahead-of-launch", "fis-read-latency");
        let own = fs::read_to_string(scene.path("mappings")).expect("the mappings file reads");
        let sentence = scene.scratch.filled(sentence);
        if let Some(line) = observed {
            crate::fis_support::clock::append(&scene.log(), line)
                .expect("the observer log takes a line that is no event");
        }
        scene.replies(vec![slow()]);
        scene
            .plane
            .clock
            .post_at(T0 + 0.5, scene.path("mappings"), post(own));
        scene.ready_at(T0 + 1.5, 1);
        let ran = scene.run();
        assert_eq!(
            ran.stopped, None,
            "{change}: no error, which a read of a seeded observer log would return"
        );
        assert_eq!(
            ran.verdict(),
            ("INVALID".to_owned(), sentence.clone()),
            "{change}: the check's own sentence"
        );
        if let Some((_, parent, double, single)) = quoted.filter(|_| change == "no file") {
            let path = scene.path("mappings");
            let path = path.to_str().expect("the scratch path is UTF-8");
            let directory = scene.scratch.path().file_name().and_then(OsStr::to_str);
            let directory = directory.expect("the scene's directory has a name that is text");
            let above = path
                .strip_suffix(&format!("/{parent}/{directory}/mappings"))
                .unwrap_or_else(|| panic!("the scene lies below the window's directory: {path}"));
            let (mark, name) = match double.filter(|_| !above.contains('"')) {
                Some(name) => ('"', name),
                None => ('\'', *single),
            };
            let mut written = String::from(mark);
            for character in above.chars() {
                if character == '\\' || character == mark {
                    written.push('\\');
                }
                written.push(character);
            }
            written.push_str(&format!("/{name}/{directory}/mappings{mark}"));
            assert_eq!(
                sentence,
                format!(
                    "the mappings file cannot be read: [Errno 2] No such file or directory: \
                     {written}"
                ),
                "the window's directory stands as its row spells it"
            );
        }
        assert_eq!(
            (ran.started, scene.plane.starts.log.len()),
            (false, 0),
            "{change}: the episode holds no case and the plane was asked for no start"
        );
        assert_eq!(
            scene.calls(),
            [DESCRIBE],
            "{change}: the first check's describe is the only call"
        );
        assert_eq!(ran.status(), "NOT_STARTED", "{change}");
        assert_eq!(ran.launch_identity, None, "{change}");
        assert_eq!(ran.case_log, None, "{change}");
    }
    let mut control = Scene::new("mapping-rewritten-ahead-of-launch", "fis-read-latency");
    let own = fs::read(control.path("mappings")).expect("the mappings file reads");
    control.replies(vec![slow(), describe(None, 0.0)]);
    control
        .plane
        .clock
        .post_at(T0 + 0.5, control.path("mappings"), Post::Replace(own));
    control.ready_at(T0 + 1.5, 1);
    let ran = control.run();
    assert_eq!(ran.stopped, None);
    assert_eq!(
        (ran.started, control.plane.starts.log.len()),
        (true, 1),
        "the unchanged file starts the case, by one start"
    );
    assert_eq!(
        control.calls(),
        [DESCRIBE, DESCRIBE],
        "the run passed readiness and its next check got no reply"
    );
}

/// The control of the launch's fresh read where the record passes. While the first target check
/// describes the volumes, another eligible record of the contract's volume takes the file's place
/// by a rename, as a writer publishes a whole file. The case starts, by one start, and the launch
/// identity holds the facts of the published record: its digest, the SHA-256 that `sha256sum`
/// prints for the record written out here, and its functions, the one `nvme.bdf` it names. A
/// launch that kept the facts of the file the first check read, or that read on through a
/// descriptor of the file the rename replaced, holds the digest of the scene's own record, which
/// differs from the published one in its `nvme.bdf` alone, and one that kept the parsed facts
/// under a digest it read anew holds the scene's own function.
///
/// The publication is a new file: a descriptor opened on the scene's own file ahead of the run
/// reads that file's bytes behind it, while the path gives the published record.
#[test]
fn a_record_published_during_the_first_check_is_the_one_the_launch_identity_names() {
    let published = "format=4\nnvme.volume=vol-0123456789abcdef0\nnvme.bdf=0000:00:1e.0\n\
                     nvme.kind=ebs\nnvme.pci=1d0f:8061\n";
    let digest = "2bc509523fa68b38e5f1bf2c4c406a1573561a43e102243bdeefb19ccaf54a06";
    let mut scene = Scene::new("mapping-published-ahead-of-launch", "fis-read-latency");
    let own = fs::read_to_string(scene.path("mappings")).expect("the mappings file reads");
    let mut replaced = File::open(scene.path("mappings")).expect("the scene's own file opens");
    assert_eq!(
        own.replace("0000:00:1f.0", "0000:00:1e.0"),
        published,
        "the published record is the scene's own under another function"
    );
    assert_ne!(own, published);
    scene.replies(vec![
        describe(
            Some(crate::fis_support::episode::described(&[volume(&[])])),
            1.0,
        ),
        describe(None, 0.0),
    ]);
    scene.plane.clock.post_at(
        T0 + 0.5,
        scene.path("mappings"),
        Post::Publish(published.as_bytes().to_vec()),
    );
    scene.ready_at(T0 + 1.5, 1);
    let ran = scene.run();
    assert_eq!(ran.stopped, None);
    assert_eq!(
        (ran.started, scene.plane.starts.log.len()),
        (true, 1),
        "the published record starts the case, by one start"
    );
    let Some(Value::Object(identity)) = &ran.launch_identity else {
        panic!("the launch identity is recorded: {:?}", ran.launch_identity);
    };
    let Some(Value::Object(facts)) = identity.get("mappings") else {
        panic!("the identity holds the file's facts: {identity:?}");
    };
    assert_eq!(
        (facts.get("sha256"), facts.get("functions")),
        (
            Some(&Value::String(Text::from(digest))),
            Some(&Value::Array(vec![Value::String(Text::from(
                "0000:00:1e.0"
            ))])),
        ),
        "the identity holds the digest and the function of the record published during the \
         first check"
    );
    let mut behind = String::new();
    replaced
        .read_to_string(&mut behind)
        .expect("the replaced file reads");
    let standing = fs::read_to_string(scene.path("mappings")).expect("the mappings file reads");
    assert_eq!(
        (behind, standing),
        (own, published.to_owned()),
        "the publication is a new file: the replaced one keeps its bytes"
    );
}

/// The refusal of an absent mappings file names the path as the program writes it, whichever
/// quotation marks the path holds. The windows of [`QUOTED`] run the scenes of the changed
/// mappings file under a temporary directory whose name holds an apostrophe and a backslash,
/// and under one whose name holds an apostrophe, a tab and two double quotation marks; each
/// scene's own directory lies below that name.
#[test]
fn the_refusal_of_an_absent_mappings_file_holds_under_a_directory_named_with_an_apostrophe() {
    use crate::fis_support::window::{passed, window};
    let name = "fis_controller::run::a_mapping_that_changes_ahead_of_the_launch_s_read_is_invalid_and_starts_no_case";
    for (role, directory, ..) in QUOTED {
        let scratch = crate::fis_support::Folder::new("run-quoted");
        let parent = scratch.path().join(directory);
        crate::paths::tests::private_dir(&parent).expect("the directory is made");
        let tmpdir = parent.to_str().expect("the scratch path is UTF-8");
        passed(name, &window(name, role, &[], &[("TMPDIR", tmpdir)]));
    }
}

/// While the first target check describes the volumes, the mappings file grows to one byte past
/// the format's byte bound: the scene's own record with `#` bytes behind it. The launch's read
/// refuses the file with the target check's sentence for a file past the bound: the run is INVALID
/// with its status at NOT_STARTED, no start is asked of the plane, and the episode holds no case,
/// no launch identity and no case log. The case fails on a soft file size limit below that length
/// before it posts the file.
#[test]
fn a_mappings_file_that_grows_past_the_bound_ahead_of_the_launch_is_invalid_and_starts_no_case() {
    let past = MAPPINGS_BYTES + 1;
    crate::pre_push_checks::file_size::soft_file_size_at_least(
        u64::try_from(past).expect("the length fits 64 bits"),
    );
    let mut scene = Scene::new("mapping-grown-ahead-of-launch", "fis-read-latency");
    let mut grown = fs::read(scene.path("mappings")).expect("the mappings file reads");
    grown.resize(past, b'#');
    scene.replies(vec![describe(
        Some(crate::fis_support::episode::described(&[volume(&[])])),
        1.0,
    )]);
    scene
        .plane
        .clock
        .post_at(T0 + 0.5, scene.path("mappings"), Post::Replace(grown));
    scene.ready_at(T0 + 1.5, 1);
    let ran = scene.run();
    assert_eq!(ran.stopped, None);
    assert_eq!(
        ran.verdict(),
        (
            "INVALID".to_owned(),
            "the mappings file is larger than 3276766 bytes".to_owned()
        )
    );
    assert_eq!(
        (ran.started, scene.plane.starts.log.len()),
        (false, 0),
        "the episode holds no case and the plane was asked for no start"
    );
    assert_eq!(
        scene.calls(),
        [DESCRIBE],
        "the first check's describe is the only call"
    );
    assert_eq!(ran.status(), "NOT_STARTED");
    assert_eq!(ran.launch_identity, None);
    assert_eq!(ran.case_log, None);
}

/// The mappings file holds a `patch` label that ends in a form feed and the text `nvme.volume`, on
/// a line ahead of the line that gives the contract's volume, and nothing changes the file. The
/// form feed is ordinary text of the label, as the binder reads it, so the target check and the
/// launch both take the contract's volume from the line behind it: the case starts, by one start,
/// under a launch identity whose facts name that volume. The case then ends ahead of its readiness,
/// which ends the run.
#[test]
fn a_bare_volume_key_behind_a_form_feed_in_a_patch_label_starts_the_case() {
    let mut scene = Scene::new("bare-key-in-label", "fis-read-latency");
    fs::write(
        scene.path("mappings"),
        "format=4\nwc.patch=x\u{c}nvme.volume\nnvme.volume=vol-0123456789abcdef0\n\
         nvme.bdf=0000:00:1f.0\nnvme.kind=ebs\nnvme.pci=1d0f:8061\n",
    )
    .expect("the record is written");
    scene.replies(vec![describes(&volume(&[]))]);
    let handle = scene.case();
    handle.end_at(T0 + 0.2, 1);
    let ran = scene.run();
    assert_eq!(ran.stopped, None);
    assert_eq!(
        (ran.started, scene.plane.starts.log.len()),
        (true, 1),
        "the case started, by one start"
    );
    let Some(Value::Object(identity)) = &ran.launch_identity else {
        panic!("the launch identity is recorded: {:?}", ran.launch_identity);
    };
    let Some(Value::Object(facts)) = identity.get("mappings") else {
        panic!("the identity holds the file's facts: {identity:?}");
    };
    assert_eq!(
        facts.get("volume"),
        Some(&Value::String(Text::from("vol-0123456789abcdef0"))),
        "the facts name the volume of the line behind the label"
    );
    assert_eq!(
        ran.verdict(),
        (
            "INCONCLUSIVE".to_owned(),
            "the case ended or stalled before its readiness".to_owned()
        )
    );
    assert_eq!(ran.status(), "NOT_STARTED");
    assert_eq!(scene.calls(), [DESCRIBE], "nothing was created or started");
}

/// Between case start and readiness, the mappings file loses the volume entry, disappears, or lists
/// a local NVMe device for the same volume. The launch identity records the volume mapping at case
/// start. The post-readiness check rereads the mappings file and rejects the target as INVALID
/// before fault injection.
#[test]
fn a_mapping_that_goes_missing_behind_the_case_s_start_is_read_anew_after_readiness() {
    for (post, reason) in [
        (Post::Replace(Vec::new()), "the mappings record no volume"),
        (Post::Remove, "the mappings file cannot be read"),
        (
            Post::Replace(recorded("nvme", "1d0f:cd01").into_bytes()),
            "the mappings record kind ['nvme'] on ['1d0f:cd01'], which is no EBS volume",
        ),
    ] {
        let mut scene = Scene::new("mapping-gone-late", "fis-read-latency");
        scene.replies(vec![describes(&volume(&[]))]);
        let facts =
            kestrike_tools::hardware_host::mappings_facts(scene.path("mappings").as_os_str())
                .expect("the mappings file has facts");
        scene.plane.starts.watched = vec![scene.path("mappings")];
        scene
            .plane
            .clock
            .post_at(T0 + 0.2, scene.path("mappings"), post);
        scene.ready_at(T0 + 0.5, 1);
        let ran = scene.run();
        assert_eq!(ran.stopped, None);
        assert_eq!(
            scene.plane.starts.stood,
            [[true]],
            "the mapping stood when the case started"
        );
        let Some(Value::Object(identity)) = &ran.launch_identity else {
            panic!("the launch identity is recorded: {:?}", ran.launch_identity);
        };
        assert_eq!(
            identity.get("mappings"),
            Some(&Value::Object(facts)),
            "the identity holds the file's facts as the case started under it"
        );
        let (verdict, first) = ran.verdict();
        assert_eq!(verdict, "INVALID");
        assert!(first.contains(reason), "{first}");
        assert_eq!(scene.calls(), [DESCRIBE], "nothing was created or started");
        assert!(ran.started, "the case had started");
    }
}

fn recorded(kind: &str, pair: &str) -> String {
    let lines = |mappings: &str, key: &str| -> Vec<String> {
        mappings
            .lines()
            .filter(|line| line.split_once('=').map_or(*line, |(head, _)| head) == key)
            .map(str::to_owned)
            .collect()
    };
    let found: Vec<String> = rows("validate", "record")
        .into_iter()
        .map(|(_, row)| text(row.get("mappings").expect("the row holds its mappings")).to_owned())
        .filter(|mappings| {
            lines(mappings, "nvme.kind") == [format!("nvme.kind={kind}")]
                && lines(mappings, "nvme.pci") == [format!("nvme.pci={pair}")]
        })
        .collect();
    let [mappings] = found.as_slice() else {
        panic!("one row records {kind} on {pair}: {found:?}");
    };
    mappings.clone()
}

#[test]
fn a_recorded_local_device_is_invalid_with_nothing_described_or_started() {
    for (kind, pair) in [("nvme", "1d0f:cd01"), ("hdd", "1d0f:cd02")] {
        let mut scene = Scene::new("local-record", "fis-read-latency");
        let mappings = recorded(kind, pair);
        assert!(
            mappings.contains("\nnvme.volume=vol-0123456789abcdef0\n"),
            "{mappings}"
        );
        fs::write(scene.path("mappings"), mappings).expect("the record is written");
        let ran = scene.run();
        assert_eq!(ran.stopped, None, "{kind}");
        assert_eq!(
            ran.verdict(),
            (
                "INVALID".to_owned(),
                format!(
                    "the mappings record kind ['{kind}'] on ['{pair}'], which is no EBS volume"
                )
            )
        );
        assert!(scene.calls().is_empty(), "{kind}: nothing was described");
        assert!(scene.plane.starts.log.is_empty(), "{kind}: no case started");
        assert!(!ran.started, "{kind}");
    }
}

/// During template creation, the mappings file changes to identify a local NVMe device for the same
/// volume. The check before the start rereads the file and rejects the target as INVALID; the
/// controller records the template ID and leaves the status at NOT_STARTED.
#[test]
fn a_record_that_turns_local_behind_the_template_s_creation_is_refused_ahead_of_the_start() {
    let mut scene = Scene::new("local-behind-creation", "fis-read-latency");
    let eligible = volume(&[]);
    scene.replies(vec![
        describes(&eligible),
        describes(&eligible),
        create(Some(CREATED), 1.0),
    ]);
    scene.ready_at(T0 + 0.01, 1);
    scene.plane.clock.post_at(
        T0 + 0.75,
        scene.path("mappings"),
        Post::Replace(recorded("nvme", "1d0f:cd01").into_bytes()),
    );
    let ran = scene.run();
    assert_eq!(ran.stopped, None);
    assert_eq!(
        ran.verdict(),
        (
            "INVALID".to_owned(),
            "the mappings record kind ['nvme'] on ['1d0f:cd01'], which is no EBS volume".to_owned()
        )
    );
    assert_eq!(
        scene.calls(),
        [DESCRIBE, DESCRIBE, CREATE],
        "the record was refused with nothing described behind the creation and nothing started"
    );
    assert_eq!(ran.text("template_id"), "EXT1");
    assert_eq!(ran.status(), "NOT_STARTED");
    assert!(ran.started, "the case had started");
    assert_eq!(ran.requested_ns, None, "no start was requested");
}

/// The case starts with the lane's words, the six variables, the reservation and its output in
/// `fis-<episode>.case.log`, truncated at the start; the launch identity names the lane profile and
/// role, the episode, the checkout's revision and the mappings file's facts; the run's deadline is
/// set once the case stands. The sixth variable hands the case the contract's volume: the
/// controller's own environment names another volume under that variable, and the start carries
/// the contract's.
#[test]
fn the_case_starts_with_the_lane_s_words_variables_log_and_reservation() {
    let mut scene = Scene::new("launch", "fis-read-latency");
    scene.environ.push((
        OsString::from("KESTRIKE_FIS_EXPECTED_VOLUME"),
        OsString::from("vol-0fedcba9876543210"),
    ));
    scene.plane.starts.takes = std::time::Duration::from_millis(500);
    fs::create_dir(scene.path("artifacts")).expect("the artifacts directory is made");
    fs::create_dir(scene.path("custody")).expect("the custody directory is made");
    let log = scene.path("artifacts").join("fis-e1.case.log");
    fs::write(&log, "an earlier run's output\n").expect("the earlier log is written");
    scene.reservation = Some(
        kestrike_tools::hardware_host::reserve_host(&scene.path("custody"))
            .expect("the reservation opens")
            .expect("the host is free"),
    );
    let eligible = volume(&[]);
    scene.replies(vec![
        describe(
            Some(crate::fis_support::episode::described(
                std::slice::from_ref(&eligible),
            )),
            1.0,
        ),
        describes(&eligible),
        create(Some(CREATED), 0.0),
        describes(&eligible),
        start(Some(STARTED), 0.0),
    ]);
    scene.ready_at(T0 + 2.0, 1);
    let handle = scene.case();
    let ran = scene.run();
    assert_eq!(ran.stopped, None);
    assert_eq!(
        scene.plane.starts.log,
        [scene.launch()],
        "one start, of the script's launch"
    );
    assert_eq!(
        scene.plane.starts.log[0].words[..3],
        ["/usr/bin/env", "lane stand-in", ""],
        "the lane is split by the shell's rules: a quoted space and an empty word"
    );
    assert!(
        scene.plane.starts.log[0].reserved,
        "the case holds the reservation"
    );
    assert_eq!(
        scene.plane.starts.log[0].environment.get(5),
        Some(&(
            OsString::from("KESTRIKE_FIS_EXPECTED_VOLUME"),
            OsString::from("vol-0123456789abcdef0")
        )),
        "the sixth variable is the contract's volume, not the one the controller's environment names"
    );
    assert_eq!(ran.case_log.as_deref(), Some(log.as_path()));
    handle
        .output(b"the case writes\n")
        .expect("the case writes to its log");
    assert_eq!(
        fs::read_to_string(&log).expect("reads"),
        "the case writes\n"
    );
    let facts = kestrike_tools::hardware_host::mappings_facts(scene.path("mappings").as_os_str())
        .expect("the mappings file has facts");
    let mut identity = kestrike_tools::json::Object::new();
    for (key, text) in [
        ("profile", "fis-read"),
        ("role", "owner"),
        ("episode", "e1"),
    ] {
        identity.insert(key, Value::String(text.into()));
    }
    identity.insert("revision", Value::String(Scene::revision().into()));
    identity.insert("mappings", Value::Object(facts));
    assert_eq!(ran.launch_identity, Some(Value::Object(identity)));
    let contract =
        kestrike_tools::fis_controller::check_operator(&scene.contract).expect("admitted");
    let profile = crate::fis_support::member(&scene.profiles, &["profiles", "fis-read-latency"]);
    let bound = kestrike_tools::fis_controller::run_bound(profile, &contract, scene.aws_seconds)
        .expect("the bound sums");
    let behind = ran.run_deadline.expect("the run's deadline is set") - bound - T0;
    assert!(
        (1.5..1.51).contains(&behind),
        "the deadline's reading is behind the first check, which takes 1 s, and behind the case's \
         start, which takes 0.5 s, and ahead of the readiness a second on: {behind}"
    );
}

/// A case started without a reservation is started without one: the control of the reservation's
/// presence in the start.
#[test]
fn a_case_started_without_a_reservation_holds_none() {
    let mut scene = Scene::new("unreserved", "fis-read-latency");
    lost_start(&mut scene);
    let ran = scene.run();
    assert_eq!(ran.stopped, None);
    assert_eq!(scene.plane.starts.log.len(), 1);
    assert!(!scene.plane.starts.log[0].reserved);
}

/// The frontier is the log's highest ordinal, read before the case starts, so a `ready` event an
/// earlier run of the episode left is no readiness of this run, though a later line holds a lower
/// ordinal: the readiness window passes and the run stalls. The same log with a `ready` event the
/// new case appends the moment it starts lies past the frontier, and the run goes on.
#[test]
fn a_ready_event_an_earlier_run_left_is_no_readiness_for_this_run() {
    for fresh in [false, true] {
        let mut scene = Scene::new("frontier", "fis-read-latency");
        scene.profile_set("ready_seconds", "1");
        fs::create_dir(scene.path("observer")).expect("the observer directory is made");
        fs::write(
            scene.log(),
            [scene.event("ready", 2), scene.event("observed", 1)].concat(),
        )
        .expect("the earlier run's event is written");
        let eligible = volume(&[]);
        let mut replies = vec![describes(&eligible)];
        if fresh {
            replies.extend([
                describes(&eligible),
                create(Some(CREATED), 0.0),
                describes(&eligible),
                start(Some(STARTED), 0.0),
            ]);
            scene.plane.starts.appends = Some((scene.log(), scene.event("ready", 3)));
        }
        scene.replies(replies);
        let ran = scene.run();
        assert_eq!(ran.stopped, None);
        if fresh {
            assert_eq!(ran.verdict(), held(), "the new case's readiness is read");
            assert_eq!(ran.text("experiment_id"), "EXP1");
        } else {
            assert_eq!(
                ran.verdict(),
                (
                    "INCONCLUSIVE".to_owned(),
                    "the case ended or stalled before its readiness".to_owned()
                )
            );
            assert_eq!(scene.calls(), [DESCRIBE], "nothing was created or started");
        }
    }
}

/// A custody marker that cannot be written ends the run before the creation: no creation and no
/// start is sent and no tag is held as a creation that may be lost. The control is every other case
/// of the module, whose custody directory can be made.
#[test]
fn an_arming_that_fails_sends_no_creation() {
    let mut scene = Scene::new("arming-fails", "fis-read-latency");
    scene
        .scratch
        .file("custody", b"a file where the custody directory is named");
    let eligible = volume(&[]);
    scene.replies(vec![describes(&eligible), describes(&eligible)]);
    scene.ready_at(T0 + 0.01, 1);
    let ran = scene.run();
    assert!(
        matches!(ran.stopped, Some(Stopped::Failed(_))),
        "the marker's write fails: {:?}",
        ran.stopped
    );
    assert_eq!(scene.calls(), [DESCRIBE, DESCRIBE], "nothing was created");
    assert_eq!(ran.lost_creation, None, "no creation is held as lost");
    assert_eq!(
        ran.verdict(),
        held(),
        "the run records no failure of its own"
    );
}

/// The creation's tag and the start's token are `template-` and `start-` with the 32 lowercase
/// hexadecimal digits of a version 4 UUID, and two runs draw two tags and two tokens.
#[test]
fn the_tag_and_the_token_are_version_4_uuids_drawn_anew_for_each_run() {
    let mut drawn = Vec::new();
    for _ in 0..2 {
        let mut scene = Scene::new("tokens", "fis-read-latency");
        lost_start(&mut scene);
        let ran = scene.run();
        for (key, prefix) in [("template_token", "template-"), ("start_token", "start-")] {
            let value = ran.text(key);
            let digits = value
                .strip_prefix(prefix)
                .unwrap_or_else(|| panic!("{value}"));
            assert_eq!(digits.len(), 32, "{value}");
            assert!(
                digits
                    .bytes()
                    .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')),
                "{value}"
            );
            assert_eq!(digits.as_bytes()[12], b'4', "the version is 4: {value}");
            assert!(
                matches!(digits.as_bytes()[16], b'8' | b'9' | b'a' | b'b'),
                "{value}"
            );
            drawn.push(value);
        }
    }
    drawn.sort();
    drawn.dedup();
    assert_eq!(drawn.len(), 4, "each tag and token is drawn anew");
}

/// A link at the observer log's name, or at the receipt's name, is the controller's rejection at the
/// episode's construction; the same name with a regular file there, and with nothing there, builds.
#[test]
fn a_link_at_the_observer_log_s_or_the_receipt_s_name_is_rejected_at_construction() {
    for (directory, name, what) in [
        ("observer", "e1.jsonl", "the observer log "),
        (
            "artifacts",
            "fis-fis-read-latency-e1.json",
            "the receipt path ",
        ),
    ] {
        for linked in [true, false] {
            let mut scene = Scene::new("construction-link", "fis-read-latency");
            let target = scene.scratch.file("elsewhere", b"kept\n");
            fs::create_dir(scene.path(directory)).expect("the directory is made");
            let at = scene.path(directory).join(name);
            if linked {
                symlink(&target, &at).expect("the link is planted");
            } else {
                fs::write(&at, "").expect("the file is written");
            }
            let refused = scene.refused();
            if linked {
                let Some(Stopped::Rejected(rejected)) = &refused else {
                    panic!("the construction is rejected: {refused:?}");
                };
                assert_eq!(
                    rejected.sentence().to_str(),
                    Some(format!("{what}{} is a symlink", at.display()).as_str())
                );
                assert_eq!(fs::read_to_string(&target).expect("reads"), "kept\n");
            } else {
                assert_eq!(refused, None, "a regular file at the name builds");
            }
            assert!(scene.plane.calls.log.is_empty() && scene.plane.starts.log.is_empty());
        }
    }
    assert_eq!(
        Scene::new("construction", "fis-read-latency").refused(),
        None
    );
}

#[test]
fn a_signal_that_stands_at_a_refusal_returns_the_interruption_and_records_no_failure() {
    let arrange = |scene: &mut Scene| {
        scene.replies(vec![describes(&volume(&[]))]);
        scene
            .plane
            .clock
            .post_at(T0 + 0.2, scene.path("mappings"), Post::Remove);
        scene.ready_at(T0 + 0.5, 1);
    };
    let mut control = Scene::new("signal-at-refusal", "fis-read-latency");
    arrange(&mut control);
    let ran = control.run();
    assert_eq!(ran.stopped, None);
    let (verdict, reason) = ran.verdict();
    assert_eq!(verdict, "INVALID", "{reason}");
    assert!(
        reason.starts_with("the mappings file cannot be read"),
        "{reason}"
    );
    assert_eq!(control.calls(), [DESCRIBE]);
    let ended = control.plane.clock.now();
    let mut scene = Scene::new("signal-at-refusal", "fis-read-latency");
    arrange(&mut scene);
    let delivered = crate::fis_support::delivered();
    scene.signals = Some(delivered);
    scene
        .plane
        .clock
        .signal_at(ended as f64 / 1e9, Signal::Terminate, delivered);
    let ran = scene.run();
    assert_eq!(scene.calls(), [DESCRIBE], "the refused check asks nothing");
    assert!(ran.started, "the case had started");
    assert_eq!(
        scene.plane.clock.now(),
        ended,
        "the twin ran to the control's end"
    );
    assert_eq!(
        ran.stopped,
        Some(Stopped::Failed(Failure::Interrupted(Interrupted(
            Signal::Terminate
        ))))
    );
    assert_eq!(
        ran.verdict(),
        held(),
        "nothing is recorded beside the interruption"
    );
    assert_eq!(ran.status(), "NOT_STARTED");
}

/// A case's start that fails is the run's error: the episode holds no case and no run deadline, one
/// start was asked for, and nothing follows the first check.
#[test]
fn a_case_start_that_fails_is_the_run_s_error_with_no_case_and_no_deadline() {
    let mut scene = Scene::new("start-fails", "fis-read-latency");
    scene.replies(vec![describes(&volume(&[]))]);
    let ran = scene.run_over(&Disk);
    let Some(Stopped::Failed(Failure::System(error))) = &ran.stopped else {
        panic!("the start's error is the run's: {:?}", ran.stopped);
    };
    assert_eq!(error.errno(), Some(libc::ENOENT));
    assert!(!ran.started, "the episode holds no case");
    assert_eq!(ran.run_deadline, None, "no run deadline is set");
    assert_eq!(scene.plane.starts.log.len(), 1, "one start was asked for");
    assert_eq!(scene.calls(), [DESCRIBE], "nothing follows the first check");
    assert_eq!(
        ran.verdict(),
        held(),
        "the run records no failure of its own"
    );
}

/// A launch that fails ahead of the start asks for no start and makes no case log: a `--lane` the
/// shell cannot split, an observer log whose line is no event, a profile whose bound cannot be
/// read, the revision's `git` that exits 1 or cannot start, a directory at a mark's name, and an
/// observer log whose ordinals have no common order, each a step's failure; and a bound past the
/// largest float, the bound's error. The control is the same scene as it stands, which starts its
/// case.
#[test]
fn a_launch_that_fails_ahead_of_the_start_starts_no_case() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Fault {
        None,
        Quotation,
        Backslash,
        Frontier,
        ReadyText,
        NoDuration,
        GitExits,
        GitMissing,
        GitBytes,
        MarkDirectory,
        Unordered,
        Overflow,
    }
    for fault in [
        Fault::None,
        Fault::Quotation,
        Fault::Backslash,
        Fault::Frontier,
        Fault::ReadyText,
        Fault::NoDuration,
        Fault::GitExits,
        Fault::GitMissing,
        Fault::GitBytes,
        Fault::MarkDirectory,
        Fault::Unordered,
        Fault::Overflow,
    ] {
        let mut scene = Scene::new("launch-fails", "fis-read-latency");
        scene.replies(vec![describes(&volume(&[]))]);
        scene.case();
        match fault {
            Fault::None => {}
            Fault::Quotation => scene.lane = "/usr/bin/env 'lane".to_owned(),
            Fault::Backslash => scene.lane = "/usr/bin/env lane\\".to_owned(),
            Fault::Frontier => {
                fs::create_dir(scene.path("observer")).expect("the observer directory is made");
                fs::write(scene.log(), "[1]\n").expect("the line is written");
            }
            Fault::ReadyText => scene.profile_set("ready_seconds", r#""soon""#),
            Fault::NoDuration => crate::fis_support::place(
                &mut scene.profiles,
                &["profiles", "fis-read-latency", "duration_seconds"],
                None,
            ),
            Fault::GitExits | Fault::GitMissing => {
                let git = scene.path("bin").join("git");
                fs::remove_file(&git).expect("the scene's git is unlinked");
                if fault == Fault::GitExits {
                    symlink("/usr/bin/false", &git).expect("the failing git is linked");
                }
            }
            Fault::GitBytes => {
                let git = scene.path("bin").join("git");
                fs::remove_file(&git).expect("the scene's git is unlinked");
                crate::pre_push_checks::push::executable(&git, "#!/bin/sh\nprintf '\\377\\n'\n");
            }
            Fault::MarkDirectory => {
                fs::create_dir_all(scene.mark("ended")).expect("a directory stands at the mark");
            }
            Fault::Unordered => {
                fs::create_dir(scene.path("observer")).expect("the observer directory is made");
                let first = String::from_utf8(scene.event("start", 1)).expect("UTF-8");
                let second = first.replace(r#""ordinal": 1"#, r#""ordinal": "a""#);
                fs::write(scene.log(), format!("{first}{second}")).expect("the lines are written");
            }
            Fault::Overflow => {
                scene.profile_set("duration_seconds", &format!("1{}", "0".repeat(400)))
            }
        }
        let ran = scene.run_over(&Disk);
        let log = scene.path("artifacts").join("fis-e1.case.log");
        assert_eq!(scene.calls(), [DESCRIBE], "{fault:?}");
        if fault == Fault::None {
            assert_eq!(
                scene.plane.starts.log.len(),
                1,
                "the control starts its case"
            );
            assert!(log.exists(), "the control makes its case log");
            continue;
        }
        if fault == Fault::Overflow {
            assert!(
                matches!(ran.stopped, Some(Stopped::Bound(_))),
                "a bound past the largest float is the bound's error: {:?}",
                ran.stopped
            );
        } else {
            let Some(Stopped::Failed(failure)) = &ran.stopped else {
                panic!("{fault:?} is a step's failure: {:?}", ran.stopped);
            };
            let shown = failure.to_string();
            match fault {
            Fault::Quotation => {
                assert_eq!(failure, &Failure::Refused("No closing quotation".into()))
            }
            Fault::Backslash => {
                assert_eq!(failure, &Failure::Refused("No escaped character".into()))
            }
            Fault::Frontier => assert!(matches!(failure, Failure::Unreadable(_)), "{shown}"),
            Fault::ReadyText => assert_eq!(
                failure,
                &Failure::Unreadable(
                    "a FIS profile's ready_seconds 'soon' is not a number of seconds".into()
                )
            ),
            Fault::NoDuration => assert_eq!(
                failure,
                &Failure::Unreadable("a FIS profile holds no duration_seconds".into())
            ),
            Fault::GitExits => assert_eq!(
                failure,
                &Failure::Refused("git rev-parse HEAD exited 1: ".into())
            ),
            Fault::GitBytes => assert_eq!(
                failure,
                &Failure::Unreadable("git rev-parse HEAD wrote output that is no UTF-8".into())
            ),
            Fault::GitMissing | Fault::MarkDirectory => {
                let Failure::System(error) = failure else {
                    panic!("{fault:?} is the system's error: {shown}");
                };
                let errno = if fault == Fault::GitMissing {
                    libc::ENOENT
                } else {
                    libc::EISDIR
                };
                assert_eq!(error.errno(), Some(errno), "{shown}");
            }
            Fault::Unordered => assert_eq!(
                failure,
                &Failure::Unreadable(
                    "an observer event's ordinal, of type string, has no order beside its frontier, of type integer".into()
                )
            ),
            Fault::None | Fault::Overflow => unreachable!("the control and the bound ended above"),
        }
        }
        assert!(scene.plane.starts.log.is_empty(), "{fault:?}: no start");
        assert!(!ran.started, "{fault:?}");
        assert!(
            crate::fis_support::absent(&log),
            "{fault:?}: no case log is made"
        );
        assert_eq!(ran.verdict(), held(), "{fault:?}");
    }
}

/// A FIFO at the case log's name is refused by the open, which waits for no reader, and starts no
/// case. With no reader the run ends with the open's own error, `ENXIO`, ahead of the watch's
/// bound: an open that waits for a reader returns only once the watch opens one, and the case
/// fails on that. With a reader that the case holds open the run ends with the error of an
/// entry that is no regular file, where an open that asks no descriptor hands the FIFO to the
/// lane as its log and starts the case.
#[test]
fn a_fifo_at_the_case_log_s_name_is_refused_with_no_wait_and_starts_no_case() {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::OpenOptionsExt;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Instant;

    let bound = Duration::from_secs(10);
    let reader = |log: &Path| {
        fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(log)
    };
    for (held, errno) in [(false, libc::ENXIO), (true, libc::EINVAL)] {
        let mut scene = Scene::new("case-log-fifo", "fis-read-latency");
        fs::create_dir(scene.path("artifacts")).expect("the artifacts directory is made");
        let log = scene.path("artifacts").join("fis-e1.case.log");
        let name = std::ffi::CString::new(log.as_os_str().as_bytes()).expect("no NUL byte");
        // SAFETY: `name` is a NUL-terminated path that outlives the call, which reads it alone.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        let standing = held.then(|| reader(&log).expect("the FIFO's reader opens"));
        scene.replies(vec![describes(&volume(&[]))]);
        let done = Arc::new(AtomicBool::new(false));
        let watch = {
            let (done, log) = (Arc::clone(&done), log.clone());
            std::thread::spawn(move || {
                let end = Instant::now() + bound;
                while !done.load(Ordering::SeqCst) && Instant::now() < end {
                    std::thread::sleep(Duration::from_millis(5));
                }
                let waited = !done.load(Ordering::SeqCst);
                let released = waited.then(|| reader(&log));
                while !done.load(Ordering::SeqCst) && Instant::now() < end + bound {
                    std::thread::sleep(Duration::from_millis(5));
                }
                drop(released);
                waited
            })
        };
        let ran = scene.run();
        done.store(true, Ordering::SeqCst);
        let waited = watch.join().expect("the watch ends");
        assert!(!waited, "held {held}: the open waited for a reader");
        let Some(Stopped::Failed(Failure::System(error))) = &ran.stopped else {
            panic!(
                "held {held}: the open's error is the run's: {:?}",
                ran.stopped
            );
        };
        assert_eq!(error.errno(), Some(errno), "held {held}: {error}");
        assert!(scene.plane.starts.log.is_empty(), "held {held}: no start");
        assert!(!ran.started, "held {held}");
        assert_eq!(ran.case_log.as_deref(), Some(log.as_path()), "held {held}");
        assert_eq!(scene.calls(), [DESCRIBE], "held {held}");
        drop(standing);
    }
}

/// A link at the case log's name is refused by the open: the run ends with the open's error, the
/// file the link names keeps its bytes, and no start is asked for. The control is the case of the
/// launch, whose regular file at the name is truncated and whose case starts.
#[test]
fn a_link_at_the_case_log_s_name_is_refused_and_starts_no_case() {
    let mut scene = Scene::new("case-log-link", "fis-read-latency");
    let target = scene.scratch.file("elsewhere", b"kept\n");
    fs::create_dir(scene.path("artifacts")).expect("the artifacts directory is made");
    let log = scene.path("artifacts").join("fis-e1.case.log");
    symlink(&target, &log).expect("the link is planted");
    scene.replies(vec![describes(&volume(&[]))]);
    let ran = scene.run();
    let Some(Stopped::Failed(Failure::System(error))) = &ran.stopped else {
        panic!("the open's error is the run's: {:?}", ran.stopped);
    };
    assert_eq!(error.errno(), Some(libc::ELOOP));
    assert_eq!(fs::read_to_string(&target).expect("reads"), "kept\n");
    assert!(scene.plane.starts.log.is_empty(), "no start was asked for");
    assert!(!ran.started);
    assert_eq!(ran.case_log.as_deref(), Some(log.as_path()));
    assert_eq!(scene.calls(), [DESCRIBE]);
}

/// The section an episode opens with names the profile, the episode, the profile's action and
/// attachment, the contract's volumes, the profile's own I/O timeout as the test's and the file's
/// as production's, two different values.
#[test]
fn the_section_opens_with_the_profile_s_and_the_contract_s_members() {
    let mut scene = Scene::new("section-opens", "fis-read-latency");
    let section = scene.with_episode(|episode, _, _| {
        let episode = episode.expect("the episode is built");
        let Value::Object(receipt) = episode.section().receipt() else {
            unreachable!("a receipt is an object");
        };
        receipt.get("fis").expect("the section").clone()
    });
    let member = |path: &[&str]| crate::fis_support::member(&section, path).clone();
    let value = crate::fis_support::value;
    assert_eq!(member(&["profile"]), value(r#""fis-read-latency""#));
    assert_eq!(member(&["episode"]), value(r#""e1""#));
    assert_eq!(member(&["action"]), value(r#""aws:ebs:volume-io-latency""#));
    assert_eq!(member(&["attachment"]), value(r#""single""#));
    assert_eq!(member(&["targets"]), value(r#"["vol-0123456789abcdef0"]"#));
    assert_eq!(
        member(&["timeouts", "test_timeout_io_us"]),
        value("1000000")
    );
    assert_eq!(
        member(&["timeouts", "production_timeout_io_us"]),
        value("30000000")
    );
    assert_eq!(member(&["status"]), value(r#""NOT_STARTED""#));
    assert_eq!(member(&["verdict"]), value(r#""HELD""#));
}

/// A creation that no reply acknowledges within its window ends the run as INCONCLUSIVE with the
/// whole sentence naming the tag and the status FAILED_TO_INJECT; the section's template is null,
/// the episode holds the tag as a creation that may be lost, and no start was requested.
#[test]
fn a_creation_with_no_reply_ends_the_run_holding_its_tag() {
    let mut scene = Scene::new("no-creation", "fis-read-latency");
    let eligible = volume(&[]);
    scene.replies(vec![
        describes(&eligible),
        describes(&eligible),
        create(None, 5.0),
    ]);
    scene.ready_at(T0 + 0.01, 1);
    let ran = scene.run();
    assert_eq!(ran.stopped, None);
    let tag = ran.text("template_token");
    assert_eq!(
        ran.verdict(),
        (
            "INCONCLUSIVE".to_owned(),
            format!("the experiment template was not created; one tagged {tag} may remain")
        )
    );
    assert_eq!(ran.status(), "FAILED_TO_INJECT");
    assert_eq!(ran.get("template_id"), &Value::Null);
    assert_eq!(ran.template_id, None);
    assert_eq!(
        ran.lost_creation.as_ref().map(ToString::to_string),
        Some(tag.clone()),
        "the tag is held for the template's discovery"
    );
    assert_eq!(ran.requested_ns, None, "no start was requested");
    assert_eq!(
        scene.sent("create-experiment-template", "--client-token"),
        [tag]
    );
    assert_eq!(scene.calls(), [DESCRIBE, DESCRIBE, CREATE]);
    assert_eq!(scene.plane.calls.left(), 0);
}

/// A signal that an armed record raises while the creation's request is in flight ends the run with
/// the interruption and the tag held, with no template and no start's reading; one raised while the
/// start's request is in flight leaves the template, the token the start carried and the reading
/// taken before it, with no experiment.
#[test]
fn a_signal_during_the_creation_or_the_start_leaves_what_cleanup_reads() {
    for at_start in [false, true] {
        let mut scene = Scene::new("signal-in-flight", "fis-read-latency");
        let eligible = volume(&[]);
        let mut replies = vec![describes(&eligible), describes(&eligible)];
        if at_start {
            replies.extend([
                create(Some(CREATED), 0.0),
                describes(&eligible),
                start(None, 5.0),
            ]);
        } else {
            replies.push(create(None, 5.0));
        }
        scene.replies(replies);
        scene.ready_at(T0 + 0.01, 1);
        let delivered = crate::fis_support::delivered();
        scene.signals = Some(delivered);
        scene
            .plane
            .clock
            .signal_at(T0 + 1.0, Signal::Terminate, delivered);
        let ran = scene.run();
        assert_eq!(
            ran.stopped,
            Some(Stopped::Failed(Failure::Interrupted(Interrupted(
                Signal::Terminate
            )))),
            "at the start: {at_start}"
        );
        assert_eq!(ran.verdict(), held(), "nothing is recorded beside it");
        let last = scene.plane.calls.log.last().expect("a call was made");
        assert!(
            last.at < crate::fis_support::clock::nanoseconds(T0 + 1.0),
            "the request was in flight when the signal came"
        );
        assert_eq!(
            ran.lost_creation.as_ref().map(ToString::to_string),
            Some(ran.text("template_token"))
        );
        assert_eq!(ran.experiment_id, None);
        if at_start {
            assert_eq!(scene.calls().last().map(String::as_str), Some(START));
            assert_eq!(
                ran.template_id.as_ref().map(ToString::to_string),
                Some("EXT1".to_owned())
            );
            assert_eq!(
                scene.sent("start-experiment", "--client-token"),
                [ran.text("start_token")]
            );
            let reading = ran.requested_ns.expect("the start keeps its reading");
            assert!(
                reading < last.at,
                "the reading precedes the start's request"
            );
        } else {
            assert_eq!(scene.calls().last().map(String::as_str), Some(CREATE));
            assert_eq!(
                scene.sent("create-experiment-template", "--client-token"),
                [ran.text("template_token")]
            );
            assert_eq!(ran.template_id, None);
            assert_eq!(ran.requested_ns, None);
        }
    }
}

/// A custody marker whose directory's sync fails once the marker stands at its name ends the run
/// with the sync's error before the creation: the marker's bytes stand, no tag is held as a
/// creation that may be lost, and no creation or start is sent though the plane holds replies for
/// them. With the sync passing, the same run holds the tag and sends both.
#[test]
fn a_marker_whose_directory_sync_fails_sends_no_creation() {
    for failing in [true, false] {
        let mut scene = Scene::new("marker-sync", "fis-read-latency");
        fs::create_dir(scene.path("custody")).expect("the custody directory is made");
        let eligible = volume(&[]);
        scene.replies(vec![
            describes(&eligible),
            describes(&eligible),
            create(Some(CREATED), 0.0),
            describes(&eligible),
            start(Some(STARTED), 0.0),
        ]);
        scene.ready_at(T0 + 0.01, 1);
        scene.case();
        let files = Steps {
            directory_sync: failing.then(|| scene.path("custody")),
            ..Steps::default()
        };
        let ran = scene.run_over(&files);
        let marker = fs::read_to_string(scene.marker()).expect("the marker stands at its name");
        assert!(
            marker.contains(&ran.text("template_token")),
            "the marker names the tag: {marker}"
        );
        if failing {
            let Some(Stopped::Failed(Failure::System(error))) = &ran.stopped else {
                panic!("the sync's error is the run's: {:?}", ran.stopped);
            };
            assert_eq!(error.errno(), Some(libc::EIO));
            assert_eq!(ran.lost_creation, None, "no creation is held as lost");
            assert_eq!(scene.calls(), [DESCRIBE, DESCRIBE], "nothing was created");
        } else {
            assert_eq!(ran.stopped, None);
            assert_eq!(
                ran.lost_creation.as_ref().map(ToString::to_string),
                Some(ran.text("template_token"))
            );
            assert_eq!(scene.calls(), [DESCRIBE, DESCRIBE, CREATE, DESCRIBE, START]);
        }
    }
}

/// An observer log whose one event holds a null ordinal gives a null frontier: the case starts, and
/// the first readiness read, which compares the new case's ordinal with null, fails the step with
/// the case running and nothing created.
#[test]
fn a_log_whose_one_ordinal_is_null_starts_the_case_and_fails_the_readiness_read() {
    let mut scene = Scene::new("null-ordinal", "fis-read-latency");
    fs::create_dir(scene.path("observer")).expect("the observer directory is made");
    let line = String::from_utf8(scene.event("observed", 1)).expect("UTF-8");
    fs::write(
        scene.log(),
        line.replace(r#""ordinal": 1"#, r#""ordinal": null"#),
    )
    .expect("the earlier event is written");
    scene.plane.starts.appends = Some((scene.log(), scene.event("ready", 2)));
    scene.replies(vec![describes(&volume(&[]))]);
    let ran = scene.run();
    assert_eq!(scene.plane.starts.log.len(), 1, "the case started");
    assert!(ran.started);
    assert!(
        matches!(ran.stopped, Some(Stopped::Failed(_))),
        "the readiness read fails the step: {:?}",
        ran.stopped
    );
    assert_eq!(scene.calls(), [DESCRIBE], "nothing was created or started");
}

/// A `ready` event the lane posts half a millisecond behind the readiness window's deadline, ahead
/// of the wait's next read of the log, is this run's readiness: each turn of the wait reads the log
/// before it reads the clock. One posted a tenth of a second behind the deadline, behind that read,
/// is none, and the run records the stall.
#[test]
fn a_ready_event_posted_behind_the_window_and_ahead_of_the_wait_s_next_read_is_credited() {
    for (behind, credited) in [(0.0005, true), (0.1, false)] {
        let mut scene = Scene::new("late-ready", "fis-read-latency");
        scene.profile_set("ready_seconds", "1");
        let eligible = volume(&[]);
        let mut replies = vec![describes(&eligible)];
        if credited {
            replies.extend([
                describes(&eligible),
                create(Some(CREATED), 0.0),
                describes(&eligible),
                start(Some(STARTED), 0.0),
            ]);
        }
        scene.replies(replies);
        let posted = T0 + 0.001 + 1.0 + behind;
        scene.ready_at(posted, 1);
        let ran = scene.run();
        assert_eq!(ran.stopped, None);
        let contract =
            kestrike_tools::fis_controller::check_operator(&scene.contract).expect("admitted");
        let profile =
            crate::fis_support::member(&scene.profiles, &["profiles", "fis-read-latency"]);
        let bound =
            kestrike_tools::fis_controller::run_bound(profile, &contract, scene.aws_seconds)
                .expect("the bound sums");
        let deadline = ran.run_deadline.expect("the run's deadline is set") - bound + 0.001 + 1.0;
        assert!(
            posted > deadline,
            "the event is posted behind the window's deadline: {posted} against {deadline}"
        );
        let stamp = nanoseconds(posted);
        assert!(
            stamp > nanoseconds(deadline),
            "the event's stamp lies behind the window's deadline"
        );
        if credited {
            let log = fs::read_to_string(scene.log()).expect("the observer log reads");
            assert!(
                log.contains(&format!(r#""monotonic_ns": {stamp}"#)),
                "the credited event is stamped at its post: {log}"
            );
            assert_eq!(ran.verdict(), held());
            assert_eq!(ran.text("experiment_id"), "EXP1");
        } else {
            assert_eq!(
                ran.verdict(),
                (
                    "INCONCLUSIVE".to_owned(),
                    "the case ended or stalled before its readiness".to_owned()
                )
            );
            assert_eq!(scene.calls(), [DESCRIBE]);
        }
    }
}

/// Any string that is not empty counts as a template's identifier: a creation's reply whose `id`
/// holds a NUL is acknowledged and recorded as the template, and the start that would carry it gets
/// no reply within its window. An empty `id` beside it counts as a lost reply, as the case of the
/// unusable identifiers shows.
#[test]
fn a_creation_s_identifier_that_holds_a_nul_is_taken_as_the_template() {
    let mut scene = Scene::new("nul-identifier", "fis-read-latency");
    scene.poll = 5.0;
    let eligible = volume(&[]);
    scene.replies(vec![
        describes(&eligible),
        describes(&eligible),
        create(Some(r#"{"experimentTemplate": {"id": "EXT\u0000"}}"#), 0.0),
        describes(&eligible),
    ]);
    scene.ready_at(T0 + 0.01, 1);
    let ran = scene.run();
    assert_eq!(ran.stopped, None);
    assert_eq!(ran.text("template_id"), "EXT\0");
    assert_eq!(
        scene
            .sent("create-experiment-template", "--client-token")
            .len(),
        1,
        "the reply was acknowledged, so the creation was sent once"
    );
    assert_eq!(
        ran.verdict(),
        (
            "INCONCLUSIVE".to_owned(),
            "the experiment did not start".to_owned()
        )
    );
    assert_eq!(ran.status(), "FAILED_TO_INJECT");
    assert_eq!(scene.plane.calls.left(), 0);
}

/// Under SIGCHLD ignored, or set with `SA_NOCLDWAIT`, the run is refused at its entry: no call is
/// made, no case is started and nothing is recorded. Under the default disposition the same scene
/// makes its first describe and starts its case. Each arm is a window of its own, so the test
/// executable's other cases keep their SIGCHLD.
#[test]
fn a_run_under_an_auto_reaping_sigchld_is_refused_at_its_entry() {
    use crate::fis_support::window::{ignores, nocldwait, passed, role, window};
    let name = "fis_controller::run::a_run_under_an_auto_reaping_sigchld_is_refused_at_its_entry";
    let Some(role) = role() else {
        for (role, option) in [
            ("ignored", "--ignore-signal=CHLD"),
            ("nocldwait", "--default-signal=CHLD"),
            ("default", "--default-signal=CHLD"),
        ] {
            passed(role, &window(name, role, &[option], &[]));
        }
        return;
    };
    if role == "nocldwait" {
        nocldwait();
    }
    assert_eq!(ignores(libc::SIGCHLD), role == "ignored");
    let mut scene = Scene::new("entry-sigchld", "fis-read-latency");
    scene.replies(vec![describes(&volume(&[]))]);
    scene.case();
    let ran = scene.run();
    if role == "default" {
        assert_eq!(
            scene.calls(),
            [DESCRIBE],
            "the control makes its first check"
        );
        assert_eq!(
            scene.plane.starts.log.len(),
            1,
            "the control starts its case"
        );
        return;
    }
    let Some(Stopped::Failed(Failure::Refused(reason))) = &ran.stopped else {
        panic!("{role}: the run is refused: {:?}", ran.stopped);
    };
    assert!(reason.to_string().contains("SIGCHLD"), "{reason}");
    assert!(scene.calls().is_empty(), "{role}: no call");
    assert!(scene.plane.starts.log.is_empty(), "{role}: no start");
    assert_eq!(ran.verdict(), held(), "{role}: nothing is recorded");
}

/// A second run of an episode is refused and changes nothing: behind an acknowledged start and
/// behind a start a signal interrupted, the section, the template, the experiment, the start's
/// reading, the case log and the run's deadline stand as the first run left them, and no call or
/// start follows.
#[test]
fn a_second_run_of_an_episode_is_refused_and_changes_nothing() {
    for interrupted in [false, true] {
        let mut scene = Scene::new("second-run", "fis-read-latency");
        let eligible = volume(&[]);
        scene.replies(vec![
            describes(&eligible),
            describes(&eligible),
            create(Some(CREATED), 0.0),
            describes(&eligible),
            start(
                if interrupted { None } else { Some(STARTED) },
                if interrupted { 5.0 } else { 0.5 },
            ),
        ]);
        scene.ready_at(T0 + 0.01, 1);
        if interrupted {
            let delivered = crate::fis_support::delivered();
            scene.signals = Some(delivered);
            scene
                .plane
                .clock
                .signal_at(T0 + 1.0, Signal::Terminate, delivered);
        }
        let handle = scene.case();
        scene.with_episode(|episode, plane, record| {
            let episode = episode.expect("the episode is built");
            let first = episode.run(plane, &Disk, record);
            if interrupted {
                assert_eq!(
                    first,
                    Err(Stopped::Failed(Failure::Interrupted(Interrupted(
                        Signal::Terminate
                    ))))
                );
                assert_eq!(episode.experiment_id(), None);
            } else {
                assert_eq!(first, Ok(()));
                assert_eq!(episode.experiment_id(), Some(&"EXP1".into()));
            }
            let state = |episode: &kestrike_tools::fis_controller::Episode<'_, _>| {
                (
                    episode.section().receipt(),
                    episode.template_id().cloned(),
                    episode.experiment_id().cloned(),
                    episode.requested_ns(),
                    episode.case_log().map(std::path::Path::to_path_buf),
                    episode.deadlines().run(),
                    episode.case().is_some(),
                    handle.signals(),
                    episode.launch_identity().cloned(),
                    episode.lost_creation().cloned(),
                )
            };
            assert!(episode.case().is_some(), "the first run holds its case");
            assert!(episode.launch_identity().is_some());
            assert!(episode.lost_creation().is_some());
            let before = state(episode);
            let (calls, starts) = (plane.calls.log.len(), plane.starts.log.len());
            assert_eq!(
                episode.run(plane, &Disk, record),
                Err(Stopped::Failed(Failure::Refused(
                    "the episode has run once".into()
                ))),
                "interrupted {interrupted}"
            );
            assert_eq!(state(episode), before, "interrupted {interrupted}");
            assert_eq!(plane.calls.log.len(), calls, "interrupted {interrupted}");
            assert_eq!(plane.starts.log.len(), starts, "interrupted {interrupted}");
        });
    }
    let mut scene = Scene::new("second-run-early", "fis-read-latency");
    scene.replies(vec![describe(None, 0.0), describes(&volume(&[]))]);
    scene.case();
    scene.with_episode(|episode, plane, record| {
        let episode = episode.expect("the episode is built");
        assert_eq!(episode.run(plane, &Disk, record), Ok(()));
        assert!(
            episode.case().is_none(),
            "the first run ended ahead of its launch"
        );
        assert_eq!(
            episode.section().get("verdict"),
            Some(&Value::String("INCONCLUSIVE".into()))
        );
        let before = episode.section().receipt();
        assert_eq!(
            episode.run(plane, &Disk, record),
            Err(Stopped::Failed(Failure::Refused(
                "the episode has run once".into()
            )))
        );
        assert_eq!(episode.section().receipt(), before);
        assert_eq!(plane.calls.log.len(), 1, "the second run makes no call");
        assert_eq!(plane.calls.left(), 1, "the queued describe stays");
        assert!(plane.starts.log.is_empty(), "no case starts");
    });
}

/// A profile name the profiles file declares no profile under is rejected at the construction,
/// with no call and no start.
#[test]
fn an_undeclared_profile_name_is_rejected_at_construction() {
    let mut scene = Scene::new("undeclared", "fis-no-such-profile");
    let refused = scene.refused();
    let Some(Stopped::Rejected(rejected)) = &refused else {
        panic!("the construction is rejected: {refused:?}");
    };
    let sentence = rejected.sentence().to_string();
    assert!(sentence.contains("fis-no-such-profile"), "{sentence}");
    assert!(scene.plane.calls.log.is_empty() && scene.plane.starts.log.is_empty());
}

fn listed_hardware(scene: &mut Scene, path: &[&str], kept: &str) {
    use crate::fis_support::{hardware_manifest, member, member_mut, value};
    let mut hardware = value(&fs::read_to_string(hardware_manifest()).expect("the manifest reads"));
    let members = member_mut(&mut hardware, path);
    let one = member(members, &[kept]).clone();
    *members = Value::Array(vec![one]);
    let listed = kestrike_tools::json::dump(&hardware);
    scene.hardware = Some(scene.scratch.file("hardware.json", listed.as_bytes()));
}

fn lane_refusals(label: &str, key: &str, new: Option<&str>, unlinked: &str) {
    for (directory, name, what) in [
        ("observer", "e1.jsonl", Some("the observer log ")),
        (
            "artifacts",
            "fis-fis-read-latency-e1.json",
            Some("the receipt path "),
        ),
        ("artifacts", "fis-fis-read-latency-e1.json", None),
    ] {
        let mut scene = Scene::new(label, "fis-read-latency");
        crate::fis_support::place(
            &mut scene.profiles,
            &["profiles", "fis-read-latency", "lane", key],
            new,
        );
        let at = scene.path(directory).join(name);
        if what.is_some() {
            let target = scene.scratch.file("elsewhere", b"kept\n");
            fs::create_dir(scene.path(directory)).expect("the directory is made");
            symlink(&target, &at).expect("the link is planted");
        }
        let refused = scene.refused();
        let Some(Stopped::Rejected(rejected)) = &refused else {
            panic!("{what:?}: the construction is rejected: {refused:?}");
        };
        let sentence = rejected.sentence().to_string();
        match what {
            Some(what) => assert_eq!(sentence, format!("{what}{} is a symlink", at.display())),
            None => assert_eq!(sentence, unlinked),
        }
    }
}

#[test]
fn a_lane_with_no_role_is_read_behind_the_links_and_the_close_seconds() {
    lane_refusals(
        "no-role",
        "role",
        None,
        "the hardware manifest names no lane role for {'profile': 'fis-read'}: 'role'",
    );
}

#[test]
fn a_lane_profile_that_is_no_string_is_read_behind_the_links_and_the_close_seconds() {
    lane_refusals(
        "profile-number",
        "profile",
        Some("5"),
        "the hardware manifest names no lane role for {'profile': 5, 'role': 'owner'}: 5",
    );
    let mut scene = Scene::new("profile-listed", "fis-read-latency");
    listed_hardware(&mut scene, &["profiles"], "fis-read");
    crate::fis_support::place(
        &mut scene.profiles,
        &["profiles", "fis-read-latency", "lane", "profile"],
        Some("0"),
    );
    assert_eq!(
        scene.refused(),
        Some(Stopped::Failed(Failure::Unreadable(
            "the profile's lane profile 0 is no string".into()
        ))),
        "the close seconds admit the number, and the construction asks for a string behind them"
    );
    assert!(scene.plane.calls.log.is_empty() && scene.plane.starts.log.is_empty());
}

#[test]
fn a_lane_with_no_profile_is_refused_ahead_of_a_link_at_the_observer_log() {
    for linked in [true, false] {
        let mut scene = Scene::new("no-lane-profile", "fis-read-latency");
        crate::fis_support::place(
            &mut scene.profiles,
            &["profiles", "fis-read-latency", "lane", "profile"],
            None,
        );
        if linked {
            let target = scene.scratch.file("elsewhere", b"kept\n");
            fs::create_dir(scene.path("observer")).expect("the directory is made");
            symlink(&target, scene.log()).expect("the link is planted");
        }
        assert_eq!(
            scene.refused(),
            Some(Stopped::Failed(Failure::Unreadable(
                "the FIS profiles file holds no profile".into()
            ))),
            "linked {linked}"
        );
    }
}

#[test]
fn a_lane_role_that_is_no_string_builds_and_is_refused_at_the_case_s_words() {
    for (lane, refusal) in [
        (
            None,
            Failure::Unreadable("the profile's lane role 0 is no string".into()),
        ),
        (
            Some("/usr/bin/env 'lane"),
            Failure::Refused("No closing quotation".into()),
        ),
    ] {
        let mut scene = Scene::new("role-number", "fis-read-latency");
        listed_hardware(&mut scene, &["profiles", "fis-read", "roles"], "owner");
        crate::fis_support::place(
            &mut scene.profiles,
            &["profiles", "fis-read-latency", "lane", "role"],
            Some("0"),
        );
        if let Some(lane) = lane {
            scene.lane = lane.to_owned();
        }
        assert_eq!(scene.refused(), None, "the construction builds");
        scene.replies(vec![describes(&volume(&[]))]);
        fs::create_dir(scene.path("artifacts")).expect("the directory is made");
        fs::write(scene.mark("started"), "7").expect("a stale mark is written");
        let ran = scene.run_over(&Disk);
        assert_eq!(ran.stopped, Some(Stopped::Failed(refusal)), "{lane:?}");
        assert_eq!(scene.calls(), [DESCRIBE], "the first target check is made");
        assert!(
            crate::fis_support::absent(&scene.mark("started")),
            "the marks are removed ahead of the case's words"
        );
        assert!(scene.plane.starts.log.is_empty(), "no start is asked for");
        assert_eq!(ran.launch_identity, None);
        assert!(crate::fis_support::absent(
            &scene.path("artifacts").join("fis-e1.case.log")
        ));
        assert_eq!(ran.verdict(), held());
    }
}

#[test]
fn a_hardware_manifest_at_another_path_reaches_the_case_s_words() {
    let mut scene = Scene::new("hardware-path", "fis-read-latency");
    let copy = fs::read(crate::fis_support::hardware_manifest()).expect("the manifest reads");
    let path = scene.scratch.file("hardware-copy.json", &copy);
    scene.hardware = Some(path.clone());
    scene.replies(vec![describes(&volume(&[]))]);
    scene.profile_set("ready_seconds", "1");
    let ran = scene.run();
    assert!(
        ran.started,
        "the held case answers the launch: {:?}",
        ran.stopped
    );
    let words = &scene.plane.starts.log[0].words;
    let at = words
        .iter()
        .position(|word| word == "--manifest")
        .expect("the start names the manifest");
    assert_eq!(words[at + 1], path.as_os_str());
}

#[test]
fn a_case_that_ends_or_is_lost_ahead_of_a_resend_keeps_the_sent_start_s_reading() {
    for lost in [false, true] {
        let mut scene = Scene::new("gone-ahead-of-resend", "fis-read-latency");
        let eligible = volume(&[]);
        scene.replies(vec![
            describes(&eligible),
            describes(&eligible),
            create(Some(CREATED), 0.0),
            describes(&eligible),
            start(None, 1.0),
        ]);
        scene.ready_at(T0 + 0.01, 1);
        let handle = scene.case();
        if lost {
            handle.lose_at(T0 + 0.5);
        } else {
            handle.end_at(T0 + 0.5, 1);
        }
        let ran = scene.run();
        assert_eq!(
            scene.calls(),
            [DESCRIBE, DESCRIBE, CREATE, DESCRIBE, START],
            "lost {lost}: one start, and no check for a resend"
        );
        assert!(
            ran.requested_ns.is_some(),
            "lost {lost}: the sent start keeps its reading"
        );
        if lost {
            let Some(Stopped::Failed(Failure::System(error))) = &ran.stopped else {
                panic!("the look's error ends the run: {:?}", ran.stopped);
            };
            assert_eq!(error.errno(), Some(libc::ECHILD));
            assert_eq!(ran.verdict(), held());
        } else {
            assert_eq!(ran.stopped, None);
            assert_eq!(
                ran.verdict(),
                (
                    "INCONCLUSIVE".to_owned(),
                    "the case ended before the experiment started".to_owned()
                )
            );
            assert_eq!(ran.status(), "FAILED_TO_INJECT");
        }
    }
}

/// The case log is made with mode 0644: under a umask of 0, which leaves every bit the open asks
/// for, the new log's permission bits are exactly 0644. The arm is a window of its own, so the test
/// executable's other cases keep their umask.
#[test]
fn a_new_case_log_takes_mode_0644() {
    use std::os::unix::fs::PermissionsExt;

    use crate::fis_support::window::{passed, role, window};
    let name = "fis_controller::run::a_new_case_log_takes_mode_0644";
    if role().is_none() {
        passed("umask", &window(name, "umask", &[], &[]));
        return;
    }
    // SAFETY: `umask` takes and returns a mode and touches no memory; the window runs this one case
    // on one thread.
    unsafe { libc::umask(0) };
    let mut scene = Scene::new("log-mode", "fis-read-latency");
    scene.replies(vec![describes(&volume(&[]))]);
    scene.case();
    let ran = scene.run();
    let log = ran.case_log.expect("the case log is made");
    let mode = fs::metadata(&log)
        .expect("the log stands")
        .permissions()
        .mode();
    assert_eq!(mode & 0o7777, 0o644);
}

/// The error number `fcntl` with `F_GETFD` gives for the descriptor `number`, or none where it reads
/// the descriptor's flags.
fn unread_flags(number: RawFd) -> Option<i32> {
    // SAFETY: `fcntl` with `F_GETFD` takes a descriptor number by value and reads or writes no
    // memory of the process.
    let flags = unsafe { libc::fcntl(number, libc::F_GETFD) };
    (flags < 0).then(|| {
        io::Error::last_os_error()
            .raw_os_error()
            .expect("fcntl fails with an error number")
    })
}

/// `OwnClose` probes the launch log's descriptor and delegates `call`, `clocks`, `start` and
/// `judge` to `Plane`; its `close_log` is the trait's default. `start` records the log's number
/// and what [`unread_flags`] gives for it. The launch makes its first `clocks` call after `start`
/// immediately after closing the log, and that call records what [`unread_flags`] gives then.
struct OwnClose<'p> {
    plane: &'p mut Plane,
    lent: Option<(RawFd, Option<i32>)>,
    behind: Option<Option<i32>>,
}

impl Seam for OwnClose<'_> {
    type Clocks = Clock;
    type Case = Case;

    fn call(
        &mut self,
        record: &mut Record<'_>,
        words: &[OsString],
        limit: Duration,
    ) -> Result<Option<Value>, Interrupted> {
        self.plane.call(record, words, limit)
    }

    fn clocks(&mut self) -> &mut Clock {
        if let (Some((number, _)), None) = (self.lent, self.behind) {
            self.behind = Some(unread_flags(number));
        }
        self.plane.clocks()
    }

    fn start(&mut self, launch: &Launch<'_>) -> io::Result<Case> {
        let number = launch.log.as_raw_fd();
        self.lent = Some((number, unread_flags(number)));
        self.plane.start(launch)
    }

    fn judge(
        &mut self,
        record: &mut Record<'_>,
        judgment: &Judgment<'_>,
    ) -> Result<Judged, Interrupted> {
        self.plane.judge(record, judgment)
    }
}

/// Whether `given` is the open file that had the descriptor `number` when `witness` was duplicated
/// from it: `given` has that number and shares the witness's file offset. Duplicates of one open
/// file share an offset, and each separate open has its own. Both are regular files that this
/// thread alone writes. `lent` restores the witness's offset before returning.
fn lent(number: RawFd, witness: &File, given: &File) -> bool {
    let (mut witness, mut given) = (witness, given);
    if given.as_raw_fd() != number {
        return false;
    }
    let was = witness
        .stream_position()
        .expect("the witness's offset reads");
    let at = given.stream_position().expect("the file's offset reads");
    witness
        .seek(SeekFrom::Start(at + 1))
        .expect("the witness's offset moves");
    let shared = given.stream_position().expect("the file's offset reads") == at + 1;
    witness
        .seek(SeekFrom::Start(was))
        .expect("the witness's offset is set back");
    shared
}

/// `start` saves the log's descriptor number and a duplicate of the log. Before delegating,
/// `close_log` consumes `witness` and appends the result of [`lent`] to `closes` if a witness was
/// present, or `None` otherwise.
struct Paired<'p> {
    plane: &'p mut Plane,
    witness: Option<(RawFd, File)>,
    closes: Vec<Option<bool>>,
}

impl Seam for Paired<'_> {
    type Clocks = Clock;
    type Case = Case;

    fn call(
        &mut self,
        record: &mut Record<'_>,
        words: &[OsString],
        limit: Duration,
    ) -> Result<Option<Value>, Interrupted> {
        self.plane.call(record, words, limit)
    }

    fn clocks(&mut self) -> &mut Clock {
        self.plane.clocks()
    }

    fn start(&mut self, launch: &Launch<'_>) -> io::Result<Case> {
        self.witness = Some((launch.log.as_raw_fd(), launch.log.try_clone()?));
        self.plane.start(launch)
    }

    fn close_log(&mut self, log: File) -> io::Result<()> {
        let known = self
            .witness
            .take()
            .map(|(number, witness)| lent(number, &witness, &log));
        self.closes.push(known);
        self.plane.close_log(log)
    }

    fn judge(
        &mut self,
        record: &mut Record<'_>,
        judgment: &Judgment<'_>,
    ) -> Result<Judged, Interrupted> {
        self.plane.judge(record, judgment)
    }
}

/// `AtMkdir` counts `mkdir` attempts whose final path component equals `name` and, with a store
/// set, stores SIGTERM in it before each such `mkdir`.
struct AtMkdir {
    name: &'static str,
    store: Option<&'static Delivered>,
    made: Cell<usize>,
}

impl Files for AtMkdir {
    fn mkdir(&self, path: &Path) -> io::Result<()> {
        if path.file_name() == Some(OsStr::new(self.name)) {
            self.made.set(self.made.get() + 1);
            if let Some(store) = self.store {
                store.deliver(Signal::Terminate);
            }
        }
        Disk.mkdir(path)
    }
}

/// The run retains the started case. `Real::close_log` also releases the descriptor it receives.
/// Both runtime checks cover successful closes;
/// `the_seam_s_own_close_of_a_log_is_the_crate_s_close_and_the_real_seam_keeps_it` checks the error
/// path by inspecting the source.
///
/// [`lent`] returns `false` for both a duplicate with a different descriptor number and a second
/// file that reuses the original number. The case runs in a window: its one test thread is the
/// only opener of descriptors between a close and the read or reuse of its number.
#[test]
fn the_seam_s_own_close_leaves_the_number_of_the_case_s_log_vacant() {
    use crate::fis_support::window::{passed, role, window};
    let name = crate::case_id(
        module_path!(),
        "the_seam_s_own_close_leaves_the_number_of_the_case_s_log_vacant",
    );
    if role().is_none() {
        passed("close", &window(&name, "close", &[], &[]));
        return;
    }
    let mut scene = Scene::new("log-closed", "fis-read-latency");
    scene.replies(vec![describes(&volume(&[]))]);
    scene.case().end(0);
    let (lent_at_start, behind, held) = scene.with_episode(|episode, plane, record| {
        let episode = episode.expect("the episode is built");
        let mut seam = OwnClose {
            plane,
            lent: None,
            behind: None,
        };
        let _ = episode.run(&mut seam, &Disk, record);
        (seam.lent, seam.behind, episode.case().is_some())
    });
    let (_, at_start) = lent_at_start.expect("the run starts its case");
    assert_eq!(at_start, None, "the log stands open at the start");
    assert_eq!(
        behind,
        Some(Some(libc::EBADF)),
        "the close released the log's number"
    );
    assert!(held, "the run holds the started case");
    assert_eq!(
        scene.plane.starts.closed, 0,
        "the plane's own close took no log"
    );

    let made =
        |name: &str| File::create_new(scene.scratch.path().join(name)).expect("the file is made");
    let mut real = Real::new(&Text::from("aws"));
    let file = made("given");
    let number = file.as_raw_fd();
    assert_eq!(unread_flags(number), None, "the file stands open");
    real.close_log(file).expect("the close succeeds");
    assert_eq!(unread_flags(number), Some(libc::EBADF));

    let first = made("first");
    let number = first.as_raw_fd();
    let witness = first.try_clone().expect("the file is duplicated");
    assert!(lent(number, &witness, &first), "the file lent is known");
    let copy = first.try_clone().expect("the file is duplicated");
    assert!(
        !lent(number, &witness, &copy),
        "a duplicate at another number is not the file lent"
    );
    drop(first);
    let second = made("second");
    assert_eq!(second.as_raw_fd(), number, "another file took the number");
    assert!(
        !lent(number, &witness, &second),
        "another open file at the number is not the file lent"
    );
}

/// When the start succeeds, the run returns the close's result with the case held. A start that
/// fails returns the close's error if the close failed and its own error otherwise. A start
/// interrupted by a stored signal returns the interruption for either close result; the signal
/// bypasses the seam's start and leaves `episode.case()` as `None`. `AtMkdir` stores the signal at
/// the `mkdir` of the artifacts directory, after the launch's final record read before its start.
///
/// `Paired` reports `Some(true)` where the seam's start ran and `None` in the interrupted rows.
#[test]
fn the_launch_closes_the_log_it_lent_once_whatever_its_start_gave() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Start {
        Succeeds,
        Fails,
        Unasked,
    }
    for (start, fails) in [
        (Start::Succeeds, None),
        (Start::Succeeds, Some(libc::EIO)),
        (Start::Fails, None),
        (Start::Fails, Some(libc::EIO)),
        (Start::Unasked, None),
        (Start::Unasked, Some(libc::EIO)),
    ] {
        let row = format!("{start:?}, close {fails:?}");
        let mut scene = Scene::new("launch-close", "fis-read-latency");
        scene.replies(vec![describes(&volume(&[]))]);
        scene.plane.starts.close_fails = fails;
        if start != Start::Fails {
            scene.case().end(0);
        }
        let store = crate::fis_support::delivered();
        scene.signals = Some(store);
        let files = AtMkdir {
            name: "artifacts",
            store: (start == Start::Unasked).then_some(store),
            made: Cell::new(0),
        };
        let (stopped, held, deadline, closes) = scene.with_episode(|episode, plane, record| {
            let episode = episode.expect("the episode is built");
            let mut seam = Paired {
                plane,
                witness: None,
                closes: Vec::new(),
            };
            let stopped = episode.run(&mut seam, &files, record).err();
            let held = episode.case().is_some();
            (stopped, held, episode.deadlines().run(), seam.closes)
        });
        assert_eq!(files.made.get(), 1, "{row}: the launch makes the directory");
        assert_eq!(
            scene.plane.starts.closed, 1,
            "{row}: one log reaches the plane's close"
        );
        let asked = scene.plane.starts.log.len();
        let errno = match &stopped {
            Some(Stopped::Failed(Failure::System(error))) => error.errno(),
            _ => None,
        };
        match start {
            Start::Unasked => {
                let interrupted = Failure::Interrupted(Interrupted(Signal::Terminate));
                assert_eq!(stopped, Some(Stopped::Failed(interrupted)), "{row}");
                assert_eq!(asked, 0, "{row}: the seam's start is bypassed");
                assert_eq!(closes, [None], "{row}: the close has no start before it");
                assert_eq!(scene.plane.starts.left(), 1, "{row}: the case stays held");
                assert!(!held && deadline.is_none(), "{row}");
            }
            Start::Fails => {
                assert_eq!(errno, fails.or(Some(libc::ENOENT)), "{row}: {stopped:?}");
                assert_eq!(asked, 1, "{row}: one start is asked");
                assert_eq!(closes, [Some(true)], "{row}: the close takes the log lent");
                assert!(!held && deadline.is_none(), "{row}");
            }
            Start::Succeeds => {
                assert_eq!(asked, 1, "{row}: one start is asked");
                assert_eq!(closes, [Some(true)], "{row}: the close takes the log lent");
                assert!(held, "{row}: the episode holds the started case");
                match fails {
                    Some(_) => {
                        assert_eq!(errno, fails, "{row}: {stopped:?}");
                        assert!(deadline.is_none(), "{row}");
                    }
                    None => {
                        assert_eq!(stopped, None, "{row}");
                        assert!(deadline.is_some(), "{row}: the run's deadline is set");
                    }
                }
            }
        }
    }
}

/// A signal the run's last clock reading delivers, just ahead of a failure the run would record,
/// ends the run with the interruption and records nothing: at a creation no reply acknowledges, at
/// a start no reply acknowledges, and at a case that stalls before its readiness. Each control is
/// the same scene with no signal, which records the failure; the signalled twin sets the signal for
/// the time the control's run ended at, which its last reading reaches.
#[test]
fn a_signal_behind_the_last_reading_ahead_of_a_recorded_failure_records_nothing() {
    fn creation(scene: &mut Scene) {
        let eligible = volume(&[]);
        scene.replies(vec![
            describes(&eligible),
            describes(&eligible),
            create(None, 5.0),
        ]);
        scene.ready_at(T0 + 0.01, 1);
    }
    fn start_lost(scene: &mut Scene) {
        let eligible = volume(&[]);
        scene.replies(vec![
            describes(&eligible),
            describes(&eligible),
            create(Some(CREATED), 0.0),
            describes(&eligible),
            start(None, 5.0),
        ]);
        scene.ready_at(T0 + 0.01, 1);
    }
    fn stall(scene: &mut Scene) {
        scene.profile_set("ready_seconds", "1");
        scene.replies(vec![describes(&volume(&[]))]);
    }
    type Arrange = fn(&mut Scene);
    let scenes: [(&str, Arrange, &str); 3] = [
        (
            "creation",
            creation,
            "the experiment template was not created",
        ),
        ("start", start_lost, "the experiment did not start"),
        (
            "stall",
            stall,
            "the case ended or stalled before its readiness",
        ),
    ];
    for (label, arrange, reason) in scenes {
        let mut control = Scene::new("signal-at-fail", "fis-read-latency");
        arrange(&mut control);
        let ran = control.run();
        assert_eq!(ran.stopped, None, "{label}");
        assert!(
            ran.verdict().1.starts_with(reason),
            "{label}: {:?}",
            ran.verdict()
        );
        let ended = control.plane.clock.now();
        let mut scene = Scene::new("signal-at-fail", "fis-read-latency");
        arrange(&mut scene);
        let delivered = crate::fis_support::delivered();
        scene.signals = Some(delivered);
        scene
            .plane
            .clock
            .signal_at(ended as f64 / 1e9, Signal::Terminate, delivered);
        let ran = scene.run();
        assert_eq!(
            ran.stopped,
            Some(Stopped::Failed(Failure::Interrupted(Interrupted(
                Signal::Terminate
            )))),
            "{label}"
        );
        assert_eq!(ran.verdict(), held(), "{label}: nothing is recorded");
        assert_eq!(ran.status(), "NOT_STARTED", "{label}: the status stands");
        assert_eq!(
            scene.plane.clock.now(),
            ended,
            "{label}: the twin ran to the control's end"
        );
    }
}

/// A start whose words no argument can carry, a template whose identifier holds a lone surrogate,
/// reads the signal record before any further clock reading: a signal the start's reading delivers
/// ends the run at the first request with the interruption, nothing recorded and the clock where the
/// start's window was read. The control with no signal records that the experiment did not start.
#[test]
fn a_start_no_argument_can_carry_reads_the_record_ahead_of_the_clock() {
    for signalled in [false, true] {
        let mut scene = Scene::new("surrogate-start", "fis-read-latency");
        scene.poll = 5.0;
        let eligible = volume(&[]);
        scene.replies(vec![
            describes(&eligible),
            describes(&eligible),
            create(Some(r#"{"experimentTemplate": {"id": "EXT\ud800"}}"#), 0.0),
            describes(&eligible),
        ]);
        scene.ready_at(T0 + 0.01, 1);
        let step = 1_000_000;
        let mut reading = None;
        if signalled {
            let mut control = Scene::new("surrogate-start", "fis-read-latency");
            control.poll = 5.0;
            control.replies(vec![
                describes(&eligible),
                describes(&eligible),
                create(Some(r#"{"experimentTemplate": {"id": "EXT\ud800"}}"#), 0.0),
                describes(&eligible),
            ]);
            control.ready_at(T0 + 0.01, 1);
            let at = control
                .run()
                .requested_ns
                .expect("the start's reading is taken");
            let delivered = crate::fis_support::delivered();
            scene.signals = Some(delivered);
            scene
                .plane
                .clock
                .signal_at((at + step) as f64 / 1e9, Signal::Terminate, delivered);
            reading = Some(at);
        }
        let ran = scene.run();
        assert!(
            !scene.calls().iter().any(|call| call == START),
            "no start can be sent"
        );
        let Some(at) = reading else {
            assert_eq!(ran.stopped, None);
            assert_eq!(ran.verdict().1, "the experiment did not start");
            continue;
        };
        assert_eq!(
            ran.stopped,
            Some(Stopped::Failed(Failure::Interrupted(Interrupted(
                Signal::Terminate
            ))))
        );
        assert_eq!(ran.verdict(), held(), "nothing is recorded");
        assert_eq!(ran.requested_ns, Some(at));
        assert_eq!(
            scene.plane.clock.now(),
            at + 2 * step,
            "the window's reading is the last: the request reads the record first"
        );
    }
}

/// A look at the case that fails, as one at a case the kernel reaped does, ends the run with the
/// look's error: in the readiness wait, with nothing created; and before the start's first request,
/// with no start sent and the start's reading cleared. The control of the second is the same scene
/// with the case never lost, which starts the experiment.
#[test]
fn a_failed_look_at_the_case_ends_the_run_with_its_error() {
    let echild = |ran: &crate::fis_support::episode::Ran| {
        let Some(Stopped::Failed(Failure::System(error))) = &ran.stopped else {
            panic!("the look's error ends the run: {:?}", ran.stopped);
        };
        assert_eq!(error.errno(), Some(libc::ECHILD));
    };
    let mut scene = Scene::new("lost-waiting", "fis-read-latency");
    scene.replies(vec![describes(&volume(&[]))]);
    scene.case().lose_at(T0 + 0.2);
    let ran = scene.run();
    echild(&ran);
    assert_eq!(scene.calls(), [DESCRIBE], "nothing follows the wait");
    assert_eq!(ran.verdict(), held());
    let arrange = |scene: &mut Scene| {
        let eligible = volume(&[]);
        scene.replies(vec![
            describes(&eligible),
            describes(&eligible),
            create(Some(CREATED), 0.0),
            describes(&eligible),
            start(Some(STARTED), 0.0),
        ]);
        scene.ready_at(T0 + 0.01, 1);
    };
    let mut control = Scene::new("lost-starting", "fis-read-latency");
    arrange(&mut control);
    let ran = control.run();
    assert_eq!(ran.text("experiment_id"), "EXP1");
    let reading = ran.requested_ns.expect("the control takes its reading");
    let mut scene = Scene::new("lost-starting", "fis-read-latency");
    arrange(&mut scene);
    scene.case().lose_at(reading as f64 / 1e9);
    let ran = scene.run();
    echild(&ran);
    assert!(
        !scene.calls().iter().any(|call| call == START),
        "no start is sent"
    );
    assert_eq!(ran.requested_ns, None, "the start's reading is cleared");
    assert_eq!(ran.verdict(), held());
}
