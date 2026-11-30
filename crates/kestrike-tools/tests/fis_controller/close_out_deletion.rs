use std::cell::RefCell;
use std::ffi::OsString;
use std::rc::Rc;
use std::time::Duration;

use kestrike_tools::host_stop::Disk;
use kestrike_tools::json::{Object, Text, Value};

use crate::fis_support::close_out::{Closed, Hook, Served};
use crate::fis_support::deletion::{foreign, listing};
use crate::fis_support::episode::{Scene, volume};
use crate::fis_support::service::{Aws, Page, Run};
use crate::fis_support::{member, value};

const LATENCY: &str = "fis-read-latency";
const DELETE: &str = "fis delete-experiment-template";
const LIST_TEMPLATES: &str = "fis list-experiment-templates";

fn closed_hooked(scene: &mut Scene, run: Run, hook: Hook) -> Closed {
    closed_losing(scene, run, hook, None)
}

fn closed_losing(scene: &mut Scene, run: Run, hook: Hook, lost: Option<&'static str>) -> Closed {
    let served = Served {
        hook: Some(hook),
        lost,
        ..Served::default()
    };
    scene.served_over(run, Vec::new(), &Disk, served)
}

fn after(words: &[OsString], flag: &str) -> Option<String> {
    let at = words.iter().position(|word| word == flag)?;
    words
        .get(at + 1)
        .map(|word| word.to_string_lossy().into_owned())
}

fn entry(id: &str, status: &str, tags: Value) -> Value {
    let mut state = Object::new();
    state.insert("status", Value::String(Text::from(status)));
    let mut found = Object::new();
    found.insert("id", Value::String(Text::from(id)));
    found.insert("state", Value::Object(state));
    found.insert("tags", tags);
    Value::Object(found)
}

#[derive(Clone, Debug, Default)]
struct Leaf {
    token: &'static str,
    names: Vec<&'static str>,
    more: &'static str,
    sleep: f64,
    fail: bool,
    malformed: bool,
}

fn leaf(token: &'static str, names: &[&'static str], more: &'static str) -> Leaf {
    Leaf {
        token,
        names: names.to_vec(),
        more,
        ..Leaf::default()
    }
}

fn leaves(scene: &Scene, leaves: Vec<Leaf>, tokens: Rc<RefCell<Vec<String>>>) -> Hook {
    let clock = scene.plane.clock.clone();
    Box::new(move |verb, words, limit, seen| {
        if verb != "list-experiments" || !seen.deleted {
            return None;
        }
        let token = after(words, "--next-token")
            .or_else(|| after(words, "--starting-token"))
            .unwrap_or_default();
        tokens.borrow_mut().push(if token.is_empty() {
            "-".to_owned()
        } else {
            token.clone()
        });
        let Some(page) = leaves.iter().find(|page| page.token == token) else {
            return Some(None);
        };
        let takes = Duration::from_secs_f64(page.sleep);
        clock.advance(takes.min(limit));
        if takes >= limit || page.fail {
            return Some(None);
        }
        if page.malformed {
            return Some(Some(value(
                r#"{"experiments": [{"state": {"status": "completed"}}]}"#,
            )));
        }
        let own = Value::Object(seen.tags.clone().unwrap_or_default());
        let named = page
            .names
            .iter()
            .map(|name| match *name {
                "own" => entry("EXP1", "completed", own.clone()),
                "foreign" => foreign(),
                other => panic!("no entry {other}"),
            })
            .collect();
        let Value::Object(mut reply) = value(if page.more.is_empty() {
            "{}"
        } else {
            page.more
        }) else {
            panic!("a page's continuation members are an object");
        };
        reply.insert("experiments", Value::Array(named));
        Some(Some(Value::Object(reply)))
    })
}

fn templates(shown: impl Fn(usize, Option<Value>) -> Option<Value> + 'static) -> Hook {
    let mut listed = 0;
    Box::new(move |verb, _, _, seen| {
        if verb != "list-experiment-templates" {
            return None;
        }
        listed += 1;
        let own = seen
            .template_tags
            .clone()
            .filter(|_| !seen.deleted)
            .map(|tags| {
                let mut template = Object::new();
                template.insert("id", Value::String(Text::from("EXT1")));
                template.insert("tags", tags);
                Value::Object(template)
            });
        Some(shown(listed, own))
    })
}

fn verdict(closed: &Closed) -> (u8, String) {
    (closed.code(), closed.text("verdict"))
}

