//! The cases of one episode's run under a `multi-attach-one` profile, where the readiness wait checks
//! the targets at each poll until one check fails or is cut, on the plane of
//! [`crate::fis_support::episode`]. Each asserts what the run recorded and the call log to the run's
//! end. The lane posts its readiness while the wait's describe is in flight, as a lane that readies
//! during the controller's poll does.

use kestrike_tools::fis_controller::{Failure, Stopped};
use kestrike_tools::host_stop::{Interrupted, Signal};
use kestrike_tools::json::Value;

use crate::fis_support::calls::Reply;
use crate::fis_support::clock::nanoseconds;
use crate::fis_support::episode::{
    CREATED, STARTED, Scene, T0, create, describe, described, describes, multi_attach, start,
    volume,
};
use crate::fis_support::owner::one_owner_case;
use crate::fis_support::takeover::takeover_free;

const DESCRIBE: &str = "ec2 describe-volumes";
const CREATE: &str = "fis create-experiment-template";
const START: &str = "fis start-experiment";

/// Where a case plants the answer that changes the target: at the check before the case, at the
/// readiness wait's `n`th describe, at the check after readiness, after the creation, or before the
/// start's resend; none plants nothing and runs to the start's acknowledgement.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Point {
    Before,
    Waiting(usize),
    Ready,
    Created,
    Started,
    None,
}

/// A creation or a start sent again after a lost reply or a reply with no usable ID.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Resend {
    Not,
    CreateLost,
    CreateBadId,
    StartLost,
    StartBadId,
}

const BAD_TEMPLATE: &str = r#"{"experimentTemplate": {"id": 7}}"#;
const BAD_EXPERIMENT: &str = r#"{"experiment": {"id": 7}}"#;

/// The replies of a run that plants `answer`, taking `takes`, at `point`, every other check
/// eligible, with `resend` before the planted check; the lane readies during the wait's last
/// describe. A refusal ends the replies at the planted check.
fn script(scene: &mut Scene, point: Point, answer: Option<Value>, takes: f64, resend: Resend) {
    scene.aws_seconds = CALL_SECONDS;
    let eligible = multi_attach(&[]);
    let ok = || describes(&multi_attach(&[]));
    let planted = describe(answer, takes);
    if point == Point::Before {
        scene.replies(vec![planted]);
        return;
    }
    let mut replies = vec![ok()];
    match point {
        Point::Waiting(n) => {
            replies.extend((1..n).map(|_| ok()));
            replies.push(planted);
            scene.ready_at(T0 + 0.02 + 0.055 * (n - 1) as f64, 1);
            scene.replies(replies);
            return;
        }
        _ => {
            replies.push(describe(Some(described(&[eligible])), 0.05));
            scene.ready_at(T0 + 0.02, 1);
        }
    }
    let mut planted = Some(planted);
    let mut at = |here: Point, replies: &mut Vec<Reply>| {
        if point == here {
            replies.push(planted.take().expect("one planted answer"));
            true
        } else {
            replies.push(ok());
            false
        }
    };
    if at(Point::Ready, &mut replies) {
        scene.replies(replies);
        return;
    }
    match resend {
        Resend::CreateLost => replies.push(create(None, 0.0)),
        Resend::CreateBadId => replies.push(create(Some(BAD_TEMPLATE), 0.0)),
        _ => {}
    }
    replies.push(create(Some(CREATED), 0.0));
    if at(Point::Created, &mut replies) {
        scene.replies(replies);
        return;
    }
    match resend {
        Resend::StartLost => replies.push(start(None, 0.0)),
        Resend::StartBadId => replies.push(start(Some(BAD_EXPERIMENT), 0.0)),
        _ => {}
    }
    if matches!(resend, Resend::StartLost | Resend::StartBadId) && at(Point::Started, &mut replies)
    {
        scene.replies(replies);
        return;
    }
    replies.push(start(Some(STARTED), 0.0));
    scene.replies(replies);
}

/// The calls' own limit under [`script`], past every window of the run, so a describe's limit says
/// whether a window cut it.
const CALL_SECONDS: f64 = 1000.0;

