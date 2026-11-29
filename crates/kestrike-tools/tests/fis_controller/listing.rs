//! The cases of the listing of a deleted template's experiments, behind a run that started `EXP1`
//! from `EXT1` and a deletion acknowledged at once. Each case scripts the listing's pages, keyed by
//! the token each request continues from, and asserts what the listing recorded and the pages it
//! asked for.

use kestrike_tools::json::Value;

use crate::fis_support::calls::Reply;
use crate::fis_support::deletion::{
    Behind, DELETED, Ended, delete, experiments, foreign, owned, page, started,
};
use crate::fis_support::episode::Scene;
use crate::fis_support::value;

const NEXT: &str = "--next-token";
const CLI_NEXT: &str = "--starting-token";

/// The words of the run's calls and of a deletion acknowledged at once.
fn scene(label: &str, aws_seconds: f64) -> Scene {
    let mut scene = Scene::new(label, "fis-read-latency");
    scene.aws_seconds = aws_seconds;
    started(&mut scene);
    scene
}

/// Runs the episode and the deletion with the pages `pages` builds from what the run left.
fn listed(scene: &mut Scene, pages: impl FnOnce(&Behind) -> Vec<Reply>) -> Ended<()> {
    let ended = scene.deleted(|run| {
        let mut replies = vec![delete(Some(DELETED), 0.0)];
        replies.extend(pages(run));
        replies
    });
    ended.outcome.as_ref().expect("the deletion ends");
    assert_eq!(scene.plane.calls.left(), 0, "every page was asked for");
    ended
}

/// The token each page's request continued from, `-` for the first.
fn tokens(scene: &Scene) -> Vec<String> {
    scene
        .named("list-experiments")
        .iter()
        .map(|words| match words.as_slice() {
            [_, _] => "-".to_owned(),
            [_, _, _, token] => token.clone(),
            other => panic!("a page's words: {other:?}"),
        })
        .collect()
}

fn pages(ended: &Ended<()>) -> &Value {
    ended
        .get("experiment_pages")
        .expect("the pages are counted")
}