fn inconclusive() -> (u8, String) {
    (1, "INCONCLUSIVE".to_owned())
}

fn staged(label: &str, aws_seconds: f64) -> Scene {
    let mut scene = Scene::new(label, LATENCY);
    scene.aws_seconds = aws_seconds;
    scene
}

fn paged(label: &str, aws_seconds: f64, pages: Vec<Leaf>) -> (Closed, Vec<String>) {
    let mut scene = staged(label, aws_seconds);
    let tokens = Rc::new(RefCell::new(Vec::new()));
    let hook = leaves(&scene, pages, Rc::clone(&tokens));
    let closed = closed_hooked(&mut scene, Run::default(), hook);
    let asked = tokens.borrow().clone();
    (closed, asked)
}

fn served(label: &str, aws_seconds: f64, pages: Vec<Page>) -> Closed {
    let mut scene = staged(label, aws_seconds);
    let aws = Aws {
        experiment_pages: Some(pages),
        ..Aws::default()
    };
    scene.closed(Run {
        aws,
        ..Run::default()
    })
}

fn listed(token: &'static str, experiments: &[&'static str], next: Option<&'static str>) -> Page {
    Page {
        token,
        experiments: experiments.to_vec(),
        own_status: "completed",
        next,
        ..Page::default()
    }
}

#[test]
fn a_foreign_experiment_on_a_later_page_of_the_template_s_listing_keeps_the_quarantine() {
    let closed = served(
        "close-later-page",
        60.0,
        vec![
            listed("", &["own"], Some("p2")),
            listed("p2", &["foreign"], None),
        ],
    );
    assert_eq!(verdict(&closed), inconclusive(), "{closed:?}");
    assert_eq!(closed.seen.page_tokens, ["-", "p2"]);
    assert!(closed.flag("fault_end_unconfirmed"), "{closed:?}");
    assert!(closed.marker.is_some(), "the marker stays for an operator");
}

