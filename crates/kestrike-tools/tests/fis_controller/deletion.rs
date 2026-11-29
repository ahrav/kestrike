//! The cases of the template's end behind a run, on the plane of [`crate::fis_support::deletion`]:
//! the discovery of a template whose creation reply was lost, the deletion with its retries inside
//! one window, and the listing that confirms the deletion. Each case runs the episode, scripts the
//! replies of the template's calls from what the run left, and asserts what the deletion recorded
//! and its calls. The fake clock moves 1 ms at each reading, so a loop that leaves only on a
//! reading past its window ends there.

use kestrike_tools::json::Value;

use crate::fis_support::calls::Reply;
use crate::fis_support::deletion::{
    Behind, DELETED, Ended, delete, experiment, experiments, foreign, listing, lost_start, owned,
    page, reply, started, stop, stopped, templates,
};
use crate::fis_support::episode::{CREATED, Scene, T0, create, describes, volume};
use crate::fis_support::value;

const LIST_TEMPLATES: &str = "fis list-experiment-templates";
const DELETE: &str = "fis delete-experiment-template";

/// A run whose every creation reply is lost: the creation is cut at the window's end.
fn lost_creation(scene: &mut Scene) {
    let eligible = volume(&[]);
    scene.replies(vec![
        describes(&eligible),
        describes(&eligible),
        create(None, 5.0),
    ]);
    scene.ready_at(T0 + 0.01, 1);
}

/// The section's member `key`, which the deletion left absent.
fn absent(ended: &Ended<()>, key: &str) {
    assert_eq!(ended.get(key), None, "{key}: {:?}", ended.section);
}

/// The listing of `EXT1`'s experiments behind a confirmed deletion: one page with the run's own
/// live experiment where it started one, else none.
fn quiet(run: &Behind) -> Reply {
    let found = if run.section.get("experiment_id").is_some() {
        vec![run.own("running")]
    } else {
        Vec::new()
    };
    page(None, Some(experiments(&found, "{}")), 0.0)
}

/// The run that ends at a lost creation, then the deletion's discovery of `templates` and the
/// deletion.
fn discovered(label: &str, found: impl FnOnce(&Behind) -> Vec<Value>) -> (Scene, Ended<()>) {
    let mut scene = Scene::new(label, "fis-read-latency");
    lost_creation(&mut scene);
    let ended = scene.deleted(|run| {
        vec![
            templates(Some(listing(&found(run), "{}")), 0.0),
            delete(Some(DELETED), 0.0),
            quiet(run),
        ]
    });
    (scene, ended)
}

fn calls_of(scene: &Scene, verb: &str) -> usize {
    scene.calls().iter().filter(|call| *call == verb).count()
}

/// Every creation reply is lost, so the run ends as `INCONCLUSIVE` with `FAILED_TO_INJECT`; the
/// deletion lists the templates, finds the one under the run's tag, records it as `template_id`
/// and deletes it, and nothing is retained.
#[test]
fn a_template_whose_every_creation_response_was_lost_is_discovered_by_its_request_tag_and_deleted()
{
    let (scene, ended) = discovered("discovered", |run| vec![run.template()]);
    ended.outcome.as_ref().expect("the deletion ends");
    let (verdict, _) = ended.verdict();
    assert_eq!(
        (verdict.as_str(), ended.text("status").as_str()),
        ("INCONCLUSIVE", "FAILED_TO_INJECT")
    );
    assert_eq!(ended.run.section.get("template_id"), Some(&Value::Null));
    assert_eq!(
        ended.text("template_id"),
        "EXT1",
        "the discovered template is recorded"
    );
    assert!(scene.calls().iter().any(|call| call == LIST_TEMPLATES));
    assert_eq!(
        scene.named("delete-experiment-template"),
        [owned(&["--id", "EXT1"])]
    );
    absent(&ended, "template_retained");
    absent(&ended, "template_unconfirmed");
    assert_eq!(
        (ended.template_id.clone(), ended.template_gone),
        (None, true)
    );
    assert_eq!(scene.plane.calls.left(), 0);
}