/// What every case of the module asserts at the run's end: every scripted reply was taken, the one
/// case started under the owner role, the calls only describe the volume and drive FIS, each
/// creation carries the section's one tag and each start its one token, the check before the case
/// ran under the call's own limit and the wait's first describe under the readiness window.
fn common(scene: &Scene, ran: &crate::fis_support::episode::Ran) {
    let limits = describe_limits(scene);
    assert_eq!(
        limits[0], CALL_SECONDS,
        "the check before the case has no window"
    );
    assert!(
        limits.get(1).is_none_or(|limit| *limit < 300.0),
        "the second describe is the readiness wait's, cut at its window: {limits:?}"
    );
    assert_eq!(
        scene.plane.calls.left(),
        0,
        "every scripted reply was taken: {:?}",
        scene.calls()
    );
    let launches = scene.launches();
    assert!(
        one_owner_case(launches.iter().map(String::as_str), "fis-read"),
        "{launches:?}"
    );
    let calls = scene.calls();
    assert!(takeover_free(calls.iter().map(String::as_str)), "{calls:?}");
    for (verb, flag, key) in [
        (
            "create-experiment-template",
            "--client-token",
            "template_token",
        ),
        ("start-experiment", "--client-token", "start_token"),
    ] {
        let sent = scene.sent(verb, flag);
        assert!(
            sent.iter().all(|one| *one == ran.text(key)),
            "{verb}: {sent:?}"
        );
    }
}

/// Whether every describe behind the first was cut at the readiness window: the refusal came inside
/// the wait.
fn refused_in_the_wait(scene: &Scene) -> bool {
    describe_limits(scene)[1..]
        .iter()
        .all(|limit| *limit < 300.0)
}

fn count(calls: &[String], verb: &str) -> usize {
    calls.iter().filter(|call| *call == verb).count()
}

/// Each Multi-Attach profile runs to its start's acknowledgement on a Multi-Attach volume whose one
/// settled attachment is the declared instance: the wait's describe, the one after readiness and the
/// one after the creation are each made once, the creation carries the whole template, and the one
/// case ran in the owner role.
#[test]
fn a_multi_attach_profile_holds_on_a_multi_attach_volume_with_its_one_declared_attachment() {
    let cases = [
        (
            "fis-read-latency-multi-attach",
            "1",
            "aws:ebs:volume-io-latency",
            "fis-read",
            r#"{"readIOPercentage": "100", "readIOLatencyMilliseconds": "2000", "writeIOPercentage": "0.1", "writeIOLatencyMilliseconds": "1", "duration": "PT1S"}"#,
        ),
        (
            "fis-write-latency-multi-attach",
            "1",
            "aws:ebs:volume-io-latency",
            "fis-write",
            r#"{"readIOPercentage": "0.1", "readIOLatencyMilliseconds": "1", "writeIOPercentage": "100", "writeIOLatencyMilliseconds": "2000", "duration": "PT1S"}"#,
        ),
        (
            "fis-family-stop-multi-attach",
            "10",
            "aws:ebs:pause-volume-io",
            "fis-stop",
            r#"{"duration": "PT10S"}"#,
        ),
    ];
    for (profile, duration, action, lane, parameters) in cases {
        let mut scene = Scene::new("multi-holds", profile);
        scene.profile_set("duration_seconds", duration);
        script(&mut scene, Point::None, None, 0.0, Resend::Not);
        let ran = scene.run();
        assert_eq!(ran.stopped, None, "{profile}");
        assert_eq!(
            ran.verdict(),
            ("HELD".to_owned(), String::new()),
            "{profile}"
        );
        assert_eq!(ran.text("attachment"), "multi-attach-one");
        assert_eq!(ran.text("experiment_id"), "EXP1");
        assert_eq!(
            scene.calls(),
            [DESCRIBE, DESCRIBE, DESCRIBE, CREATE, DESCRIBE, START],
            "{profile}"
        );
        assert_eq!(scene.plane.calls.left(), 0);
        let launches = scene.launches();
        assert!(
            one_owner_case(launches.iter().map(String::as_str), lane),
            "{launches:?}"
        );
        let calls = scene.calls();
        assert!(takeover_free(calls.iter().map(String::as_str)), "{calls:?}");
        let document = &scene.sent("create-experiment-template", "--cli-input-json")[0];
        let tag = ran.text("template_token");
        assert!(
            tag.len() == 41
                && tag.starts_with("template-")
                && tag[9..]
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()),
            "{tag}"
        );
        let expected = crate::fis_support::value(&format!(
            r#"{{"description": "{profile} e1", "roleArn": "arn:aws:iam::1:role/fis",
                "targets": {{"Volumes": {{"resourceType": "aws:ec2:ebs-volume",
                    "resourceArns": ["arn:aws:ec2:us-east-1:111122223333:volume/vol-0123456789abcdef0"],
                    "selectionMode": "ALL"}}}},
                "actions": {{"fault": {{"actionId": "{action}", "parameters": {parameters},
                    "targets": {{"Volumes": "Volumes"}}}}}},
                "stopConditions": [{{"source": "none"}}], "tags": {{"episode": "e1", "request": "{tag}"}}}}"#
        ));
        assert_eq!(crate::fis_support::value(document), expected, "{profile}");
    }
}