#[test]
fn a_multi_page_listing_naming_only_the_own_experiment_lifts_the_quarantine() {
    let (closed, tokens) = paged(
        "close-own-only",
        60.0,
        vec![
            leaf("", &[], r#"{"nextToken": "p2"}"#),
            leaf("p2", &[], r#"{"NextToken": "p3"}"#),
            leaf("p3", &["own"], ""),
        ],
    );
    assert_eq!(verdict(&closed), (0, "HELD".to_owned()), "{closed:?}");
    assert_eq!(tokens, ["-", "p2", "p3"]);
    assert!(closed.marker.is_none(), "a confirmed end lifted it");
}

#[test]
fn a_null_service_token_beside_a_cli_token_is_followed() {
    let (closed, tokens) = paged(
        "close-null-service",
        60.0,
        vec![
            leaf("", &["own"], r#"{"nextToken": null, "NextToken": "p2"}"#),
            leaf("p2", &["foreign"], ""),
        ],
    );
    assert_eq!(verdict(&closed), inconclusive(), "{closed:?}");
    assert_eq!(tokens, ["-", "p2"]);
    assert!(closed.marker.is_some(), "the marker stays for an operator");
}

#[test]
fn an_incomplete_listing_records_the_experiments_its_answered_pages_named() {
    let rows = [
        (
            "late error",
            Page {
                token: "p2",
                fail: true,
                ..Page::default()
            },
        ),
        (
            "malformed",
            Page {
                token: "p2",
                malformed: true,
                ..Page::default()
            },
        ),
        ("repeated token", listed("p2", &[], Some("p2"))),
    ];
    for (name, second) in rows {
        let first = listed("", &["own", "foreign"], Some("p2"));
        let closed = served("close-named", 1.0, vec![first, second]);
        assert_eq!(verdict(&closed), inconclusive(), "{name}: {closed:?}");
        assert!(
            closed.marker_text().contains("EXP0"),
            "{name}: the marker names the foreign experiment the listing showed"
        );
    }
}

fn chain() -> Vec<Leaf> {
    let mut pages = vec![leaf("", &["own"], r#"{"nextToken": "p2"}"#)];
    let next = [
        r#"{"nextToken": "p3"}"#,
        r#"{"nextToken": "p4"}"#,
        r#"{"nextToken": "p5"}"#,
        r#"{"nextToken": "p6"}"#,
        r#"{"nextToken": "p7"}"#,
        r#"{"nextToken": "p8"}"#,
        r#"{"nextToken": "p9"}"#,
        r#"{"nextToken": "p10"}"#,
    ];
    let tokens = ["p2", "p3", "p4", "p5", "p6", "p7", "p8", "p9"];
    for (token, more) in tokens.into_iter().zip(next) {
        pages.push(Leaf {
            sleep: 0.6,
            ..leaf(token, &[], more)
        });
    }
    pages.push(leaf("p10", &[], ""));
    pages
}

#[test]
fn an_incomplete_experiment_listing_keeps_the_quarantine() {
    let first = || leaf("", &["own"], r#"{"nextToken": "p2"}"#);
    let rows: [(&str, Vec<Leaf>); 8] = [
        (
            "late error",
            vec![
                first(),
                Leaf {
                    fail: true,
                    ..leaf("p2", &[], "")
                },
            ],
        ),
        (
            "malformed",
            vec![
                first(),
                Leaf {
                    malformed: true,
                    ..leaf("p2", &[], "")
                },
            ],
        ),
        (
            "two tokens",
            vec![
                first(),
                leaf("p2", &[], r#"{"nextToken": "p3", "NextToken": "p4"}"#),
            ],
        ),
        (
            "repeated token",
            vec![first(), leaf("p2", &[], r#"{"nextToken": "p2"}"#)],
        ),
        (
            "token cycle",
            vec![
                first(),
                leaf("p2", &[], r#"{"nextToken": "p3"}"#),
                leaf("p3", &[], r#"{"nextToken": "p2"}"#),
            ],
        ),
        (
            "hung page",
            vec![
                first(),
                Leaf {
                    sleep: 1.5,
                    ..leaf("p2", &[], "")
                },
            ],
        ),
        (
            "a page at the call's limit",
            vec![
                first(),
                Leaf {
                    sleep: 1.0,
                    ..leaf("p2", &[], "")
                },
            ],
        ),
        ("deadline", chain()),
    ];
    for (name, pages) in rows {
        let (closed, tokens) = paged("close-incomplete", 1.0, pages);
        assert_eq!(verdict(&closed), inconclusive(), "{name}: {closed:?}");
        assert!(closed.flag("fault_end_unconfirmed"), "{name}");
        assert!(closed.marker.is_some(), "{name}: the quarantine stays");
        assert_eq!(tokens[..2], ["-", "p2"], "{name}");
    }

    let (closed, tokens) = paged(
        "close-under-limit",
        1.0,
        vec![
            first(),
            Leaf {
                sleep: 0.9,
                ..leaf("p2", &[], "")
            },
        ],
    );
    assert_eq!(tokens, ["-", "p2"]);
    assert!(
        closed.get("template_experiments_unconfirmed").is_none(),
        "a page just under the call's limit is answered: {closed:?}"
    );
    assert!(closed.marker.is_none(), "a confirmed end lifted it");
}

fn lost_creation(label: &str, aws: Aws, hook: Option<Hook>) -> Closed {
    let mut scene = staged(label, 60.0);
    let run = Run {
        aws: Aws {
            create_lost: 1000,
            ..aws
        },
        ..Run::default()
    };
    match hook {
        Some(hook) => closed_hooked(&mut scene, run, hook),
        None => scene.closed(run),
    }
}

#[test]
fn a_template_whose_every_creation_response_was_lost_is_discovered_by_its_request_tag_and_deleted()
{
    let closed = lost_creation("close-discovered", Aws::default(), None);
    assert_eq!(
        (verdict(&closed), closed.text("status")),
        (inconclusive(), "FAILED_TO_INJECT".to_owned()),
        "{closed:?}"
    );
    assert!(closed.count(LIST_TEMPLATES) > 0, "{:?}", closed.calls);
    assert!(closed.count(DELETE) > 0, "{:?}", closed.calls);
    assert!(closed.get("template_retained").is_none(), "{closed:?}");
}

#[test]
fn a_template_lost_at_creation_is_recovered_by_its_own_request_tag_beside_a_stale_one() {
    let stale = templates(|_, own| {
        let mut found = vec![value(
            r#"{"id": "EXT0", "tags": {"episode": "e1", "request": "earlier"}}"#,
        )];
        found.extend(own);
        Some(listing(&found, "{}"))
    });
    let closed = lost_creation("close-stale", Aws::default(), Some(stale));
    assert_eq!(verdict(&closed), inconclusive(), "{closed:?}");
    assert_eq!(closed.deleted, ["EXT1"]);
    assert!(closed.get("template_retained").is_none(), "{closed:?}");
}

#[test]
fn a_lost_discovery_listing_is_retried_in_cleanup_before_the_creation_token_is_forgotten() {
    let aws = Aws {
        list_templates_lost: 1,
        ..Aws::default()
    };
    let closed = lost_creation("close-relisted", aws, None);
    assert_eq!(verdict(&closed), inconclusive(), "{closed:?}");
    assert_eq!(closed.deleted, ["EXT1"]);

    let aws = Aws {
        list_templates_lost: 1000,
        ..Aws::default()
    };
    let closed = lost_creation("close-unlisted", aws, None);
    assert_eq!(verdict(&closed), inconclusive(), "{closed:?}");
    let token = closed.text("template_token");
    assert_eq!(closed.text("template_unconfirmed"), token);
    assert!(closed.flag("fault_end_unconfirmed"), "{closed:?}");
    let custody = closed.marker_text();
    assert!(
        custody.contains(&format!("template tagged request={token} may remain")),
        "{custody}"
    );
    assert!(!custody.contains("None"), "{custody}");
    assert!(closed.deleted.is_empty(), "nothing was deleted blind");

    let mut scene = staged("close-twin", 60.0);
    let aws = Aws {
        volumes_later: Some((3, vec![volume(&[("Tags", "[]")])])),
        listed_twin_after_deletion: Some("running"),
        ..Aws::default()
    };
    let closed = scene.closed(Run {
        aws,
        ..Run::default()
    });
    assert_eq!(verdict(&closed), (2, "INVALID".to_owned()), "{closed:?}");
    assert_eq!(
        closed.get("unconfirmed_experiments"),
        Some(&value(r#"["EXP0"]"#))
    );
    assert!(
        closed.marker_text().contains("EXP0"),
        "the marker names the foreign experiment for the operator"
    );
}

#[test]
fn a_template_that_lists_late_after_a_lost_creation_is_still_found_and_deleted() {
    let late = templates(|listed, own| {
        let found: Vec<Value> = own.filter(|_| listed > 3).into_iter().collect();
        Some(listing(&found, "{}"))
    });
    let closed = lost_creation("close-late-listed", Aws::default(), Some(late));
    assert_eq!(verdict(&closed), inconclusive(), "{closed:?}");
    assert_eq!(closed.deleted, ["EXT1"]);
    assert!(closed.get("template_unconfirmed").is_none(), "{closed:?}");
    assert!(closed.count(LIST_TEMPLATES) >= 4, "{:?}", closed.calls);
}

#[test]
fn a_creation_whose_every_response_was_lost_leaves_the_fault_end_unconfirmed_and_halts_the_campaign()
 {
    let aws = Aws {
        list_templates_lost: 1000,
        ..Aws::default()
    };
    let closed = lost_creation("close-halted", aws, None);
    assert_eq!(
        (verdict(&closed), closed.text("status")),
        (inconclusive(), "FAILED_TO_INJECT".to_owned()),
        "{closed:?}"
    );
    assert!(closed.text("first_failure").contains("was not created"));
    assert_eq!(closed.get("template_id"), Some(&Value::Null));
    assert!(closed.flag("fault_end_unconfirmed"), "{closed:?}");
    let token = closed.text("template_token");
    assert_eq!(closed.text("template_unconfirmed"), token);
    assert!(
        closed
            .marker_text()
            .contains(&format!("template tagged request={token} may remain")),
        "{closed:?}"
    );
    assert_eq!(
        member(&closed.marker_record(), &["durable"]),
        &Value::Bool(true)
    );
    assert_eq!(
        closed.count("fis start-experiment"),
        0,
        "nothing was started"
    );
}

#[test]
fn a_lost_creation_is_discovered_only_from_a_complete_template_listing() {
    let whole = templates(|_, own| {
        let found: Vec<Value> = own.into_iter().collect();
        Some(listing(&found, r#"{"nextToken": null, "NextToken": null}"#))
    });
    let closed = lost_creation("close-whole", Aws::default(), Some(whole));
    assert_eq!(closed.deleted, ["EXT1"], "{closed:?}");
    assert!(closed.get("template_unconfirmed").is_none(), "{closed:?}");
    for more in [r#"{"nextToken": "more"}"#, r#"{"NextToken": "more"}"#] {
        let paged = templates(move |_, own| {
            let found: Vec<Value> = own.into_iter().collect();
            Some(listing(&found, more))
        });
        let closed = lost_creation("close-paged", Aws::default(), Some(paged));
        assert!(closed.deleted.is_empty(), "{more}: {closed:?}");
        assert!(closed.get("template_unconfirmed").is_some(), "{more}");
        assert!(closed.flag("fault_end_unconfirmed"), "{more}");
        assert!(closed.marker.is_some(), "{more}: the custody marker stays");
    }
}

#[test]
fn a_lost_deletion_response_leaves_a_deleted_template_unrecorded() {
    let mut scene = staged("close-lost-delete", 60.0);
    let unhooked: Hook = Box::new(|_, _, _, _| None);
    let closed = closed_losing(
        &mut scene,
        Run::default(),
        unhooked,
        Some("delete-experiment-template"),
    );
    assert_eq!(verdict(&closed), (0, "HELD".to_owned()), "{closed:?}");
    assert!(closed.get("template_retained").is_none(), "{closed:?}");
    assert!(closed.count(LIST_TEMPLATES) > 0, "{:?}", closed.calls);
    for more in [r#"{"nextToken": "more"}"#, r#"{"NextToken": "more"}"#] {
        let mut scene = staged("close-paged-delete", 60.0);
        let aws = Aws {
            delete_failures: 1000,
            templates_raw: Some(listing(&[value(r#"{"id": "EXT0", "tags": {}}"#)], more)),
            ..Aws::default()
        };
        let closed = scene.closed(Run {
            aws,
            ..Run::default()
        });
        assert_eq!(
            (verdict(&closed), closed.text("template_retained")),
            (inconclusive(), "EXT1".to_owned()),
            "{more}: {closed:?}"
        );
        assert!(closed.flag("fault_end_unconfirmed"), "{more}");
        assert!(closed.marker.is_some(), "{more}: the custody marker stays");
    }
    let mut scene = staged("close-null-tokens", 60.0);
    let behind = Rc::new(std::cell::Cell::new(0));
    let counted = Rc::clone(&behind);
    let nulls = templates(move |_, own| {
        if own.is_none() {
            counted.set(counted.get() + 1);
        }
        let found: Vec<Value> = own.into_iter().collect();
        Some(listing(&found, r#"{"nextToken": null, "NextToken": null}"#))
    });
    let closed = closed_losing(
        &mut scene,
        Run::default(),
        nulls,
        Some("delete-experiment-template"),
    );
    assert_eq!(verdict(&closed), (0, "HELD".to_owned()), "{closed:?}");
    assert!(closed.get("template_retained").is_none(), "{closed:?}");
    assert!(
        behind.get() > 0,
        "the hook answered a listing behind the lost deletion"
    );
    assert!(closed.marker.is_none(), "a confirmed end lifted it");
}

#[test]
fn a_failed_template_deletion_is_retried_and_a_retained_template_earns_no_credit() {
    let mut scene = staged("close-retried", 60.0);
    let aws = Aws {
        delete_failures: 1,
        ..Aws::default()
    };
    let closed = scene.closed(Run {
        aws,
        ..Run::default()
    });
    assert_eq!(verdict(&closed), (0, "HELD".to_owned()), "{closed:?}");
    assert_eq!(closed.count(DELETE), 2, "the deletion was retried");

    let mut scene = staged("close-retained", 60.0);
    let aws = Aws {
        delete_failures: 1000,
        ..Aws::default()
    };
    let closed = scene.closed(Run {
        aws,
        ..Run::default()
    });
    assert_eq!(verdict(&closed), inconclusive(), "{closed:?}");
    assert!(closed.text("first_failure").contains("template"));
    assert_eq!(closed.text("template_retained"), "EXT1");
    let custody = closed.marker_text();
    assert!(
        custody.contains("template EXT1 may remain and admits starts"),
        "{custody}"
    );
    assert!(
        !custody.contains("fault's end is unconfirmed"),
        "the receipt resolved the fault's end: {custody}"
    );
    assert_eq!(
        member(&closed.marker_record(), &["durable"]),
        &Value::Bool(true)
    );
    assert!(
        matches!(
            member(
                &Value::Object(closed.section().clone()),
                &["effect_window", "end_time"]
            ),
            Value::String(_)
        ),
        "{closed:?}"
    );
    assert_eq!(
        closed.get("volume_status"),
        Some(&value(r#"["ok"]"#)),
        "{closed:?}"
    );
}
