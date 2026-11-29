use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::fis_controller::{
    Case, Episode, Failure, Invocation, Launch, Seam, Status, check_manifest, check_operator,
};
use crate::hardware_host::Clocks;
use crate::hardware_lane::manifest_path;
use crate::host_stop::{Delivered, Disk, Interrupted, Record, Signal};
use crate::json::{self, Value};
use crate::paths::tests::Scratch;
use crate::text::Text;

/// A clock that gives its scripted readings in order and then stands at the last, fails the one
/// reading after `fails` is set, and records each sleep, which returns at once. The 10,000th sleep
/// stops the case, so a loop that never leaves fails it.
#[derive(Default)]
struct Still {
    readings: RefCell<VecDeque<u64>>,
    last: Cell<u64>,
    fails: Cell<bool>,
    sleeps: Vec<Duration>,
}

impl Still {
    fn at(nanoseconds: u64) -> Self {
        let clock = Self::default();
        clock.last.set(nanoseconds);
        clock
    }
}

impl Clocks for Still {
    fn monotonic_ns(&self) -> io::Result<u64> {
        if self.fails.replace(false) {
            return Err(io::Error::other("the clock failed"));
        }
        if let Some(next) = self.readings.borrow_mut().pop_front() {
            self.last.set(next);
        }
        Ok(self.last.get())
    }

    fn wall(&self) -> f64 {
        0.0
    }

    fn sleep(&mut self, _: &mut Record<'_>, length: Duration) -> Result<(), Interrupted> {
        assert!(
            self.sleeps.len() < 10_000,
            "10,000 sleeps: a loop never left at its deadline"
        );
        self.sleeps.push(length);
        Ok(())
    }
}

/// A case that no row starts.
struct Unstarted;

impl Case for Unstarted {
    fn ended(&mut self) -> io::Result<Option<i32>> {
        unreachable!("no row starts a case")
    }

    fn wait(&mut self, _: &mut Record<'_>, _: Duration) -> Result<Option<i32>, Failure> {
        unreachable!("no row starts a case")
    }

    fn terminate(&mut self) -> io::Result<()> {
        unreachable!("no row starts a case")
    }

    fn kill(&mut self, _: &mut Record<'_>) -> Result<i32, Failure> {
        unreachable!("no row starts a case")
    }
}

/// The clock's reading before the scripted ones, 1000 s.
const START: u64 = 1_000_000_000_000;

/// Calls answered in order, each logged by its words. The clock's next reading fails once the call
/// numbered `fail_after` is logged, and `interrupt` delivers a signal once the call it numbers is.
struct Plane {
    clock: Still,
    replies: VecDeque<Option<Value>>,
    log: Vec<Vec<OsString>>,
    fail_after: Option<usize>,
    interrupt: Option<(usize, &'static Delivered)>,
}

impl Seam for Plane {
    type Clocks = Still;
    type Case = Unstarted;

    fn call(
        &mut self,
        _: &mut Record<'_>,
        words: &[OsString],
        _: Duration,
    ) -> Result<Option<Value>, Interrupted> {
        self.log.push(words.to_vec());
        let made = self.log.len();
        if self.fail_after == Some(made) {
            self.clock.fails.set(true);
        }
        if let Some((after, delivered)) = self.interrupt
            && after == made
        {
            delivered.deliver(Signal::Terminate);
        }
        Ok(self
            .replies
            .pop_front()
            .unwrap_or_else(|| panic!("a reply for {words:?}")))
    }

    fn clocks(&mut self) -> &mut Still {
        &mut self.clock
    }

    fn start(&mut self, _: &Launch<'_>) -> io::Result<Unstarted> {
        unreachable!("no row starts a case")
    }
}

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout's top resolves")
}

fn value(text: &str) -> Value {
    json::parse(text).unwrap_or_else(|error| panic!("{text}: {error}"))
}

/// An experiment of the template's listing.
fn listed(id: &str, status: &str, token: &str) -> Value {
    value(&format!(
        r#"{{"id": "{id}", "state": {{"status": "{status}"}}, "tags": {{"request": "{token}"}}}}"#
    ))
}