/// A first page naming the controller's own ended experiment, with a `nextToken`, and a second
/// naming another principal's live experiment: the listing follows the token, counts both pages,
/// records both IDs, and the foreign experiment joins the unconfirmed ones, leaves the fault's end
/// unconfirmed and fails the row as `INCONCLUSIVE`.
#[test]
fn a_foreign_experiment_on_a_later_page_of_the_template_s_listing_keeps_the_quarantine() {
    let mut scene = scene("later-page", 60.0);
    let ended = listed(&mut scene, |run| {
        vec![
            page(
                None,
                Some(experiments(
                    &[run.own("completed")],
                    r#"{"nextToken": "p2"}"#,
                )),
                0.0,
            ),
            page(
                Some((NEXT, "p2")),
                Some(experiments(&[foreign()], "{}")),
                0.0,
            ),
        ]
    });
    assert_eq!(
        ended.verdict(),
        (
            "INCONCLUSIVE".to_owned(),
            "experiments ['EXP0'] from the template ran beside the controller's".to_owned()
        )
    );
    assert_eq!(
        tokens(&scene),
        ["-", "p2"],
        "the second request starts at the first page's token"
    );
    assert_eq!(pages(&ended), &value("2"));
    assert_eq!(
        ended.get("experiment_ids"),
        Some(&value(r#"["EXP1", "EXP0"]"#))
    );
    assert_eq!(
        ended.get("unconfirmed_experiments"),
        Some(&value(r#"["EXP0"]"#))
    );
    assert_eq!(ended.get("fault_end_unconfirmed"), Some(&Value::Bool(true)));
    assert_eq!(ended.get("template_experiments_unconfirmed"), None);
    assert_eq!(
        scene.calls(),
        [
            "ec2 describe-volumes",
            "ec2 describe-volumes",
            "fis create-experiment-template",
            "ec2 describe-volumes",
            "fis start-experiment",
            "fis delete-experiment-template",
            "fis list-experiments",
            "fis list-experiments",
        ],
        "the foreign experiment gets no stop"
    );
}

/// Pages that name only the controller's own experiment, on the third page here, are followed to
/// the last page: a `nextToken` with `--next-token`, then a `NextToken` with `--starting-token`.
/// Every page is counted and the row stays `HELD`.
#[test]
fn a_multi_page_listing_naming_only_the_own_experiment_lifts_the_quarantine() {
    let mut scene = scene("own-only", 60.0);
    let ended = listed(&mut scene, |run| {
        vec![
            page(None, Some(experiments(&[], r#"{"nextToken": "p2"}"#)), 0.0),
            page(
                Some((NEXT, "p2")),
                Some(experiments(&[], r#"{"NextToken": "p3"}"#)),
                0.0,
            ),
            page(
                Some((CLI_NEXT, "p3")),
                Some(experiments(&[run.own("completed")], "{}")),
                0.0,
            ),
        ]
    });
    assert_eq!(ended.verdict(), ("HELD".to_owned(), String::new()));
    assert_eq!(tokens(&scene), ["-", "p2", "p3"]);
    assert_eq!(
        scene.named("list-experiments")[2],
        owned(&["--experiment-template-id", "EXT1", CLI_NEXT, "p3"])
    );
    assert_eq!(
        (pages(&ended), ended.get("experiment_ids")),
        (&value("3"), Some(&value(r#"["EXP1"]"#)))
    );
    assert_eq!(ended.get("fault_end_unconfirmed"), None);
}

/// A page whose `nextToken` is null and whose `NextToken` names a continuation has a next page:
/// the listing follows it, so the foreign experiment listed there joins the unconfirmed ones.
#[test]
fn a_null_service_token_beside_a_cli_token_is_followed() {
    let mut scene = scene("null-service", 60.0);
    let ended = listed(&mut scene, |run| {
        vec![
            page(
                None,
                Some(experiments(
                    &[run.own("completed")],
                    r#"{"nextToken": null, "NextToken": "p2"}"#,
                )),
                0.0,
            ),
            page(
                Some((CLI_NEXT, "p2")),
                Some(experiments(&[foreign()], "{}")),
                0.0,
            ),
        ]
    });
    assert_eq!(ended.verdict().0, "INCONCLUSIVE");
    assert_eq!(tokens(&scene), ["-", "p2"]);
    assert_eq!(
        ended.get("unconfirmed_experiments"),
        Some(&value(r#"["EXP0"]"#))
    );
    assert_eq!(ended.get("fault_end_unconfirmed"), Some(&Value::Bool(true)));
}

/// What one later page does to a listing whose first page names the controller's own experiment
/// and continues to `p2`: its replies, in order.
type Later = fn(&Behind) -> Vec<Reply>;

/// A second page whose request fails at once while most of the window is left, then is cut at
/// the call's 1 s each time it is sent again.
fn failing(_: &Behind) -> Vec<Reply> {
    let mut replies = vec![page(Some((NEXT, "p2")), None, 0.0)];
    replies.extend((0..3).map(|_| page(Some((NEXT, "p2")), None, 5.0)));
    replies
}

fn malformed(_: &Behind) -> Vec<Reply> {
    vec![page(
        Some((NEXT, "p2")),
        Some(value(
            r#"{"experiments": [{"state": {"status": "completed"}}]}"#,
        )),
        0.0,
    )]
}

fn repeated(_: &Behind) -> Vec<Reply> {
    vec![page(
        Some((NEXT, "p2")),
        Some(experiments(&[], r#"{"nextToken": "p2"}"#)),
        0.0,
    )]
}

/// A first page naming the controller's own experiment and another principal's live one, then a
/// later page that fails, answers in another shape or repeats its token: the listing is incomplete,
/// and the section still names the foreign experiment the answered page listed.
#[test]
fn an_incomplete_listing_records_the_experiments_its_answered_pages_named() {
    let rows: [(&str, Later); 3] = [
        ("late error", failing),
        ("malformed", malformed),
        ("repeated token", repeated),
    ];
    for (name, later) in rows {
        let mut scene = scene("named", 1.0);
        let ended = listed(&mut scene, |run| {
            let mut replies = vec![page(
                None,
                Some(experiments(
                    &[run.own("running"), foreign()],
                    r#"{"nextToken": "p2"}"#,
                )),
                0.0,
            )];
            replies.extend(later(run));
            replies
        });
        assert_eq!(ended.verdict().0, "INCONCLUSIVE", "{name}");
        assert!(
            ended.get("template_experiments_unconfirmed").is_some(),
            "{name}"
        );
        assert_eq!(
            ended.get("experiment_ids"),
            Some(&value(r#"["EXP1", "EXP0"]"#)),
            "{name}"
        );
        assert_eq!(
            ended.get("unconfirmed_experiments"),
            Some(&value(r#"["EXP0"]"#)),
            "{name}"
        );
    }
}

fn two_tokens(_: &Behind) -> Vec<Reply> {
    vec![page(
        Some((NEXT, "p2")),
        Some(experiments(
            &[],
            r#"{"nextToken": "p3", "NextToken": "p4"}"#,
        )),
        0.0,
    )]
}

fn cycle(_: &Behind) -> Vec<Reply> {
    vec![
        page(
            Some((NEXT, "p2")),
            Some(experiments(&[], r#"{"nextToken": "p3"}"#)),
            0.0,
        ),
        page(
            Some((NEXT, "p3")),
            Some(experiments(&[], r#"{"nextToken": "p2"}"#)),
            0.0,
        ),
    ]
}

/// A page that would answer after 1.5 s, past the call's 1 s, each time it is sent, so only the
/// call's cut leaves it unanswered.
fn hung(_: &Behind) -> Vec<Reply> {
    (0..3)
        .map(|_| page(Some((NEXT, "p2")), Some(experiments(&[], "{}")), 1.5))
        .collect()
}

/// Pages `p2` to `p6` that each answer in 0.6 s and continue to the next, which together outlast
/// the listing's one deadline.
fn chain(_: &Behind) -> Vec<Reply> {
    (2..7)
        .map(|n| {
            let next = format!(r#"{{"nextToken": "p{}"}}"#, n + 1);
            let token = format!("p{n}");
            page(
                Some((NEXT, token.as_str())),
                Some(experiments(&[], &next)),
                0.6,
            )
        })
        .collect()
}

/// A later page that fails until the deadline, answers in another shape, names two continuation
/// tokens, repeats an earlier token at once or after another page, or answers slower than the
/// call's seconds on every request leaves the listing incomplete, and so do pages that each answer
/// in time but together outlast the listing's one deadline: the reason is recorded whole, the fault's
/// end stays unconfirmed, the pages read are counted, and every request starts within the
/// listing's window of the effect timeout and one call's seconds.
#[test]
fn an_incomplete_experiment_listing_keeps_the_quarantine() {
    const UNLISTED: &str =
        "the template's experiments were not listed before the quarantine lifted, after 1 pages";
    const AGAIN: &str = "the template's experiment listing returned the continuation token 'p2' \
                         again or in another shape, so its pages may be incomplete";
    let rows: [(&str, Later, &str, u64); 7] = [
        ("late error", failing, UNLISTED, 1),
        (
            "malformed",
            malformed,
            "the template's experiments were listed in an unreadable shape",
            1,
        ),
        (
            "two tokens",
            two_tokens,
            "the template's experiment listing named two continuation tokens ['p3', 'p4'], so \
             its pages may be incomplete",
            2,
        ),
        ("repeated token", repeated, AGAIN, 2),
        ("token cycle", cycle, AGAIN, 3),
        ("hung page", hung, UNLISTED, 1),
        (
            "deadline: the listing advanced page by page and the deadline cut the sixth page",
            chain,
            "the template's experiments were not listed before the quarantine lifted, after 5 pages",
            5,
        ),
    ];
    for (name, later, reason, read) in rows {
        let mut scene = scene("incomplete", 1.0);
        let ended = listed(&mut scene, |run| {
            let mut replies = vec![page(
                None,
                Some(experiments(
                    &[run.own("completed")],
                    r#"{"nextToken": "p2"}"#,
                )),
                0.0,
            )];
            replies.extend(later(run));
            replies
        });
        assert_eq!(ended.verdict().0, "INCONCLUSIVE", "{name}");
        assert_eq!(
            ended.text("template_experiments_unconfirmed"),
            reason,
            "{name}"
        );
        assert_eq!(
            ended.get("fault_end_unconfirmed"),
            Some(&Value::Bool(true)),
            "{name}"
        );
        let asked = tokens(&scene);
        assert_eq!(asked[..2], ["-", "p2"], "{name}");
        let times: Vec<u64> = scene
            .plane
            .calls
            .log
            .iter()
            .filter(|call| call.words[1] == "list-experiments")
            .map(|call| call.at)
            .collect();
        let spread = (times[times.len() - 1] - times[0]) as f64 / 1e9;
        assert!(
            spread < 2.0 + 1.0,
            "{name}: no request starts past the deadline: {spread}"
        );
        assert_eq!(pages(&ended), &value(&read.to_string()), "{name}");
    }
}

/// The listing returns the experiments of every answered page in order and the reason it stopped,
/// for its caller to read: a token that repeats a page's start ends it with a reason that names
/// the token as `'p2'`, and a last page ends it with no reason.
#[test]
fn the_listing_returns_every_answered_page_and_the_reason_it_stopped() {
    let read = |label: &str, later: Vec<Reply>| {
        let mut scene = scene(label, 60.0);
        let ended = scene.behind(
            |run| {
                let mut replies = vec![page(
                    None,
                    Some(experiments(
                        &[run.own("running"), foreign()],
                        r#"{"nextToken": "p2"}"#,
                    )),
                    0.0,
                )];
                replies.extend(later);
                replies
            },
            |episode, plane, record, _| {
                let deadline = kestrike_tools::fis_controller::seconds(plane.clock.now()) + 3.0;
                episode.template_experiments(plane, record, &"EXT1".into(), deadline)
            },
        );
        assert_eq!(scene.plane.calls.left(), 0, "{label}");
        ended.outcome.expect("the listing is read")
    };
    let repeated = read(
        "returned-repeat",
        vec![page(
            Some((NEXT, "p2")),
            Some(experiments(&[], r#"{"nextToken": "p2"}"#)),
            0.0,
        )],
    );
    let ids = |listing: &kestrike_tools::fis_controller::Experiments| -> Vec<Value> {
        listing
            .found()
            .iter()
            .map(|found| crate::fis_support::member(found, &["id"]).clone())
            .collect()
    };
    assert_eq!(ids(&repeated), [value(r#""EXP1""#), value(r#""EXP0""#)]);
    assert_eq!(
        repeated.incomplete().map(ToString::to_string).as_deref(),
        Some(
            "the template's experiment listing returned the continuation token 'p2' again or in \
             another shape, so its pages may be incomplete"
        )
    );
    let whole = read(
        "returned-whole",
        vec![page(Some((NEXT, "p2")), Some(experiments(&[], "{}")), 0.0)],
    );
    assert_eq!(ids(&whole).len(), 2);
    assert_eq!(whole.incomplete(), None);
}

/// A listing whose first page never answers by the deadline names no experiment and records no
/// `experiment_ids`, with `experiment_pages` at zero and the reason with no count of pages.
#[test]
fn a_listing_whose_first_page_never_answers_records_no_experiment_ids() {
    let mut scene = scene("first-unanswered", 1.0);
    let ended = listed(&mut scene, |_| {
        (0..3).map(|_| page(None, None, 5.0)).collect()
    });
    assert_eq!(pages(&ended), &value("0"));
    assert_eq!(ended.get("experiment_ids"), None);
    assert_eq!(
        ended.text("template_experiments_unconfirmed"),
        "the template's experiments were not listed before the quarantine lifted"
    );
}

/// An experiment another principal started, named on two pages, joins the unconfirmed
/// experiments once and is named once in the failure.
#[test]
fn a_foreign_experiment_named_on_two_pages_is_recorded_once() {
    let mut scene = scene("named-twice", 60.0);
    let ended = listed(&mut scene, |run| {
        vec![
            page(
                None,
                Some(experiments(
                    &[run.own("completed"), foreign()],
                    r#"{"nextToken": "p2"}"#,
                )),
                0.0,
            ),
            page(
                Some((NEXT, "p2")),
                Some(experiments(&[foreign()], "{}")),
                0.0,
            ),
        ]
    });
    assert_eq!(
        ended.get("experiment_ids"),
        Some(&value(r#"["EXP1", "EXP0", "EXP0"]"#))
    );
    assert_eq!(
        ended.get("unconfirmed_experiments"),
        Some(&value(r#"["EXP0"]"#))
    );
    assert_eq!(
        ended.verdict().1,
        "experiments ['EXP0'] from the template ran beside the controller's"
    );
}

/// A readable second page whose one continuation token is the empty string, or `false`, ends the
/// listing as incomplete with a reason that names the token: both pages are counted, the answered
/// experiment stays, the fault's end stays unconfirmed, and no request continues from the token.
#[test]
fn an_unusable_continuation_token_leaves_the_listing_incomplete() {
    for (token, named) in [(r#""""#, "''"), ("false", "False")] {
        let mut scene = scene("unusable-token", 60.0);
        let ended = listed(&mut scene, |run| {
            vec![
                page(
                    None,
                    Some(experiments(
                        &[run.own("completed")],
                        r#"{"nextToken": "p2"}"#,
                    )),
                    0.0,
                ),
                page(
                    Some((NEXT, "p2")),
                    Some(experiments(&[], &format!(r#"{{"nextToken": {token}}}"#))),
                    0.0,
                ),
            ]
        });
        assert_eq!(
            ended.text("template_experiments_unconfirmed"),
            format!(
                "the template's experiment listing returned the continuation token {named} again \
                 or in another shape, so its pages may be incomplete"
            ),
            "{token}"
        );
        assert_eq!(tokens(&scene), ["-", "p2"], "{token}");
        assert_eq!(pages(&ended), &value("2"), "{token}");
        assert_eq!(
            ended.get("experiment_ids"),
            Some(&value(r#"["EXP1"]"#)),
            "{token}"
        );
        assert_eq!(
            ended.get("fault_end_unconfirmed"),
            Some(&Value::Bool(true)),
            "{token}"
        );
    }
}

#[test]
fn a_page_that_ends_the_listing_by_its_continuation_keeps_its_experiments() {
    let other = || crate::fis_support::deletion::experiment("EXP9", "running", "another");
    let rows: [(&str, Vec<&str>, &str); 4] = [
        ("repeated", vec![r#"{"nextToken": "p2"}"#], "p2"),
        (
            "two tokens",
            vec![r#"{"nextToken": "p3", "NextToken": "p4"}"#],
            "p2",
        ),
        ("unusable", vec![r#"{"nextToken": ""}"#], "p2"),
        (
            "cycle",
            vec![r#"{"nextToken": "p3"}"#, r#"{"nextToken": "p2"}"#],
            "p3",
        ),
    ];
    for (name, later, last) in rows {
        let mut scene = scene("refused-token", 60.0);
        let ended = listed(&mut scene, |run| {
            let mut replies = vec![page(
                None,
                Some(experiments(
                    &[run.own("completed")],
                    r#"{"nextToken": "p2"}"#,
                )),
                0.0,
            )];
            let starts = ["p2", "p3"];
            for (at, extra) in later.iter().enumerate() {
                let found = if starts[at] == last {
                    vec![other()]
                } else {
                    Vec::new()
                };
                replies.push(page(
                    Some((NEXT, starts[at])),
                    Some(experiments(&found, extra)),
                    0.0,
                ));
            }
            replies
        });
        assert!(
            ended.get("template_experiments_unconfirmed").is_some(),
            "{name}"
        );
        let ids = ended.get("experiment_ids").expect("the IDs are recorded");
        let Value::Array(ids) = ids else {
            panic!("{name}: the IDs are a list");
        };
        assert_eq!(ids.last(), Some(&value(r#""EXP9""#)), "{name}");
        assert_eq!(
            ended.get("unconfirmed_experiments"),
            Some(&value(r#"["EXP9"]"#)),
            "{name}"
        );
    }
    let mut scene = scene("refused-return", 60.0);
    let returned = scene.behind(
        |run| {
            vec![
                page(
                    None,
                    Some(experiments(&[run.own("running")], r#"{"nextToken": "p2"}"#)),
                    0.0,
                ),
                page(
                    Some((NEXT, "p2")),
                    Some(experiments(&[other()], r#"{"nextToken": "p2"}"#)),
                    0.0,
                ),
            ]
        },
        |episode, plane, record, _| {
            let deadline = kestrike_tools::fis_controller::seconds(plane.clock.now()) + 3.0;
            episode.template_experiments(plane, record, &"EXT1".into(), deadline)
        },
    );
    let listing = returned.outcome.expect("the listing is read");
    assert_eq!(listing.found().len(), 2);
    assert_eq!(
        crate::fis_support::member(&listing.found()[1], &["id"]),
        &value(r#""EXP9""#)
    );
    assert!(listing.incomplete().is_some());
}

#[test]
fn a_page_entry_whose_state_or_tags_is_no_object_makes_the_page_unreadable() {
    for entry in [
        r#"{"id": "EXP9", "state": "running", "tags": {"request": "another"}}"#,
        r#"{"id": "EXP9", "state": {"status": "running"}, "tags": "another"}"#,
    ] {
        let mut scene = scene("odd-entry", 60.0);
        let ended = listed(&mut scene, |run| {
            vec![
                page(
                    None,
                    Some(experiments(
                        &[run.own("completed")],
                        r#"{"nextToken": "p2"}"#,
                    )),
                    0.0,
                ),
                page(
                    Some((NEXT, "p2")),
                    Some(value(&format!(r#"{{"experiments": [{entry}]}}"#))),
                    0.0,
                ),
            ]
        });
        assert_eq!(
            ended.text("template_experiments_unconfirmed"),
            "the template's experiments were listed in an unreadable shape",
            "{entry}"
        );
        assert_eq!(
            ended.get("experiment_ids"),
            Some(&value(r#"["EXP1"]"#)),
            "{entry}"
        );
        assert_eq!(ended.get("unconfirmed_experiments"), None, "{entry}");
    }
}