/// An earlier run of the same episode left a template under another request tag; the discovery
/// takes the template tagged with this run's request and deletes that one alone.
#[test]
fn a_template_lost_at_creation_is_recovered_by_its_own_request_tag_beside_a_stale_one() {
    let (scene, ended) = discovered("stale", |run| {
        vec![
            value(r#"{"id": "EXT0", "tags": {"episode": "e1", "request": "earlier"}}"#),
            run.template(),
        ]
    });
    ended.outcome.as_ref().expect("the deletion ends");
    assert_eq!(ended.verdict().0, "INCONCLUSIVE");
    assert_eq!(
        scene.named("delete-experiment-template"),
        [owned(&["--id", "EXT1"])],
        "this run's template, not the stale one, is deleted"
    );
    absent(&ended, "template_retained");
}

/// Every creation reply is lost and the first discovery listing has no reply: the discovery lists
/// again within the window, finds the template and deletes it. Where no listing answers by the
/// window's end, the run's tag is recorded as `template_unconfirmed`, the fault's end is
/// unconfirmed, nothing is deleted and the discovery listed more than once. Behind a run that sent
/// no start, another principal's experiment on the deleted template's listing joins the
/// unconfirmed experiments.
#[test]
fn a_lost_discovery_listing_is_retried_in_cleanup_before_the_creation_token_is_forgotten() {
    let mut scene = Scene::new("relisted", "fis-read-latency");
    lost_creation(&mut scene);
    let ended = scene.deleted(|run| {
        vec![
            templates(None, 0.0),
            templates(Some(listing(&[run.template()], "{}")), 0.0),
            delete(Some(DELETED), 0.0),
            quiet(run),
        ]
    });
    ended.outcome.as_ref().expect("the deletion ends");
    assert_eq!(
        scene.named("delete-experiment-template"),
        [owned(&["--id", "EXT1"])]
    );
    absent(&ended, "template_unconfirmed");
    absent(&ended, "template_retained");
    assert_eq!(scene.plane.calls.left(), 0);

    let mut scene = Scene::new("unlisted", "fis-read-latency");
    lost_creation(&mut scene);
    let ended = scene.deleted(|_| vec![templates(None, 1.0), templates(None, 5.0)]);
    ended.outcome.as_ref().expect("the deletion ends");
    let tag = ended.run.text("template_token");
    assert_eq!(ended.text("template_unconfirmed"), tag);
    assert_eq!(ended.get("fault_end_unconfirmed"), Some(&Value::Bool(true)));
    assert_eq!(calls_of(&scene, DELETE), 0, "nothing was deleted blind");
    assert!(
        calls_of(&scene, LIST_TEMPLATES) > 1,
        "the discovery was retried"
    );
    assert_eq!(
        ended.verdict(),
        (
            "INCONCLUSIVE".to_owned(),
            format!("the experiment template was not created; one tagged {tag} may remain")
        ),
        "the run's failure stands"
    );
    assert_eq!(
        (ended.template_id.clone(), ended.template_gone),
        (None, false)
    );
    assert_eq!(scene.plane.calls.left(), 0);

    let mut scene = Scene::new("twin", "fis-read-latency");
    let eligible = volume(&[]);
    scene.replies(vec![
        describes(&eligible),
        describes(&eligible),
        create(Some(CREATED), 0.0),
        describes(&volume(&[("Tags", "[]")])),
    ]);
    scene.ready_at(T0 + 0.01, 1);
    let ended = scene.deleted(|_| {
        vec![
            delete(Some(DELETED), 0.0),
            page(None, Some(experiments(&[foreign()], "{}")), 0.0),
        ]
    });
    ended.outcome.as_ref().expect("the deletion ends");
    assert_eq!(
        ended.verdict().0,
        "INVALID",
        "the target check's failure stands"
    );
    assert_eq!(
        ended.run.section.get("experiment_id"),
        None,
        "no start was sent"
    );
    assert_eq!(
        ended.get("unconfirmed_experiments"),
        Some(&value(r#"["EXP0"]"#))
    );
    assert_eq!(ended.get("fault_end_unconfirmed"), Some(&Value::Bool(true)));
    assert_eq!(scene.plane.calls.left(), 0);
}

/// Every creation reply is lost and the first three answered listings show nothing under the
/// request tag: the discovery keeps listing until the template lists, then deletes it.
#[test]
fn a_template_that_lists_late_after_a_lost_creation_is_still_found_and_deleted() {
    let mut scene = Scene::new("late-listed", "fis-read-latency");
    lost_creation(&mut scene);
    let ended = scene.deleted(|run| {
        let empty = || templates(Some(listing(&[], "{}")), 0.0);
        vec![
            empty(),
            empty(),
            empty(),
            templates(Some(listing(&[run.template()], "{}")), 0.0),
            delete(Some(DELETED), 0.0),
            quiet(run),
        ]
    });
    ended.outcome.as_ref().expect("the deletion ends");
    assert_eq!(ended.verdict().0, "INCONCLUSIVE");
    assert_eq!(
        scene.named("delete-experiment-template"),
        [owned(&["--id", "EXT1"])]
    );
    absent(&ended, "template_unconfirmed");
    assert!(calls_of(&scene, LIST_TEMPLATES) >= 4);
    assert_eq!(scene.plane.calls.left(), 0);
}

/// The episode's part of a campaign whose first profile loses every creation reply and whose
/// discovery has no listing answer: the run's failure names the uncreated template, the section's
/// template is null, the tag the operator finds the template under is both the creation's token and
/// `template_unconfirmed`, the fault's end is unconfirmed, and nothing is started.
#[test]
fn a_creation_whose_every_response_was_lost_leaves_the_fault_end_unconfirmed_and_halts_the_campaign()
 {
    let mut scene = Scene::new("halted", "fis-read-latency");
    lost_creation(&mut scene);
    let ended = scene.deleted(|_| vec![templates(None, 1.0), templates(None, 5.0)]);
    ended.outcome.as_ref().expect("the deletion ends");
    let (verdict, failure) = ended.verdict();
    assert_eq!(
        (verdict.as_str(), ended.text("status").as_str()),
        ("INCONCLUSIVE", "FAILED_TO_INJECT")
    );
    assert!(failure.contains("was not created"), "{failure}");
    assert_eq!(ended.get("template_id"), Some(&Value::Null));
    assert_eq!(ended.get("fault_end_unconfirmed"), Some(&Value::Bool(true)));
    let token = scene.sent("create-experiment-template", "--client-token")[0].clone();
    assert_eq!(ended.text("template_token"), token);
    assert_eq!(ended.text("template_unconfirmed"), token);
    assert_eq!(
        calls_of(&scene, "fis start-experiment"),
        0,
        "nothing was started"
    );
    assert_eq!(scene.plane.calls.left(), 0);
}

/// A discovery listing that would run past the shared window is cut at the window's end: with
/// calls of 1.5 s, the first listing has no reply after 1.2 s and the second, which would take
/// 1.2 s, is cut at the 2 s window, so the deletion ends within the window and its polling slack
/// and records the run's tag as `template_unconfirmed`.
#[test]
fn cleanup_cuts_every_call_at_the_window_s_deadline() {
    let mut scene = Scene::new("cut", "fis-read-latency");
    scene.aws_seconds = 1.5;
    let eligible = volume(&[]);
    scene.replies(vec![
        describes(&eligible),
        describes(&eligible),
        create(None, 5.0),
        create(None, 5.0),
    ]);
    scene.ready_at(T0 + 0.01, 1);
    let ended = scene.deleted(|run| {
        vec![
            templates(None, 1.2),
            templates(Some(listing(&[run.template()], "{}")), 1.2),
        ]
    });
    ended.outcome.as_ref().expect("the deletion ends");
    assert!(
        ended.finished - ended.begun < 2.0 + 0.5,
        "the window and the polling slack: every call is cut at the window's deadline"
    );
    let limits = scene.limits("list-experiment-templates");
    assert_eq!(limits.len(), 2);
    assert!(
        (limits[0] - 1.5).abs() < 1e-9,
        "the first listing has the call's seconds"
    );
    assert!(
        limits[1] < 1.2,
        "the second listing is cut at the window: {limits:?}"
    );
    assert_eq!(
        ended.text("template_unconfirmed"),
        ended.run.text("template_token"),
        "the listing the window cut confirmed nothing"
    );
    assert_eq!(scene.plane.calls.left(), 0);
}

/// A discovery that answers after 1.5 s leaves the deletion what the window has left: the
/// deletion, which no reply acknowledges, is cut at the window's end, and the listing behind it
/// still names the template, which stays as `template_retained`, all within the window and one
/// call's allowance.
#[test]
fn cleanup_s_template_discovery_and_deletion_share_one_effect_window() {
    let mut scene = Scene::new("shared", "fis-read-latency");
    scene.aws_seconds = 10.0;
    lost_creation(&mut scene);
    let ended = scene.deleted(|run| {
        vec![
            templates(None, 1.5),
            templates(Some(listing(&[run.template()], "{}")), 0.0),
            delete(None, 5.0),
            templates(Some(listing(&[run.template()], "{}")), 0.0),
        ]
    });
    ended.outcome.as_ref().expect("the deletion ends");
    assert!(ended.finished - ended.begun < 2.0 + 1.0);
    assert_eq!(
        calls_of(&scene, DELETE),
        1,
        "the discovered template was handed to the deletion"
    );
    let limit = scene.limits("delete-experiment-template")[0];
    assert!(
        limit < 0.5,
        "the deletion has what the window left: {limit}"
    );
    assert_eq!(ended.text("template_retained"), "EXT1");
    assert_eq!(scene.plane.calls.left(), 0);
}

/// Every creation reply is lost. A listing whose continuation members are null is whole, so the
/// one template under the tag is deleted; a listing that names the template beside a `nextToken`
/// or a `NextToken` is one page of several and proves no uniqueness, so nothing is deleted and the
/// tag is recorded as the template that may remain.
#[test]
fn a_lost_creation_is_discovered_only_from_a_complete_template_listing() {
    let mut scene = Scene::new("whole", "fis-read-latency");
    lost_creation(&mut scene);
    let ended = scene.deleted(|run| {
        vec![
            templates(
                Some(listing(
                    &[run.template()],
                    r#"{"nextToken": null, "NextToken": null}"#,
                )),
                0.0,
            ),
            delete(Some(DELETED), 0.0),
            quiet(run),
        ]
    });
    ended.outcome.as_ref().expect("the deletion ends");
    assert_eq!(
        scene.named("delete-experiment-template"),
        [owned(&["--id", "EXT1"])]
    );
    absent(&ended, "template_unconfirmed");
    for spelling in ["nextToken", "NextToken"] {
        let mut scene = Scene::new("paged", "fis-read-latency");
        lost_creation(&mut scene);
        let extra = format!(r#"{{"{spelling}": "more"}}"#);
        let ended = scene.deleted(|run| {
            let paged = || templates(Some(listing(&[run.template()], &extra)), 0.9);
            vec![paged(), paged(), paged()]
        });
        ended.outcome.as_ref().expect("the deletion ends");
        assert_eq!(
            calls_of(&scene, DELETE),
            0,
            "{spelling}: nothing is deleted"
        );
        assert_eq!(
            ended.text("template_unconfirmed"),
            scene.sent("create-experiment-template", "--client-token")[0]
        );
        assert_eq!(ended.get("fault_end_unconfirmed"), Some(&Value::Bool(true)));
        assert_eq!(scene.plane.calls.left(), 0, "{spelling}");
    }
}

/// The deletion's reply is lost and FIS has deleted the template: the listing behind the window
/// shows it gone, so the row stays `HELD` with nothing retained. A listing that answers with one
/// page of several, behind a `nextToken` or a `NextToken`, confirms nothing and leaves the template
/// retained with the fault's end unconfirmed; a whole listing with null continuation members that
/// omits the template confirms the deletion.
#[test]
fn a_lost_deletion_response_leaves_a_deleted_template_unrecorded() {
    let gone = |label: &str, extra: &str| {
        let mut scene = Scene::new(label, "fis-read-latency");
        started(&mut scene);
        let ended = scene.deleted(|run| {
            vec![
                delete(None, 5.0),
                templates(Some(listing(&[], extra)), 0.0),
                quiet(run),
            ]
        });
        ended.outcome.as_ref().expect("the deletion ends");
        assert_eq!(
            ended.verdict(),
            ("HELD".to_owned(), String::new()),
            "{label}"
        );
        absent(&ended, "template_retained");
        assert!(calls_of(&scene, LIST_TEMPLATES) == 1, "{label}");
        assert_eq!(
            (ended.template_id.clone(), ended.template_gone),
            (None, true)
        );
        assert_eq!(scene.plane.calls.left(), 0, "{label}");
    };
    gone("lost-delete", "{}");
    for spelling in ["nextToken", "NextToken"] {
        let mut scene = Scene::new("paged-delete", "fis-read-latency");
        started(&mut scene);
        let extra = format!(r#"{{"{spelling}": "more"}}"#);
        let ended = scene.deleted(|_| {
            vec![
                delete(None, 5.0),
                templates(
                    Some(listing(&[value(r#"{"id": "EXT0", "tags": {}}"#)], &extra)),
                    0.0,
                ),
            ]
        });
        ended.outcome.as_ref().expect("the deletion ends");
        assert_eq!(
            (
                ended.verdict().0.as_str(),
                ended.text("template_retained").as_str()
            ),
            ("INCONCLUSIVE", "EXT1"),
            "{spelling}"
        );
        assert_eq!(ended.get("fault_end_unconfirmed"), Some(&Value::Bool(true)));
        assert_eq!(
            (ended.template_id.clone(), ended.template_gone),
            (None, false)
        );
        assert_eq!(scene.plane.calls.left(), 0, "{spelling}");
    }
    gone("null-tokens", r#"{"nextToken": null, "NextToken": null}"#);
}

/// A deletion whose first reply fails is sent again and the row stays `HELD`; a deletion that
/// fails through the window, with the listing behind it still naming the template, leaves it as
/// `template_retained` and fails the row as `INCONCLUSIVE`.
#[test]
fn a_failed_template_deletion_is_retried_and_a_retained_template_earns_no_credit() {
    let mut scene = Scene::new("retried", "fis-read-latency");
    started(&mut scene);
    let ended =
        scene.deleted(|run| vec![delete(None, 0.0), delete(Some(DELETED), 0.0), quiet(run)]);
    ended.outcome.as_ref().expect("the deletion ends");
    assert_eq!(ended.verdict(), ("HELD".to_owned(), String::new()));
    assert_eq!(calls_of(&scene, DELETE), 2, "the deletion was retried");
    assert_eq!(scene.plane.calls.left(), 0);

    let mut scene = Scene::new("retained", "fis-read-latency");
    started(&mut scene);
    let ended = scene.deleted(|run| {
        let cut = delete(None, 5.0).torn_down_in(std::time::Duration::from_secs(2));
        vec![cut, templates(Some(listing(&[run.template()], "{}")), 0.0)]
    });
    ended.outcome.as_ref().expect("the deletion ends");
    assert_eq!(
        ended.verdict(),
        (
            "INCONCLUSIVE".to_owned(),
            "the experiment template EXT1 was not deleted".to_owned()
        )
    );
    assert_eq!(ended.text("template_retained"), "EXT1");
    assert_eq!(ended.get("fault_end_unconfirmed"), Some(&Value::Bool(true)));
    let confirmation = scene.limits("list-experiment-templates")[0];
    assert!(
        confirmation < 58.5 && confirmation > 57.5,
        "the confirmation has one call's seconds past the window's end, less the cut deletion's \
         2 s teardown: {confirmation}"
    );
    assert_eq!(scene.plane.calls.left(), 0);
}

/// A run refused at its first target check, before the arming, holds no template and no creation's
/// tag, so the deletion makes no call and records nothing; the same deletion behind a run that
/// created a template sends its deletion.
#[test]
fn a_run_that_ends_before_the_arming_leaves_nothing_to_delete() {
    let mut scene = Scene::new("unarmed", "fis-read-latency");
    scene.replies(vec![describes(&volume(&[("Tags", "[]")]))]);
    let ended = scene.deleted(|_| Vec::new());
    ended.outcome.as_ref().expect("the deletion ends");
    assert_eq!(
        ended.run.section.get("template_token"),
        None,
        "the run ended before the arming"
    );
    assert_eq!(
        scene.calls(),
        ["ec2 describe-volumes"],
        "the deletion made no call"
    );
    assert_eq!(
        ended.section, ended.run.section,
        "the deletion recorded nothing"
    );
    assert_eq!(
        (ended.template_id.clone(), ended.template_gone),
        (None, false)
    );

    let mut scene = Scene::new("armed", "fis-read-latency");
    started(&mut scene);
    let ended = scene.deleted(|run| vec![delete(Some(DELETED), 0.0), quiet(run)]);
    ended.outcome.as_ref().expect("the deletion ends");
    assert_eq!(
        calls_of(&scene, DELETE),
        1,
        "a run that created a template has one to delete"
    );
    assert_ne!(ended.section, ended.run.section);
}

/// Two templates under the run's own request tag prove no single template, so the discovery
/// deletes neither and records the tag as `template_unconfirmed`; the same listing with one of
/// them deletes it.
#[test]
fn two_templates_under_the_run_s_tag_are_neither_deleted() {
    for twin in ["EXT2", "EXT1"] {
        let twins = |run: &Behind| listing(&[run.template(), retagged(run, twin)], "{}");
        let mut scene = Scene::new("twins", "fis-read-latency");
        lost_creation(&mut scene);
        let ended = scene.deleted(|run| {
            vec![
                templates(Some(twins(run)), 1.0),
                templates(Some(twins(run)), 5.0),
            ]
        });
        ended.outcome.as_ref().expect("the deletion ends");
        assert_eq!(calls_of(&scene, DELETE), 0, "{twin}: neither is deleted");
        assert_eq!(
            ended.text("template_unconfirmed"),
            ended.run.text("template_token"),
            "{twin}"
        );
        assert_eq!(ended.get("template_id"), Some(&Value::Null), "{twin}");
        assert_eq!(scene.plane.calls.left(), 0, "{twin}");
    }
    let (scene, _) = discovered("one-twin", |run| vec![run.template()]);
    assert_eq!(
        calls_of(&scene, DELETE),
        1,
        "one template under the tag is deleted"
    );
}

/// A deletion's reply that is present and falsy, an empty object, is no acknowledgement: the
/// deletion is sent again, and the truthy reply after it ends the deletion with the template gone.
#[test]
fn an_empty_deletion_reply_sends_the_deletion_again() {
    let mut scene = Scene::new("empty-delete", "fis-read-latency");
    started(&mut scene);
    let ended = scene.deleted(|run| {
        vec![
            delete(Some("{}"), 0.0),
            delete(Some(DELETED), 0.0),
            quiet(run),
        ]
    });
    ended.outcome.as_ref().expect("the deletion ends");
    assert_eq!(calls_of(&scene, DELETE), 2);
    assert_eq!(
        calls_of(&scene, LIST_TEMPLATES),
        0,
        "no confirmation was needed"
    );
    assert!(ended.template_gone);
    assert_eq!(scene.plane.calls.left(), 0);
}

/// A confirmation listing that has no reply, or answers in a shape a listing refuses, leaves the
/// template retained, the row `INCONCLUSIVE` and the template not gone.
#[test]
fn an_unanswered_or_unreadable_confirmation_keeps_the_template_retained() {
    for (label, confirmation) in [
        ("unanswered", templates(None, 5.0)),
        (
            "unreadable",
            templates(Some(value(r#"{"experimentTemplates": [5]}"#)), 0.0),
        ),
    ] {
        let mut scene = Scene::new(label, "fis-read-latency");
        started(&mut scene);
        let ended = scene.deleted(|_| vec![delete(None, 5.0), confirmation]);
        ended.outcome.as_ref().expect("the deletion ends");
        assert_eq!(ended.text("template_retained"), "EXT1", "{label}");
        assert_eq!(ended.verdict().0, "INCONCLUSIVE", "{label}");
        assert!(!ended.template_gone, "{label}");
        assert_eq!(scene.plane.calls.left(), 0, "{label}");
    }
}

#[test]
fn a_resent_deletion_keeps_the_window_of_the_first() {
    let mut scene = Scene::new("resent", "fis-read-latency");
    started(&mut scene);
    let ended = scene.deleted(|run| {
        vec![
            delete(None, 0.8),
            delete(None, 0.8),
            delete(Some(DELETED), 0.8),
            templates(Some(listing(&[], "{}")), 0.0),
            quiet(run),
        ]
    });
    ended.outcome.as_ref().expect("the deletion ends");
    let limits = scene.limits("delete-experiment-template");
    assert_eq!(limits.len(), 3);
    assert!(
        limits[2] < 0.8,
        "the third deletion is cut at the window: {limits:?}"
    );
    assert!(ended.template_gone);
    assert_eq!(scene.plane.calls.left(), 0);
}

/// A deleted template's whole listing that omits the controller's own experiment vouches for no
/// other: the reason is recorded as `template_experiments_unconfirmed`, the fault's end stays
/// unconfirmed and the row is `INCONCLUSIVE`. The listing that names it leaves the row `HELD`.
#[test]
fn a_listing_that_omits_the_controller_s_own_experiment_vouches_for_none() {
    let mut scene = Scene::new("omitted", "fis-read-latency");
    started(&mut scene);
    let ended = scene.deleted(|_| {
        vec![
            delete(Some(DELETED), 0.0),
            page(None, Some(experiments(&[], "{}")), 0.0),
        ]
    });
    ended.outcome.as_ref().expect("the deletion ends");
    let reason = "the template's listing omits the controller's own experiment, so it vouches \
                  for no other";
    assert_eq!(
        ended.verdict(),
        ("INCONCLUSIVE".to_owned(), reason.to_owned())
    );
    assert_eq!(ended.text("template_experiments_unconfirmed"), reason);
    assert_eq!(ended.get("fault_end_unconfirmed"), Some(&Value::Bool(true)));
    let mut scene = Scene::new("named-own", "fis-read-latency");
    started(&mut scene);
    let ended = scene.deleted(|run| vec![delete(Some(DELETED), 0.0), quiet(run)]);
    assert_eq!(ended.verdict(), ("HELD".to_owned(), String::new()));

    let mut scene = Scene::new("foreign-only", "fis-read-latency");
    started(&mut scene);
    let ended = scene.deleted(|_| {
        vec![
            delete(Some(DELETED), 0.0),
            page(None, Some(experiments(&[foreign()], "{}")), 0.0),
        ]
    });
    ended.outcome.as_ref().expect("the deletion ends");
    assert_eq!(ended.text("template_experiments_unconfirmed"), reason);
    assert_eq!(
        ended.get("unconfirmed_experiments"),
        Some(&value(r#"["EXP0"]"#))
    );
    let mut scene = Scene::new("foreign-first", "fis-read-latency");
    started(&mut scene);
    let ended = scene.deleted(|run| {
        vec![
            delete(Some(DELETED), 0.0),
            page(
                None,
                Some(experiments(&[foreign(), run.own("running")], "{}")),
                0.0,
            ),
        ]
    });
    ended.outcome.as_ref().expect("the deletion ends");
    assert_eq!(ended.get("template_experiments_unconfirmed"), None);
    assert_eq!(
        ended.get("unconfirmed_experiments"),
        Some(&value(r#"["EXP0"]"#))
    );
}

/// A confirmation listing that answers late moves the listing's deadline with it: the listing has
/// one call's seconds from the reading after the confirmation, not from the window's end.
#[test]
fn the_listing_behind_a_late_confirmation_has_one_call_s_seconds_from_the_reading_after_it() {
    let mut scene = Scene::new("late-confirmation", "fis-read-latency");
    started(&mut scene);
    let ended = scene.deleted(|run| {
        vec![
            delete(None, 5.0),
            templates(Some(listing(&[], "{}")), 30.0),
            quiet(run),
        ]
    });
    ended.outcome.as_ref().expect("the deletion ends");
    let page = scene.limits("list-experiments")[0];
    assert!(
        page > 59.9,
        "the listing has the call's whole seconds: {page}"
    );
    assert_eq!(scene.plane.calls.left(), 0);
}

/// The template `EXT1` as the run's creation tagged it, under the ID `id`.
fn retagged(run: &Behind, id: &str) -> Value {
    let mut template = run.template();
    if let Value::Object(fields) = &mut template {
        fields.insert("id", value(&format!(r#""{id}""#)));
    }
    template
}

/// The discovery takes the one template under the run's tag whatever its ID and wherever it
/// stands: `EXT7`, listed ahead of a stale template, is recorded as `template_id`, deleted and
/// listed, and the stale one is deleted by none.
#[test]
fn the_discovered_template_is_the_one_listed_under_the_run_s_tag() {
    let mut scene = Scene::new("ahead", "fis-read-latency");
    lost_creation(&mut scene);
    let ended = scene.deleted(|run| {
        let stale = value(r#"{"id": "EXT0", "tags": {"request": "earlier"}}"#);
        let own = value(&format!(
            r#"{{"id": "EXT7", "tags": {{"episode": "another", "request": "{}"}}}}"#,
            run.text("template_token")
        ));
        vec![
            templates(Some(listing(&[own, stale], "{}")), 0.0),
            reply(
                &["fis", "delete-experiment-template", "--id", "EXT7"],
                Some(value(r#"{"experimentTemplate": {"id": "EXT7"}}"#)),
                0.0,
            ),
            reply(
                &[
                    "fis",
                    "list-experiments",
                    "--experiment-template-id",
                    "EXT7",
                ],
                Some(experiments(&[], "{}")),
                0.0,
            ),
        ]
    });
    ended.outcome.as_ref().expect("the deletion ends");
    assert_eq!(ended.text("template_id"), "EXT7");
    assert_eq!(
        scene.named("delete-experiment-template"),
        [owned(&["--id", "EXT7"])]
    );
    assert_eq!(
        scene.named("list-experiments"),
        [owned(&["--experiment-template-id", "EXT7"])]
    );
    assert!(ended.template_gone);
    assert_eq!(scene.plane.calls.left(), 0);
}

/// A whole confirmation listing that names only another template confirms the deletion: the
/// template is gone and its experiments are listed. One that names another template ahead of
/// `EXT1` keeps it retained, and its experiments are not listed.
#[test]
fn a_whole_confirmation_listing_is_read_for_the_template_s_id() {
    let other = || value(r#"{"id": "EXT0", "tags": null}"#);
    let mut scene = Scene::new("others-only", "fis-read-latency");
    started(&mut scene);
    let ended = scene.deleted(|run| {
        vec![
            delete(None, 5.0),
            templates(Some(listing(&[other()], "{}")), 0.0),
            quiet(run),
        ]
    });
    ended.outcome.as_ref().expect("the deletion ends");
    assert!(ended.template_gone);
    absent(&ended, "template_retained");
    assert_eq!(ended.verdict(), ("HELD".to_owned(), String::new()));
    assert_eq!(calls_of(&scene, "fis list-experiments"), 1);
    assert_eq!(scene.plane.calls.left(), 0);

    let mut scene = Scene::new("behind-another", "fis-read-latency");
    started(&mut scene);
    let ended = scene.deleted(|run| {
        vec![
            delete(None, 5.0),
            templates(
                Some(listing(
                    &[other(), run.template(), retagged(run, "EXT2")],
                    "{}",
                )),
                0.0,
            ),
        ]
    });
    ended.outcome.as_ref().expect("the deletion ends");
    assert!(!ended.template_gone);
    assert_eq!(ended.text("template_retained"), "EXT1");
    assert_eq!(calls_of(&scene, "fis list-experiments"), 0);
    assert_eq!(scene.plane.calls.left(), 0);
}

/// Deletion confirmation treats a row with `"id": ""` as another template. When the listing holds
/// only that row, the controller marks the template gone and calls `fis list-experiments`. When it
/// holds both rows, the controller records the template as `template_retained`.
#[test]
fn a_confirmation_row_with_an_empty_id_reads_the_template_as_gone() {
    let blank = || value(r#"{"id": "", "tags": {}}"#);
    let mut scene = Scene::new("blank-only", "fis-read-latency");
    started(&mut scene);
    let ended = scene.deleted(|run| {
        vec![
            delete(None, 5.0),
            templates(Some(listing(&[blank()], "{}")), 0.0),
            quiet(run),
        ]
    });
    ended.outcome.as_ref().expect("the deletion ends");
    assert!(ended.template_gone);
    absent(&ended, "template_retained");
    assert_eq!(ended.verdict(), ("HELD".to_owned(), String::new()));
    assert_eq!(calls_of(&scene, "fis list-experiments"), 1);
    assert_eq!(scene.plane.calls.left(), 0);

    let mut scene = Scene::new("blank-beside", "fis-read-latency");
    started(&mut scene);
    let ended = scene.deleted(|run| {
        vec![
            delete(None, 5.0),
            templates(Some(listing(&[blank(), run.template()], "{}")), 0.0),
        ]
    });
    ended.outcome.as_ref().expect("the deletion ends");
    assert!(!ended.template_gone);
    assert_eq!(ended.text("template_retained"), "EXT1");
    assert_eq!(calls_of(&scene, "fis list-experiments"), 0);
    assert_eq!(scene.plane.calls.left(), 0);
}

/// The discovery reads a listing whole: one whose other entry has `tags` that are no object is of
/// another shape and names no template, so through the window nothing is deleted and the tag is
/// `template_unconfirmed`. A whole listing that names only a template under another tag is listed
/// again, and the next, which names the run's template, deletes that template alone.
#[test]
fn the_discovery_takes_a_template_only_from_a_readable_listing_under_its_tag() {
    let mut scene = Scene::new("bad-tags", "fis-read-latency");
    lost_creation(&mut scene);
    let ended = scene.deleted(|run| {
        let mixed = |takes| {
            let odd = value(r#"{"id": "EXT0", "tags": ["request"]}"#);
            templates(Some(listing(&[run.template(), odd], "{}")), takes)
        };
        vec![mixed(1.0), mixed(5.0)]
    });
    ended.outcome.as_ref().expect("the deletion ends");
    assert_eq!(calls_of(&scene, DELETE), 0, "nothing is deleted");
    assert_eq!(
        ended.text("template_unconfirmed"),
        ended.run.text("template_token")
    );
    assert_eq!(scene.plane.calls.left(), 0);

    let mut scene = Scene::new("other-tag", "fis-read-latency");
    lost_creation(&mut scene);
    let ended = scene.deleted(|run| {
        let stale = || value(r#"{"id": "EXT0", "tags": {"request": "earlier"}}"#);
        vec![
            templates(Some(listing(&[stale()], "{}")), 0.0),
            templates(Some(listing(&[stale(), run.template()], "{}")), 0.0),
            delete(Some(DELETED), 0.0),
            quiet(run),
        ]
    });
    ended.outcome.as_ref().expect("the deletion ends");
    assert_eq!(
        calls_of(&scene, LIST_TEMPLATES),
        2,
        "the discovery listed again"
    );
    assert_eq!(
        scene.named("delete-experiment-template"),
        [owned(&["--id", "EXT1"])]
    );
    assert_eq!(scene.plane.calls.left(), 0);
}

/// Behind a lost start, the first page of the deleted template's listing names the live start
/// under its token beside another principal's experiment and continues to a page that never
/// answers. The start is bound and gets one stop with the call's whole seconds; the other gets
/// none; both join the unconfirmed experiments; the listing is incomplete, and the run's failure
/// stands.
#[test]
fn a_late_start_on_an_answered_page_of_an_incomplete_listing_is_stopped() {
    let mut scene = Scene::new("late-partial", "fis-read-latency");
    lost_start(&mut scene);
    let ended = scene.deleted(|run| {
        let start = experiment("EXP1", "running", &run.text("start_token"));
        vec![
            delete(Some(DELETED), 0.0),
            page(
                None,
                Some(experiments(&[start, foreign()], r#"{"nextToken": "p2"}"#)),
                0.0,
            ),
            page(Some(("--next-token", "p2")), None, 100.0),
            page(Some(("--next-token", "p2")), None, 100.0),
            stop("EXP1", Some(r#"{"experiment": {}}"#)),
        ]
    });
    ended.outcome.as_ref().expect("the deletion ends");
    assert_eq!(scene.named("stop-experiment"), [stopped("EXP1")]);
    let limit = scene.limits("stop-experiment")[0];
    assert!((limit - 60.0).abs() < 1e-9, "the stop's limit: {limit}");
    assert_eq!(ended.text("experiment_id"), "EXP1");
    assert_eq!(ended.text("abort"), "issued");
    assert_eq!(
        ended.get("unconfirmed_experiments"),
        Some(&value(r#"["EXP1", "EXP0"]"#))
    );
    assert_eq!(
        ended.text("template_experiments_unconfirmed"),
        "the template's experiments were not listed before the quarantine lifted, after 1 pages"
    );
    assert_eq!(ended.get("fault_end_unconfirmed"), Some(&Value::Bool(true)));
    assert_eq!(
        ended.get("first_failure"),
        ended.run.section.get("first_failure"),
        "the run's failure stands"
    );
    assert_eq!(scene.plane.calls.left(), 0);
}

#[test]
fn a_late_start_is_bound_over_every_answered_page_of_the_listing() {
    let rows: [(&str, &str, &str, &[&str], &str); 3] = [
        ("EXP0", "another", "EXP1", &["EXP1"], r#"["EXP1", "EXP0"]"#),
        ("EXP2", "token", "EXP1", &[], r#"["EXP2", "EXP1"]"#),
        ("EXP1", "token", "EXP1", &[], r#"["EXP1"]"#),
    ];
    for (first, tag, second, stops, unconfirmed) in rows {
        let mut scene = Scene::new("two-pages", "fis-read-latency");
        lost_start(&mut scene);
        let ended = scene.deleted(|run| {
            let token = run.text("start_token");
            let tagged = if tag == "token" { token.as_str() } else { tag };
            let mut replies = vec![
                delete(Some(DELETED), 0.0),
                page(
                    None,
                    Some(experiments(
                        &[experiment(first, "running", tagged)],
                        r#"{"nextToken": "p2"}"#,
                    )),
                    0.0,
                ),
                page(
                    Some(("--next-token", "p2")),
                    Some(experiments(&[experiment(second, "running", &token)], "{}")),
                    0.0,
                ),
            ];
            replies.extend(
                stops
                    .iter()
                    .map(|id| stop(id, Some(r#"{"experiment": {}}"#))),
            );
            replies
        });
        ended.outcome.as_ref().expect("the deletion ends");
        let named: Vec<Vec<String>> = stops.iter().map(|id| stopped(id)).collect();
        assert_eq!(scene.named("stop-experiment"), named, "{first}");
        assert_eq!(
            ended.get("experiment_id").cloned(),
            stops.first().map(|id| value(&format!(r#""{id}""#))),
            "{first}"
        );
        assert_eq!(
            ended.get("unconfirmed_experiments"),
            Some(&value(unconfirmed)),
            "{first}"
        );
        assert_eq!(
            ended.get("fault_end_unconfirmed"),
            Some(&Value::Bool(true)),
            "{first}"
        );
        assert_eq!(scene.plane.calls.left(), 0, "{first}");
    }
}

#[test]
fn a_truthy_deletion_reply_ends_the_deletion_whatever_template_it_names() {
    for reply in [
        r#"{"experimentTemplate": {"id": "EXT9"}}"#,
        r#"{"deleted": 1}"#,
    ] {
        let mut scene = Scene::new("truthy-delete", "fis-read-latency");
        started(&mut scene);
        let ended = scene.deleted(|run| vec![delete(Some(reply), 0.0), quiet(run)]);
        ended.outcome.as_ref().expect("the deletion ends");
        assert_eq!(calls_of(&scene, DELETE), 1, "{reply}");
        assert_eq!(calls_of(&scene, LIST_TEMPLATES), 0, "{reply}");
        assert!(ended.template_gone, "{reply}");
        assert_eq!(scene.plane.calls.left(), 0, "{reply}");
    }
}

#[test]
fn a_sole_tagged_template_with_an_empty_id_is_never_deleted() {
    let mut scene = Scene::new("blank-tagged", "fis-read-latency");
    lost_creation(&mut scene);
    let ended = scene.deleted(|run| {
        let blank = || templates(Some(listing(&[retagged(run, "")], "{}")), 1.0);
        vec![blank(), blank()]
    });
    ended.outcome.as_ref().expect("the deletion ends");
    assert_eq!(calls_of(&scene, DELETE), 0);
    assert_eq!(
        ended.text("template_unconfirmed"),
        ended.run.text("template_token")
    );
    assert_eq!(ended.get("fault_end_unconfirmed"), Some(&Value::Bool(true)));
    assert_eq!(ended.get("template_id"), Some(&Value::Null));
    assert_eq!(scene.plane.calls.left(), 0);
}

#[test]
fn a_discovered_template_whose_id_holds_a_nul_is_recorded_and_retained_unsent() {
    let mut scene = Scene::new("nul-template", "fis-read-latency");
    lost_creation(&mut scene);
    let ended = scene.deleted(|run| {
        let nul = || templates(Some(listing(&[retagged(run, "EXT\\u00001")], "{}")), 0.0);
        vec![nul(), nul()]
    });
    ended.outcome.as_ref().expect("the deletion ends");
    assert_eq!(calls_of(&scene, DELETE), 0, "no deletion reaches the plane");
    assert_eq!(calls_of(&scene, LIST_TEMPLATES), 2);
    assert_eq!(ended.text("template_id"), "EXT\u{0}1");
    assert_eq!(ended.text("template_retained"), "EXT\u{0}1");
    assert!(!ended.template_gone);
    assert_eq!(scene.plane.calls.left(), 0);
}
