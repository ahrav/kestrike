//! The cases of one episode's run under a single-attachment profile, from its first target check to
//! the start's acknowledgement, on the plane of [`crate::fis_support::episode`]. Each asserts what the
//! run recorded and the call log to the run's end.

use std::fs;
use std::os::unix::fs::symlink;

use kestrike_tools::fis_controller::Stopped;
use kestrike_tools::json::Value;

use crate::fis_support::clock::Post;
use crate::fis_support::episode::{
    CREATED, STARTED, Scene, T0, create, describe, describes, start, volume,
};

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
        limits[5] < 2.0,
        "the resend's check is cut at the 2 s start window: {limits:?}"
    );
    assert!(ran.requested_ns.is_some(), "a start was requested");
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

#[test]
fn a_lost_start_response_is_retried_with_one_client_token() {
    let mut scene = Scene::new("lost-start", "fis-read-latency");
    lost_start(&mut scene);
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
        scene.plane.calls.left(),
        0,
        "every scripted reply was taken"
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
    let mut scene = Scene::new("mark-link", "fis-read-latency");
    let target = scene.scratch.file("elsewhere", b"kept\n");
    fs::create_dir(scene.path("artifacts")).expect("the artifacts directory is made");
    symlink(&target, scene.mark("started")).expect("the link is planted");
    scene.replies(vec![describes(&volume(&[]))]);
    let ran = scene.run();
    let Some(Stopped::Rejected(rejected)) = &ran.stopped else {
        panic!("the run is rejected: {:?}", ran.stopped);
    };
    assert_eq!(
        rejected.sentence().to_str(),
        Some(format!("the mark {} is a symlink", scene.mark("started").display()).as_str())
    );
    assert_eq!(fs::read_to_string(&target).expect("reads"), "kept\n");
    assert!(
        fs::symlink_metadata(scene.mark("started"))
            .expect("the link stands")
            .file_type()
            .is_symlink(),
        "the link was not removed"
    );
    assert_eq!(scene.calls(), [DESCRIBE], "nothing was created");
    assert!(scene.plane.starts.log.is_empty(), "no case started");
    assert!(!ran.started);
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
    let ran = scene.run();
    assert_eq!(ran.stopped, None);
    assert_eq!(scene.plane.starts.log.len(), 1, "the case started");
    for suffix in ["started", "ended", "abandoned"] {
        assert!(
            fs::symlink_metadata(scene.mark(suffix)).is_err(),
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
    assert!(
        !scene.calls().iter().any(|call| call == START),
        "no fault for a dead case"
    );
    assert_eq!(ran.requested_ns, None, "no start was requested");
    assert!(
        !ran.section
            .iter()
            .any(|(key, _)| *key == "start_unconfirmed")
    );
    assert!(
        !ran.section
            .iter()
            .any(|(key, _)| *key == "fault_end_unconfirmed")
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

/// The mappings lose their volume, or the file goes, during the check before the case; the check
/// after readiness refuses the target as INVALID and nothing is created.
#[test]
fn a_mapping_that_goes_missing_after_the_spawn_is_invalid_and_still_leaves_a_receipt() {
    for (post, reason) in [
        (Post::Replace(Vec::new()), "the mappings record no volume"),
        (Post::Remove, "the mappings file cannot be read"),
    ] {
        let mut scene = Scene::new("mapping-gone", "fis-read-latency");
        let eligible = volume(&[]);
        scene.replies(vec![describe(
            Some(crate::fis_support::episode::described(&[eligible])),
            1.0,
        )]);
        scene
            .plane
            .clock
            .post_at(T0 + 0.5, scene.path("mappings"), post);
        scene.ready_at(T0 + 1.5, 1);
        let ran = scene.run();
        assert_eq!(ran.stopped, None);
        let (verdict, first) = ran.verdict();
        assert_eq!(verdict, "INVALID");
        assert!(first.contains(reason), "{first}");
        assert_eq!(scene.calls(), [DESCRIBE], "nothing was injected");
        assert!(ran.started, "the case had started");
    }
}

/// The case starts with the lane's words, the five variables, the reservation and its output in
/// `fis-<episode>.case.log`, truncated at the start; the launch identity names the lane profile and
/// role, the episode, the checkout's revision and the mappings file's facts; the run's deadline is
/// set once the case stands.
#[test]
fn the_case_starts_with_the_lane_s_words_variables_log_and_reservation() {
    let mut scene = Scene::new("launch", "fis-read-latency");
    fs::create_dir(scene.path("artifacts")).expect("the artifacts directory is made");
    fs::create_dir(scene.path("custody")).expect("the custody directory is made");
    let log = scene.path("artifacts").join("fis-e1.case.log");
    fs::write(&log, "an earlier run's output\n").expect("the earlier log is written");
    scene.reservation = Some(
        kestrike_tools::hardware_host::reserve_host(&scene.path("custody"))
            .expect("the reservation opens")
            .expect("the host is free"),
    );
    lost_start(&mut scene);
    let handle = scene.case();
    let ran = scene.run();
    assert_eq!(ran.stopped, None);
    assert_eq!(
        scene.plane.starts.log,
        [scene.launch()],
        "one start, of the script's launch"
    );
    assert!(
        scene.plane.starts.log[0].reserved,
        "the case holds the reservation"
    );
    assert_eq!(ran.case_log.as_deref(), Some(log.as_path()));
    handle
        .output(b"the case writes\n")
        .expect("the case writes to its log");
    assert_eq!(
        fs::read_to_string(&log).expect("reads"),
        "the case writes\n"
    );
    let revision = std::process::Command::new("/usr/bin/git")
        .arg("-C")
        .arg(crate::fis_support::tree().join("scripts"))
        .args(["rev-parse", "HEAD"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .expect("git runs");
    let revision = String::from_utf8(revision.stdout).expect("UTF-8");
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
    identity.insert("revision", Value::String(revision.trim().into()));
    identity.insert("mappings", Value::Object(facts));
    assert_eq!(ran.launch_identity, Some(Value::Object(identity)));
    assert!(ran.run_deadline.is_some_and(|deadline| deadline > T0));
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

/// The frontier is the log's highest ordinal before the case starts, so a `ready` event an earlier
/// run of the episode left is no readiness of this run: the readiness window passes and the run
/// stalls, while the same log with a `ready` event the new case appends past the frontier goes on.
#[test]
fn a_ready_event_an_earlier_run_left_is_no_readiness_for_this_run() {
    for fresh in [false, true] {
        let mut scene = Scene::new("frontier", "fis-read-latency");
        scene.profile_set("ready_seconds", "1");
        fs::create_dir(scene.path("observer")).expect("the observer directory is made");
        fs::write(
            scene.log(),
            concat!(
                r#"{"case": "case", "episode": "e1", "kind": "ready", "ordinal": 1, "#,
                r#""profile": "fis-read", "role": "owner"}"#,
                "\n"
            ),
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
            scene.ready_at(T0 + 0.01, 2);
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