/// A second attachment that appears at one recheck alone, during the readiness wait at its first or
/// second describe, once the case is ready, once the template is created after a creation sent once
/// or twice, or before a start's resend, invalidates the episode: nothing more is created or started.
#[test]
fn a_second_attachment_at_any_recheck_invalidates_the_multi_attach_episode() {
    let second = multi_attach(&[(
        "Attachments",
        r#"[{"InstanceId": "i-1", "State": "attached"}, {"InstanceId": "i-2", "State": "attached"}]"#,
    )]);
    for (point, resend) in [
        (Point::Waiting(1), Resend::Not),
        (Point::Waiting(2), Resend::Not),
        (Point::Ready, Resend::Not),
        (Point::Created, Resend::Not),
        (Point::Created, Resend::CreateLost),
        (Point::Created, Resend::CreateBadId),
        (Point::Started, Resend::StartLost),
        (Point::Started, Resend::StartBadId),
    ] {
        let mut scene = Scene::new("second-attachment", "fis-read-latency-multi-attach");
        script(
            &mut scene,
            point,
            Some(described(std::slice::from_ref(&second))),
            0.05,
            resend,
        );
        let ran = scene.run();
        assert_eq!(ran.stopped, None);
        let (verdict, reason) = ran.verdict();
        assert_eq!(verdict, "INVALID", "{point:?} {resend:?}");
        assert!(
            reason.contains("2 attachments under a Multi-Attach profile"),
            "{reason}"
        );
        assert!(ran.started, "the case had started");
        common(&scene, &ran);
        let calls = scene.calls();
        assert_eq!(
            refused_in_the_wait(&scene),
            matches!(point, Point::Waiting(_)),
            "{point:?}"
        );
        let creations = match resend {
            Resend::CreateLost | Resend::CreateBadId => 2,
            _ => 1,
        };
        let created = matches!(point, Point::Created | Point::Started);
        assert_eq!(
            count(&calls, CREATE),
            if created { creations } else { 0 },
            "{point:?}"
        );
        assert_eq!(
            count(&calls, START),
            usize::from(point == Point::Started),
            "{point:?}"
        );
        assert_eq!(
            calls.last().map(String::as_str),
            Some(DESCRIBE),
            "the refusal ends the calls"
        );
        assert_eq!(ran.status(), "NOT_STARTED");
        assert_eq!(ran.requested_ns.is_some(), point == Point::Started);
    }
}

/// The passing sibling of the rechecks before a resent start: the first start's reply is lost, the
/// resend's check describes the same eligible volume once, and the start goes out again under its
/// one token.
#[test]
fn a_lost_multi_attach_start_is_sent_again_after_a_recheck_that_finds_the_target_unchanged() {
    let mut scene = Scene::new("multi-resend", "fis-read-latency-multi-attach");
    script(&mut scene, Point::None, None, 0.0, Resend::StartLost);
    let ran = scene.run();
    assert_eq!(ran.verdict(), ("HELD".to_owned(), String::new()));
    assert_eq!(
        scene.calls(),
        [
            DESCRIBE, DESCRIBE, DESCRIBE, CREATE, DESCRIBE, START, DESCRIBE, START
        ]
    );
    let tokens = scene.sent("start-experiment", "--client-token");
    assert_eq!(
        (tokens.len(), tokens[0] == tokens[1]),
        (2, true),
        "one start token, sent twice"
    );
    assert_eq!(ran.text("experiment_id"), "EXP1");
    common(&scene, &ran);
}