/// What the section records once `late_start` has read a listing of the one live start under the
/// token.
#[derive(Debug, PartialEq)]
struct Bound {
    bound: Option<Text>,
    stops: Vec<Vec<OsString>>,
    experiment_id: Option<Value>,
    status: Option<Value>,
    abort: Option<Value>,
    unconfirmed: Option<Value>,
    fault_end_unconfirmed: Option<Value>,
}

/// Hands `body` an episode of the profile `fis-read-latency` whose section holds the token
/// `start-unit` and the status `FAILED_TO_INJECT`, after `before` changed it.
fn with_episode<T>(
    before: impl FnOnce(&mut Episode<'_, Unstarted>),
    body: impl FnOnce(&mut Episode<'_, Unstarted>) -> T,
) -> T {
    with_contract("2", before, body)
}

/// [`with_episode`] on a contract whose effect timeout is the JSON number `effect`.
fn with_contract<T>(
    effect: &str,
    before: impl FnOnce(&mut Episode<'_, Unstarted>),
    body: impl FnOnce(&mut Episode<'_, Unstarted>) -> T,
) -> T {
    let scratch = Scratch::new("fis-late-start");
    let top = top();
    let profiles = value(
        &fs::read_to_string(top.join("scripts/fis-profiles.json")).expect("the profiles read"),
    );
    let manifest = check_manifest(&profiles).expect("the checked-in profiles are admitted");
    let contract = value(&format!(
        r#"{{"account": "111122223333", "region": "us-east-1", "role_arn": "arn:aws:iam::1:role/fis",
            "volumes": ["vol-0123456789abcdef0"], "attachments": {{"vol-0123456789abcdef0": ["i-1"]}},
            "effect_timeout_seconds": {effect}, "stop_alarms": []}}"#
    ));
    let operator = check_operator(&contract).expect("the contract is admitted");
    let (observer, artifacts, custody) = (
        scratch.0.join("observer").into_os_string(),
        scratch.0.join("artifacts").into_os_string(),
        scratch.0.join("custody").into_os_string(),
    );
    let hardware = manifest_path(&top);
    let lane = Text::from("true");
    let environ = Vec::new();
    let invocation = Invocation {
        episode: "unit".as_ref(),
        observer: &observer,
        artifacts: &artifacts,
        custody: &custody,
        hardware_manifest: &hardware,
        lane: &lane,
        aws_seconds: 10.0,
        poll: 0.02,
        top: &top,
        environ: &environ,
        reservation: None,
    };
    let name = Text::from("fis-read-latency");
    let mut episode: Episode<'_, Unstarted> =
        Episode::new(&Disk, invocation, manifest, &name, &operator).expect("the episode is built");
    episode.insert("start_token", Value::String(Text::from("start-unit")));
    episode.section.set_status(Status::FailedToInject);
    before(&mut episode);
    body(&mut episode)
}

fn plane(replies: &[&str]) -> Plane {
    Plane {
        clock: Still::at(START),
        replies: replies.iter().map(|reply| Some(value(reply))).collect(),
        log: Vec::new(),
        fail_after: None,
        interrupt: None,
    }
}

/// Runs `late_start` over a listing of the one live start under the token, with FIS accepting the
/// stop.
fn bind(before: impl FnOnce(&mut Episode<'_, Unstarted>)) -> Bound {
    with_episode(before, |episode| {
        let mut plane = plane(&[r#"{"experiment": {}}"#]);
        let quiet = Delivered::new();
        let mut record = Record::new(&quiet);
        let bound = episode
            .late_start(
                &mut plane,
                &mut record,
                &[listed("EXP1", "running", "start-unit")],
            )
            .expect("the late start is read");
        let section = &episode.section;
        Bound {
            bound,
            stops: plane.log,
            experiment_id: section.get("experiment_id").cloned(),
            status: section.get("status").cloned(),
            abort: section.get("abort").cloned(),
            unconfirmed: section.get("unconfirmed_experiments").cloned(),
            fault_end_unconfirmed: section.get("fault_end_unconfirmed").cloned(),
        }
    })
}

fn stop(id: &str) -> Vec<OsString> {
    [
        "fis",
        "stop-experiment",
        "--id",
        id,
        "--region",
        "us-east-1",
        "--output",
        "json",
    ]
    .map(OsString::from)
    .to_vec()
}

/// A live start the listing binds after the controller's loss is recorded keeps the status
/// `CONTROLLER_LOST`, is asked to stop once, and joins the unconfirmed experiments; beside one
/// left unconfirmed before, it joins behind it and the status is `HALTED`; one already unconfirmed
/// is named once.
#[test]
fn a_late_start_keeps_the_controller_s_loss_and_joins_earlier_unconfirmed_experiments() {
    let text = |words: &str| Some(Value::String(Text::from(words)));
    let lost = bind(|episode| episode.section.set_status(Status::ControllerLost));
    assert_eq!(
        lost,
        Bound {
            bound: Some(Text::from("EXP1")),
            stops: vec![stop("EXP1")],
            experiment_id: text("EXP1"),
            status: text("CONTROLLER_LOST"),
            abort: text("issued"),
            unconfirmed: Some(value(r#"["EXP1"]"#)),
            fault_end_unconfirmed: Some(Value::Bool(true)),
        },
        "a live start after the controller's loss"
    );
    let beside = bind(|episode| {
        episode.insert("unconfirmed_experiments", value(r#"["EXP0"]"#));
    });
    assert_eq!(
        beside,
        Bound {
            bound: Some(Text::from("EXP1")),
            stops: vec![stop("EXP1")],
            experiment_id: text("EXP1"),
            status: text("HALTED"),
            abort: text("issued"),
            unconfirmed: Some(value(r#"["EXP0", "EXP1"]"#)),
            fault_end_unconfirmed: Some(Value::Bool(true)),
        },
        "a live start beside one left unconfirmed"
    );
    let again = bind(|episode| {
        episode.insert("unconfirmed_experiments", value(r#"["EXP1"]"#));
    });
    assert_eq!(
        again.unconfirmed,
        Some(value(r#"["EXP1"]"#)),
        "a start already unconfirmed is named once"
    );
}

/// Where the episode holds no experiment of its own and a start was requested, the section's
/// `experiment_id`, which a discovery of the start records, is the controller's own: the deleted
/// template's listing that names it binds no late start, sends no stop and leaves nothing
/// unconfirmed. Without that member the same listing binds the start by its token and stops it;
/// with no start requested either, the listed experiment counts as another principal's. The
/// experiment the episode started is its own whatever the section records.
#[test]
fn the_section_s_experiment_is_the_controller_s_own_behind_the_deletion() {
    let verbs = |words: &[&str]| words.iter().map(OsString::from).collect::<Vec<_>>();
    let listed = || verbs(&["delete-experiment-template", "list-experiments"]);
    assert_eq!(deleted(true, Some(1)), (listed(), None));
    assert_eq!(
        deleted(false, Some(1)),
        (
            verbs(&[
                "delete-experiment-template",
                "list-experiments",
                "stop-experiment"
            ]),
            Some(value(r#"["EXP1"]"#))
        ),
        "with no recorded experiment the listed start is bound and stopped"
    );
    assert_eq!(
        deleted(false, None),
        (listed(), Some(value(r#"["EXP1"]"#))),
        "with no start requested the listed experiment is another principal's and is not stopped"
    );
    assert_eq!(
        deleted_from(Some("EXP1"), false, Some(1)),
        (listed(), None),
        "the experiment the episode started is its own, with none recorded in the section"
    );
}

/// Deletes `EXT1` from an episode whose start was requested at `requested`, with `EXP1` recorded
/// as its experiment where `recorded`, over a listing of `EXP1` live under the start's token, and
/// returns the verbs of the calls and the unconfirmed experiments.
fn deleted(recorded: bool, requested: Option<u64>) -> (Vec<OsString>, Option<Value>) {
    deleted_from(None, recorded, requested)
}

/// [`deleted`] from an episode that holds `started` as the experiment it started.
fn deleted_from(
    started: Option<&str>,
    recorded: bool,
    requested: Option<u64>,
) -> (Vec<OsString>, Option<Value>) {
    with_episode(
        |episode| {
            episode.template_id = Some(Text::from("EXT1"));
            episode.requested_ns = requested;
            episode.experiment_id = started.map(Text::from);
            if recorded {
                episode.insert("experiment_id", Value::String(Text::from("EXP1")));
            }
        },
        |episode| {
            let listing = r#"{"experiments": [{"id": "EXP1", "state": {"status": "running"},
                "tags": {"request": "start-unit"}}]}"#;
            let mut plane = plane(&[
                r#"{"experimentTemplate": {"id": "EXT1"}}"#,
                listing,
                r#"{"experiment": {}}"#,
            ]);
            let quiet = Delivered::new();
            let mut record = Record::new(&quiet);
            episode
                .delete_template(&mut plane, &mut record)
                .expect("the deletion ends");
            let verbs: Vec<OsString> = plane.log.iter().map(|words| words[1].clone()).collect();
            (
                verbs,
                episode.section.get("unconfirmed_experiments").cloned(),
            )
        },
    )
}

/// Runs `phase` on an episode whose clock gives `readings` and whose calls take `replies`, and
/// returns the verbs of the calls that reached the plane and the sleeps.
fn on_clock(
    before: impl FnOnce(&mut Episode<'_, Unstarted>),
    readings: &[u64],
    replies: &[&str],
    phase: impl FnOnce(&mut Episode<'_, Unstarted>, &mut Plane, &mut Record<'_>),
) -> (Vec<OsString>, Vec<Duration>) {
    with_episode(before, |episode| {
        let mut plane = Plane {
            clock: Still::at(START),
            replies: replies
                .iter()
                .map(|reply| Some(value(reply)).filter(|reply| *reply != Value::Null))
                .collect(),
            log: Vec::new(),
            fail_after: None,
            interrupt: None,
        };
        plane.clock.readings = RefCell::new(readings.iter().copied().collect());
        let quiet = Delivered::new();
        let mut record = Record::new(&quiet);
        phase(episode, &mut plane, &mut record);
        let verbs = plane.log.iter().map(|words| words[1].clone()).collect();
        (verbs, plane.clock.sleeps)
    })
}

/// Each of the three loops leaves only on a reading past its deadline: at a reading equal to it the
/// loop sleeps for zero seconds, its next call has no time left and reaches no plane, and the loop
/// leaves at the next reading past the deadline. The discovery, the deletion and the listing each
/// show one zero-length sleep and one call to the plane before their end.
#[test]
fn a_reading_equal_to_a_deadline_sleeps_for_zero_and_leaves_at_the_next_reading() {
    let window = START + 2_000_000_000;
    let at = [START, START, window, window, window, window + 1];
    let verbs = |words: &[&str]| words.iter().map(OsString::from).collect::<Vec<_>>();
    let discovery = on_clock(
        |episode| episode.lost_creation = Some(Text::from("template-tag")),
        &at,
        &["null"],
        |episode, plane, record| {
            episode
                .delete_template(plane, record)
                .expect("the discovery ends");
            assert_eq!(
                episode.section.get("template_unconfirmed"),
                Some(&Value::String(Text::from("template-tag")))
            );
            assert_eq!(
                (
                    episode.section.get("verdict"),
                    episode.section.get("first_failure"),
                    episode.section.get("fault_end_unconfirmed"),
                ),
                (
                    Some(&value(r#""INCONCLUSIVE""#)),
                    Some(&value(
                        r#""no listing confirmed the template; one tagged template-tag may remain""#
                    )),
                    Some(&Value::Bool(true)),
                ),
                "with no failure before it the discovery's failure stands"
            );
        },
    );
    assert_eq!(
        discovery,
        (verbs(&["list-experiment-templates"]), vec![Duration::ZERO]),
        "the discovery"
    );
    let deletion = on_clock(
        |episode| episode.template_id = Some(Text::from("EXT1")),
        &at,
        &["null", r#"{"experimentTemplates": [{"id": "EXT1"}]}"#],
        |episode, plane, record| {
            episode
                .delete_template(plane, record)
                .expect("the deletion ends");
            assert_eq!(
                episode.section.get("template_retained"),
                Some(&Value::String(Text::from("EXT1")))
            );
        },
    );
    assert_eq!(
        deletion,
        (
            verbs(&["delete-experiment-template", "list-experiment-templates"]),
            vec![Duration::ZERO]
        ),
        "the deletion"
    );
    let end = START + 3_000_000_000;
    let listing = on_clock(
        |_| {},
        &[START, end, end, end, end + 1],
        &["null"],
        |episode, plane, record| {
            let listed = episode
                .template_experiments(plane, record, &Text::from("EXT1"), 1003.0)
                .expect("the listing ends");
            assert!(listed.incomplete().is_some_and(|reason| {
                reason
                    .to_str()
                    .is_some_and(|reason| reason.contains("not listed"))
            }));
        },
    );
    assert_eq!(
        listing,
        (verbs(&["list-experiments"]), vec![Duration::ZERO]),
        "the listing"
    );
}

/// What `late_start` reads of its input and of the section: an entry of a shape the listing
/// refuses is a refusal before any change; an `unconfirmed_experiments` that is null counts as
/// none, and one that is a nonempty string is a refusal; with no `start_token` in the section, an
/// experiment with no `request` tag matches the absent token and is bound.
#[test]
fn a_late_start_reads_its_listing_and_the_section_as_the_listing_admits_them() {
    let run = |before: fn(&mut Episode<'_, Unstarted>), listing: &str| {
        with_episode(before, |episode| {
            let mut plane = plane(&[r#"{"experiment": {}}"#]);
            let quiet = Delivered::new();
            let mut record = Record::new(&quiet);
            let Value::Array(listing) = value(listing) else {
                panic!("a listing is an array");
            };
            let bound = episode.late_start(&mut plane, &mut record, &listing);
            (
                bound,
                plane.log.len(),
                episode.section.get("experiment_id").cloned(),
            )
        })
    };
    let (refused, calls, id) = run(|_| {}, r#"[{"state": {"status": "running"}}]"#);
    assert!(
        matches!(refused, Err(Failure::Unreadable(_))),
        "{refused:?}"
    );
    assert_eq!((calls, id), (0, None), "the refusal changes nothing");
    let live =
        r#"[{"id": "EXP1", "state": {"status": "running"}, "tags": {"request": "start-unit"}}]"#;
    let (bound, calls, _) = run(
        |episode| episode.insert("unconfirmed_experiments", Value::Null),
        live,
    );
    assert_eq!((bound, calls), (Ok(Some(Text::from("EXP1"))), 1));
    let (refused, calls, id) = run(
        |episode| episode.insert("unconfirmed_experiments", value(r#""EXP0""#)),
        live,
    );
    assert!(
        matches!(refused, Err(Failure::Unreadable(_))),
        "{refused:?}"
    );
    assert_eq!(
        (calls, id),
        (1, Some(Value::String(Text::from("EXP1")))),
        "the stop went out and the start was recorded before the refusal"
    );
    let (bound, calls, _) = run(
        |episode| {
            episode
                .section
                .remove("start_token")
                .expect("the token is no owned key");
        },
        r#"[{"id": "EXP9", "state": {"status": "running"}}]"#,
    );
    assert_eq!(
        (bound, calls),
        (Ok(Some(Text::from("EXP9"))), 1),
        "an absent token matches an absent request tag"
    );
}

/// The deletion's acknowledgement.
const DELETED: &str = r#"{"experimentTemplate": {"id": "EXT1"}}"#;

fn verbs(words: &[&str]) -> Vec<OsString> {
    words.iter().map(OsString::from).collect()
}

/// What a deletion left: its result, the verbs of the calls that reached the plane, the words of
/// each stop, the section, the episode's template, whether it holds the template as gone, and the
/// signal still stored.
struct Left {
    outcome: Result<(), Failure>,
    verbs: Vec<OsString>,
    stops: Vec<Vec<OsString>>,
    section: crate::fis_controller::Section,
    template_id: Option<Text>,
    template_gone: bool,
    pending: Option<Signal>,
}

/// Deletes `EXT1` from an episode `before` changed, over `replies`: the clock fails at the reading
/// after the call numbered `fail_after`, a signal is delivered once the call numbered `interrupt`
/// is logged, before any call where it is zero, and `armed` arms the record.
fn deleting(
    before: impl FnOnce(&mut Episode<'_, Unstarted>),
    replies: &[&str],
    fail_after: Option<usize>,
    interrupt: Option<usize>,
    armed: bool,
) -> Left {
    with_episode(
        |episode| {
            episode.template_id = Some(Text::from("EXT1"));
            before(episode);
        },
        |episode| {
            let delivered: &'static Delivered = Box::leak(Box::new(Delivered::new()));
            let mut plane = plane(replies);
            plane.fail_after = fail_after;
            plane.interrupt = interrupt.map(|after| (after, delivered));
            if interrupt == Some(0) {
                delivered.deliver(Signal::Terminate);
            }
            let mut record = Record::new(delivered);
            if armed {
                record.arm();
            }
            let outcome = episode.delete_template(&mut plane, &mut record);
            Left {
                outcome,
                verbs: plane.log.iter().map(|words| words[1].clone()).collect(),
                stops: plane
                    .log
                    .iter()
                    .filter(|words| words[1] == "stop-experiment")
                    .cloned()
                    .collect(),
                section: episode.section.clone(),
                template_id: episode.template_id.clone(),
                template_gone: episode.template_gone,
                pending: record.pending(),
            }
        },
    )
}

/// A listing deadline that is no finite number is refused before the section's `experiment_pages`
/// is written, a call is made or a sleep is taken; a finite deadline lists the page.
#[test]
fn a_listing_deadline_that_is_no_finite_number_is_refused_before_any_change() {
    for deadline in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let (calls, sleeps) = on_clock(
            |_| {},
            &[],
            &[],
            |episode, plane, record| {
                let listed =
                    episode.template_experiments(plane, record, &Text::from("EXT1"), deadline);
                assert!(
                    matches!(listed, Err(Failure::Refused(_))),
                    "{deadline}: {listed:?}"
                );
                assert_eq!(episode.section.get("experiment_pages"), None, "{deadline}");
            },
        );
        assert_eq!((calls.len(), sleeps.len()), (0, 0), "{deadline}");
    }
    let (calls, _) = on_clock(
        |_| {},
        &[],
        &[r#"{"experiments": []}"#],
        |episode, plane, record| {
            let listed = episode
                .template_experiments(plane, record, &Text::from("EXT1"), 1003.0)
                .expect("the listing is read");
            assert_eq!(listed.incomplete(), None);
            assert_eq!(episode.section.get("experiment_pages"), Some(&value("1")));
        },
    );
    assert_eq!(
        calls,
        verbs(&["list-experiments"]),
        "a finite deadline lists"
    );
}

/// An effect timeout whose whole number passes the largest float is refused before any clock
/// reading or call, with the template held; the contract's 2 s timeout sends the deletion.
#[test]
fn an_effect_timeout_past_the_largest_float_is_refused_before_any_call() {
    let huge = format!("1{}", "0".repeat(400));
    let (outcome, calls, held) = with_contract(
        &huge,
        |episode| episode.template_id = Some(Text::from("EXT1")),
        |episode| {
            let mut plane = plane(&[]);
            let quiet = Delivered::new();
            let mut record = Record::new(&quiet);
            let outcome = episode.delete_template(&mut plane, &mut record);
            (outcome, plane.log.len(), episode.template_id.clone())
        },
    );
    assert!(matches!(outcome, Err(Failure::Refused(_))), "{outcome:?}");
    assert_eq!((calls, held), (0, Some(Text::from("EXT1"))));
    let control = deleting(
        |_| {},
        &[DELETED, r#"{"experiments": []}"#],
        None,
        None,
        false,
    );
    assert_eq!(
        control.verbs,
        verbs(&["delete-experiment-template", "list-experiments"])
    );
}

/// An error behind a confirmed deletion leaves the template gone and records the listing in doubt
/// before it returns: a failed reading before the first page, a failed reading after a page that
/// continues, and a signal an armed record raises at the listing's first call. A signal stored
/// before the deletion under an armed record sends nothing and leaves the template held, with no
/// doubt of a listing; under a disarmed record the same signal stays pending and the phase lists.
#[test]
fn an_error_behind_a_confirmed_deletion_records_the_listing_in_doubt() {
    let doubt = |left: &Left, name: &str| {
        assert!(left.template_gone && left.template_id.is_none(), "{name}");
        assert_eq!(
            left.section.get("fault_end_unconfirmed"),
            Some(&Value::Bool(true)),
            "{name}"
        );
        assert_eq!(
            left.section.get("template_experiments_unconfirmed"),
            Some(&value(
                r#""the template's experiments were not listed whole before the deletion's phase failed""#
            )),
            "{name}"
        );
    };
    let before_page = deleting(|_| {}, &[DELETED], Some(1), None, false);
    assert!(
        matches!(before_page.outcome, Err(Failure::System(_))),
        "{:?}",
        before_page.outcome
    );
    assert_eq!(before_page.verbs, verbs(&["delete-experiment-template"]));
    doubt(&before_page, "a failed reading before the first page");
    let paged = r#"{"experiments": [{"id": "EXP0", "tags": {"request": "another"}}],
        "nextToken": "p2"}"#;
    let after_page = deleting(|_| {}, &[DELETED, paged], Some(2), None, false);
    assert!(
        matches!(after_page.outcome, Err(Failure::System(_))),
        "{:?}",
        after_page.outcome
    );
    assert_eq!(
        after_page.section.get("experiment_pages"),
        Some(&value("1"))
    );
    doubt(&after_page, "a failed reading after a page that continues");
    let interrupted = deleting(|_| {}, &[DELETED], None, Some(1), true);
    assert!(
        matches!(interrupted.outcome, Err(Failure::Interrupted(_))),
        "{:?}",
        interrupted.outcome
    );
    assert_eq!(interrupted.verbs, verbs(&["delete-experiment-template"]));
    doubt(&interrupted, "a signal at the listing's first call");
    let held = deleting(|_| {}, &[], None, Some(0), true);
    assert!(matches!(held.outcome, Err(Failure::Interrupted(_))));
    assert_eq!(
        (
            held.verbs.len(),
            held.template_id.clone(),
            held.template_gone
        ),
        (0, Some(Text::from("EXT1")), false)
    );
    assert_eq!(held.section.get("fault_end_unconfirmed"), None);
    let disarmed = deleting(
        |_| {},
        &[DELETED, r#"{"experiments": []}"#],
        None,
        Some(0),
        false,
    );
    disarmed.outcome.as_ref().expect("the phase goes on");
    assert_eq!(
        disarmed.verbs,
        verbs(&["delete-experiment-template", "list-experiments"])
    );
    assert_eq!(disarmed.pending, Some(Signal::Terminate));
    assert_eq!(
        disarmed.section.get("template_experiments_unconfirmed"),
        None
    );
}

/// Where another principal's experiment is to join an `unconfirmed_experiments` that is truthy and
/// no list, the deletion is refused with the member as it stood and the fault's end recorded
/// unconfirmed; with the member absent the experiment joins a new list.
#[test]
fn an_unconfirmed_experiments_that_is_no_list_is_refused_where_a_foreign_experiment_joins_it() {
    let listing = r#"{"experiments": [{"id": "EXP0", "tags": {"request": "another"}}]}"#;
    let refused = deleting(
        |episode| episode.insert("unconfirmed_experiments", value(r#""EXP9""#)),
        &[DELETED, listing],
        None,
        None,
        false,
    );
    assert!(
        matches!(refused.outcome, Err(Failure::Unreadable(_))),
        "{:?}",
        refused.outcome
    );
    let section = |key| refused.section.get(key).cloned();
    assert_eq!(
        (
            section("unconfirmed_experiments"),
            section("experiment_ids"),
            section("fault_end_unconfirmed")
        ),
        (
            Some(value(r#""EXP9""#)),
            Some(value(r#"["EXP0"]"#)),
            Some(Value::Bool(true))
        )
    );
    let joined = deleting(|_| {}, &[DELETED, listing], None, None, false);
    joined.outcome.as_ref().expect("the deletion ends");
    assert_eq!(
        joined.section.get("unconfirmed_experiments"),
        Some(&value(r#"["EXP0"]"#))
    );
}

/// A listed experiment that is running, tagged `request`.
fn running(id: &str, request: &str) -> String {
    format!(
        r#"{{"id": "{id}", "state": {{"status": "running"}}, "tags": {{"request": "{request}"}}}}"#
    )
}

/// Behind a requested start, the start under the token is the controller's own and stays out of
/// the others; the others keep their first-seen order, each once, and join behind the earlier
/// unconfirmed experiments and the bound start, each once; `experiment_ids` keeps every listed ID
/// in order.
#[test]
fn the_others_keep_their_listing_order_and_join_behind_the_earlier_unconfirmed_ones() {
    let listing = format!(
        r#"{{"experiments": [{}, {}, {}, {}, {}]}}"#,
        running("EXP7", "another"),
        running("EXP1", "start-unit"),
        running("EXP3", "another"),
        running("EXP5", "another"),
        running("EXP3", "another"),
    );
    let left = deleting(
        |episode| {
            episode.requested_ns = Some(1);
            episode.insert("unconfirmed_experiments", value(r#"["OLD", "EXP3"]"#));
        },
        &[DELETED, &listing, r#"{"experiment": {}}"#],
        None,
        None,
        false,
    );
    left.outcome.as_ref().expect("the deletion ends");
    assert_eq!(left.stops, [stop("EXP1")]);
    let section = |key| left.section.get(key).cloned();
    assert_eq!(section("experiment_id"), Some(value(r#""EXP1""#)));
    assert_eq!(
        section("experiment_ids"),
        Some(value(r#"["EXP7", "EXP1", "EXP3", "EXP5", "EXP3"]"#))
    );
    assert_eq!(
        section("unconfirmed_experiments"),
        Some(value(r#"["OLD", "EXP3", "EXP1", "EXP7", "EXP5"]"#))
    );
    assert_eq!(
        section("first_failure"),
        Some(value(
            r#""experiments ['EXP7', 'EXP3', 'EXP5'] from the template ran beside the controller's""#
        ))
    );
}

/// Behind a requested start, two listed experiments under the start's token bind no start and get
/// no stop: both join the unconfirmed experiments as others and contaminate the row. One start
/// listed twice binds none either and is recorded as another principal's experiment. One start
/// listed once is bound and stopped.
#[test]
fn a_start_listed_more_than_once_under_the_token_is_recorded_as_another_s_and_gets_no_stop() {
    let run = |ids: &[&str]| {
        let entries: Vec<String> = ids.iter().map(|id| running(id, "start-unit")).collect();
        let listing = format!(r#"{{"experiments": [{}]}}"#, entries.join(", "));
        deleting(
            |episode| episode.requested_ns = Some(1),
            &[DELETED, &listing, r#"{"experiment": {}}"#],
            None,
            None,
            false,
        )
    };
    for (ids, unconfirmed, failure) in [
        (
            &["EXP1", "EXP2"][..],
            r#"["EXP1", "EXP2"]"#,
            r#""experiments ['EXP1', 'EXP2'] from the template ran beside the controller's""#,
        ),
        (
            &["EXP1", "EXP1"][..],
            r#"["EXP1"]"#,
            r#""experiments ['EXP1'] from the template ran beside the controller's""#,
        ),
    ] {
        let left = run(ids);
        left.outcome.as_ref().expect("the deletion ends");
        assert_eq!(
            (left.stops.len(), left.section.get("experiment_id")),
            (0, None),
            "{ids:?}"
        );
        assert_eq!(
            (
                left.section.get("unconfirmed_experiments"),
                left.section.get("first_failure")
            ),
            (Some(&value(unconfirmed)), Some(&value(failure))),
            "{ids:?}"
        );
    }
    let once = run(&["EXP1"]);
    assert_eq!(once.stops, [stop("EXP1")]);
    assert_eq!(
        (
            once.section.get("experiment_id"),
            once.section.get("first_failure")
        ),
        (Some(&value(r#""EXP1""#)), Some(&Value::Null))
    );
}