/// Each recheck reads the whole attachment set, so every change of the target a recheck observes, at
/// the readiness wait, once the case is ready, once the template is created or before a lost start's
/// resend, invalidates the episode with the change's reason, and nothing more is started.
#[test]
fn a_target_that_changes_at_any_recheck_invalidates_the_multi_attach_episode() {
    let changes = [
        (
            multi_attach(&[(
                "Attachments",
                r#"[{"InstanceId": "i-9", "State": "attached"}]"#,
            )]),
            "not the declared set",
        ),
        (
            multi_attach(&[("Attachments", "[]")]),
            "0 attachments under a Multi-Attach profile",
        ),
        (
            multi_attach(&[(
                "Attachments",
                r#"[{"InstanceId": "i-1", "State": "detaching"}]"#,
            )]),
            "'detaching', not attached",
        ),
        (
            multi_attach(&[(
                "Attachments",
                r#"[{"InstanceId": "i-1", "State": "attached"}, {"InstanceId": "i-2", "State": "attaching"}]"#,
            )]),
            "'attaching', not attached",
        ),
        (
            volume(&[("VolumeType", r#""io2""#), ("MultiAttachEnabled", "false")]),
            "Multi-Attach disabled",
        ),
    ];
    for point in [
        Point::Waiting(1),
        Point::Ready,
        Point::Created,
        Point::Started,
    ] {
        for (changed, reason) in &changes {
            let resend = if point == Point::Started {
                Resend::StartLost
            } else {
                Resend::Not
            };
            let mut scene = Scene::new("changed-recheck", "fis-read-latency-multi-attach");
            script(
                &mut scene,
                point,
                Some(described(std::slice::from_ref(changed))),
                0.05,
                resend,
            );
            let ran = scene.run();
            let (verdict, first) = ran.verdict();
            assert_eq!(verdict, "INVALID", "{point:?} {reason}");
            assert!(first.contains(reason), "{point:?}: {first}");
            common(&scene, &ran);
            assert_eq!(refused_in_the_wait(&scene), point == Point::Waiting(1));
            let calls = scene.calls();
            assert_eq!(
                count(&calls, START),
                usize::from(point == Point::Started),
                "no start after the refusal"
            );
            assert_eq!(
                count(&calls, CREATE),
                usize::from(matches!(point, Point::Created | Point::Started))
            );
        }
    }
}

/// The readiness wait's describe leaves the targets unread when it fails, or when the readiness
/// deadline cuts it short of the call's own limit, with the case's readiness posted while the
/// describe was open; either is INCONCLUSIVE and nothing is created or started.
#[test]
fn a_readiness_describe_that_fails_or_is_cut_refuses_the_multi_attach_episode() {
    for (answer, takes, reason) in [
        (None, 0.05, "could not be described"),
        (
            Some(described(&[multi_attach(&[])])),
            20.0,
            "not described before the readiness deadline",
        ),
    ] {
        let mut scene = Scene::new("ready-describe", "fis-read-latency-multi-attach");
        scene.profile_set("ready_seconds", "3");
        script(&mut scene, Point::Waiting(1), answer, takes, Resend::Not);
        let ran = scene.run();
        let (verdict, first) = ran.verdict();
        assert_eq!(verdict, "INCONCLUSIVE");
        assert!(first.contains(reason), "{first}");
        assert_eq!(
            scene.calls(),
            [DESCRIBE, DESCRIBE],
            "nothing was created or started"
        );
        let waiting = scene.plane.calls.log[1].limit.as_secs_f64();
        assert!(
            waiting < 3.0,
            "the wait's describe is cut at the readiness deadline: {waiting}"
        );
        common(&scene, &ran);
    }
}

/// A describe reply of another shape at the readiness wait's poll is unreadable, and one the call
/// read as no JSON value is no reply: the episode is INCONCLUSIVE and nothing is created or started.
#[test]
fn a_malformed_readiness_describe_is_recorded_and_the_receipt_written() {
    for (answer, reason) in [
        (Some(Value::Array(Vec::new())), "unreadable shape"),
        (None, "could not be described"),
    ] {
        let mut scene = Scene::new("ready-malformed", "fis-read-latency-multi-attach");
        script(&mut scene, Point::Waiting(1), answer, 0.05, Resend::Not);
        let ran = scene.run();
        let (verdict, first) = ran.verdict();
        assert_eq!(verdict, "INCONCLUSIVE");
        assert!(first.contains(reason), "{first}");
        assert_eq!(
            scene.calls(),
            [DESCRIBE, DESCRIBE],
            "nothing was created or started"
        );
        common(&scene, &ran);
    }
}

/// The limits of the run's describes, in order.
fn describe_limits(scene: &Scene) -> Vec<f64> {
    scene
        .plane
        .calls
        .log
        .iter()
        .filter(|call| call.words[1] == "describe-volumes")
        .map(|call| call.limit.as_secs_f64())
        .collect()
}

/// A Multi-Attach episode checks its targets once before the case starts, once at each poll of the
/// readiness wait, each cut at the readiness deadline, and once when the case is ready; a single
/// profile checks before and after the wait alone. The calls' own limit of 1,000 s tells a check cut
/// at the 300 s readiness window from one under the call's limit. The case readies at the sixth
/// read of the log, and the creation is cut at its window, so the run ends there.
#[test]
fn the_readiness_wait_checks_the_targets_at_every_poll() {
    for (profile, waiting) in [
        ("fis-read-latency-multi-attach", 5),
        ("fis-read-latency", 0),
    ] {
        let mut scene = Scene::new("every-poll", profile);
        scene.aws_seconds = 1000.0;
        let target = if waiting > 0 {
            multi_attach(&[])
        } else {
            volume(&[])
        };
        let ok = || describe(Some(described(std::slice::from_ref(&target))), 1.0);
        let mut replies = vec![describes(&target)];
        replies.extend((0..waiting).map(|_| ok()));
        replies.extend([describes(&target), create(None, 5.0)]);
        scene.replies(replies);
        scene.ready_at(T0 + if waiting > 0 { 4.5 } else { 0.01 }, 1);
        let ran = scene.run();
        let limits = describe_limits(&scene);
        let kinds: Vec<&str> = limits
            .iter()
            .map(|limit| if *limit < 300.0 { "windowed" } else { "fixed" })
            .collect();
        let expected: Vec<&str> = std::iter::once("fixed")
            .chain(std::iter::repeat_n("windowed", waiting))
            .chain(std::iter::once("fixed"))
            .collect();
        assert_eq!(kinds, expected, "{profile}: {limits:?}");
        assert!(
            ran.verdict().1.contains("was not created"),
            "{:?}",
            ran.verdict()
        );
        assert_eq!(scene.plane.calls.left(), 0);
    }
    let mut scene = Scene::new("poll-past-window", "fis-read-latency-multi-attach");
    scene.poll = 1.0;
    scene.profile_set("ready_seconds", "0.5");
    scene.replies(vec![
        describes(&multi_attach(&[])),
        describes(&multi_attach(&[])),
        describes(&multi_attach(&[])),
        create(None, 5.0),
    ]);
    scene.ready_at(T0 + 0.2, 1);
    let ran = scene.run();
    let limits = describe_limits(&scene);
    assert_eq!(
        limits.len(),
        3,
        "a poll within one interval of the deadline: {limits:?}"
    );
    assert!(
        limits[1] < 0.5 && limits[0] == 60.0 && limits[2] == 60.0,
        "{limits:?}"
    );
    assert!(
        scene
            .plane
            .clock
            .sleeps()
            .iter()
            .all(|sleep| sleep.as_secs_f64() < 0.5),
        "the poll's sleep is cut at the readiness deadline: {:?}",
        scene.plane.clock.sleeps()
    );
    assert!(ran.verdict().1.contains("was not created"));
}

/// A refusal early in the readiness wait, for a second attachment, a failed describe or an
/// unreadable reply, stops the wait's checks and leaves the case to reach its readiness three
/// seconds on: no other describe follows, nothing is created or started, the case gets no signal,
/// and the run ends at the readiness.
#[test]
fn a_refusal_in_the_readiness_wait_lets_the_case_reach_readiness_before_it_is_abandoned() {
    let second = multi_attach(&[(
        "Attachments",
        r#"[{"InstanceId": "i-1", "State": "attached"}, {"InstanceId": "i-2", "State": "attached"}]"#,
    )]);
    for (answer, verdict, reason) in [
        (
            Some(described(&[second])),
            "INVALID",
            "2 attachments under a Multi-Attach profile",
        ),
        (None, "INCONCLUSIVE", "could not be described"),
        (
            Some(Value::Array(Vec::new())),
            "INCONCLUSIVE",
            "unreadable shape",
        ),
    ] {
        let mut scene = Scene::new("wait-refusal", "fis-read-latency-multi-attach");
        scene.aws_seconds = CALL_SECONDS;
        scene.replies(vec![describes(&multi_attach(&[])), describe(answer, 0.0)]);
        scene.ready_at(T0 + 3.0, 1);
        let handle = scene.case();
        let ran = scene.run();
        let (found, first) = ran.verdict();
        assert_eq!(found, verdict);
        assert!(first.contains(reason), "{first}");
        assert_eq!(
            scene.calls(),
            [DESCRIBE, DESCRIBE],
            "one describe in the wait"
        );
        assert_eq!(ran.status(), "NOT_STARTED");
        assert!(handle.signals().is_empty(), "the run stops nothing itself");
        assert!(
            scene.plane.clock.now() >= nanoseconds(T0 + 3.0),
            "the wait went on to the case's readiness"
        );
        common(&scene, &ran);
    }
}

/// A describe reply whose fields differ from the response format is unreadable at the readiness
/// poll, and at the check before the case under a single profile, where the case never starts: the
/// episode is INCONCLUSIVE, the controller's loss is not recorded, and nothing is created or started.
#[test]
fn an_unreadable_describe_row_is_inconclusive_with_the_receipt_written() {
    let row = |key: &str, new: &str| described(&[multi_attach(&[(key, new)])]);
    let rows = [
        row(
            "Attachments",
            r#"[{"InstanceId": "i-1", "State": null}, {"InstanceId": "i-2", "State": "attaching"}]"#,
        ),
        crate::fis_support::value("{}"),
        crate::fis_support::value(r#"{"Volumes": {}}"#),
        row("VolumeType", "null"),
        row("Attachments", r#"[{"State": "attached"}]"#),
        row("Tags", r#"[{"Key": "disposable"}]"#),
    ];
    for answer in rows {
        let mut scene = Scene::new("unreadable-row", "fis-read-latency-multi-attach");
        script(
            &mut scene,
            Point::Waiting(1),
            Some(answer.clone()),
            0.05,
            Resend::Not,
        );
        let ran = scene.run();
        let (verdict, first) = ran.verdict();
        assert_eq!(verdict, "INCONCLUSIVE", "{answer:?}");
        assert!(first.contains("unreadable shape"), "{first}");
        assert_eq!(ran.status(), "NOT_STARTED");
        assert_eq!(
            scene.calls(),
            [DESCRIBE, DESCRIBE],
            "nothing was created or started"
        );
        common(&scene, &ran);
    }
    let mut scene = Scene::new("unreadable-flag", "fis-read-latency");
    scene.replies(vec![describes(&volume(&[("MultiAttachEnabled", "0")]))]);
    let ran = scene.run();
    let (verdict, first) = ran.verdict();
    assert_eq!(verdict, "INCONCLUSIVE");
    assert!(first.contains("unreadable shape"), "{first}");
    assert!(
        !ran.started && scene.plane.starts.log.is_empty(),
        "the case never started"
    );
    assert_eq!(scene.calls(), [DESCRIBE]);
}

/// A describe that fails at the check after readiness, after the creation or before a lost start's
/// resend leaves the targets unread: INCONCLUSIVE, and nothing more is created or started.
#[test]
fn a_failed_describe_at_any_fixed_check_is_inconclusive() {
    for point in [Point::Ready, Point::Created, Point::Started] {
        let resend = if point == Point::Started {
            Resend::StartLost
        } else {
            Resend::Not
        };
        let mut scene = Scene::new("failed-fixed", "fis-read-latency-multi-attach");
        script(&mut scene, point, None, 0.0, resend);
        let ran = scene.run();
        let (verdict, first) = ran.verdict();
        assert_eq!(verdict, "INCONCLUSIVE", "{point:?}");
        assert!(first.contains("could not be described"), "{first}");
        let calls = scene.calls();
        assert_eq!(count(&calls, START), usize::from(point == Point::Started));
        assert_eq!(count(&calls, CREATE), usize::from(point != Point::Ready));
        common(&scene, &ran);
    }
}

/// A Multi-Attach case that never posts its readiness, with the wait's describe cut by the
/// readiness deadline, records the stall before its readiness, and nothing is created or started.
#[test]
fn a_case_that_never_readies_while_a_describe_is_cut_records_the_stall() {
    let mut scene = Scene::new("never-ready", "fis-read-latency-multi-attach");
    scene.profile_set("ready_seconds", "3");
    scene.replies(vec![
        describes(&multi_attach(&[])),
        describe(Some(described(&[multi_attach(&[])])), 20.0),
    ]);
    let ran = scene.run();
    let (verdict, first) = ran.verdict();
    assert_eq!(verdict, "INCONCLUSIVE");
    assert!(first.contains("stalled before its readiness"), "{first}");
    assert_eq!(
        scene.calls(),
        [DESCRIBE, DESCRIBE],
        "nothing was created or started"
    );
    assert!(
        scene.plane.calls.log[1].limit.as_secs_f64() < 3.0,
        "the describe was cut"
    );
}

/// At each of the five points of the target check, a refusal leaves no creation and no start behind
/// it, beside the control: the same run with every check eligible, whose log holds the creation and
/// the start under the one tag and the one token.
#[test]
fn a_refusal_at_each_point_of_the_target_check_sends_no_creation_and_no_start() {
    let refused = || {
        Some(described(&[multi_attach(&[(
            "Attachments",
            r#"[{"InstanceId": "i-1", "State": "attached"}, {"InstanceId": "i-2", "State": "attached"}]"#,
        )])]))
    };
    for point in [
        Point::Before,
        Point::Waiting(1),
        Point::Ready,
        Point::Created,
        Point::Started,
        Point::None,
    ] {
        let resend = if point == Point::Started {
            Resend::StartLost
        } else {
            Resend::Not
        };
        let mut scene = Scene::new("five-points", "fis-read-latency-multi-attach");
        script(&mut scene, point, refused(), 0.05, resend);
        let ran = scene.run();
        let calls = scene.calls();
        assert_eq!(scene.plane.calls.left(), 0, "{point:?}");
        if point == Point::None {
            assert_eq!(ran.verdict(), ("HELD".to_owned(), String::new()));
            assert_eq!(
                (count(&calls, CREATE), count(&calls, START)),
                (1, 1),
                "the control's log holds both"
            );
            common(&scene, &ran);
            continue;
        }
        assert_eq!(ran.verdict().0, "INVALID", "{point:?}");
        assert_eq!(
            calls.last().map(String::as_str),
            Some(DESCRIBE),
            "{point:?}: {calls:?}"
        );
        assert_eq!(scene.plane.starts.log.is_empty(), point == Point::Before);
    }
}

/// A signal the run's last clock reading delivers, ahead of the failure the readiness wait records
/// for targets the deadline left undescribed, ends the run with the interruption and records
/// nothing. The control is the same scene with no signal, which records the failure; the twin sets
/// the signal for the time the control's run ended at.
#[test]
fn a_signal_ahead_of_the_undescribed_readiness_failure_records_nothing() {
    let arrange = |scene: &mut Scene| {
        scene.profile_set("ready_seconds", "3");
        script(
            scene,
            Point::Waiting(1),
            Some(described(&[multi_attach(&[])])),
            20.0,
            Resend::Not,
        );
    };
    let mut control = Scene::new("ready-describe-signal", "fis-read-latency-multi-attach");
    arrange(&mut control);
    let ran = control.run();
    assert_eq!(ran.stopped, None);
    assert!(
        ran.verdict()
            .1
            .contains("not described before the readiness deadline"),
        "{:?}",
        ran.verdict()
    );
    let ended = control.plane.clock.now();
    let mut scene = Scene::new("ready-describe-signal", "fis-read-latency-multi-attach");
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
        ))))
    );
    assert_eq!(ran.verdict().0, "HELD", "nothing is recorded");
    assert_eq!(
        scene.plane.clock.now(),
        ended,
        "the twin ran to the control's end"
    );
}
