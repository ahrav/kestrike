use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::fis_controller::{
    Case, Episode, Failure, Invocation, Judged, Judgment, Launch, Seam, Status, check_manifest,
    check_operator,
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

    fn judge(&mut self, _: &mut Record<'_>, _: &Judgment<'_>) -> Result<Judged, Interrupted> {
        Ok(Judged::Unjudged(Text::from("these cases judge nothing")))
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
        profiles_sha256: None,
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
    let listed = || verbs(&["delete-experiment-template", "list-experiments"]);
    let own = deleted(true, Some(1));
    assert_eq!(
        (own.verbs, own.unconfirmed, own.flag),
        (listed(), None, None)
    );
    let bound = deleted(false, Some(1));
    assert_eq!(
        (bound.verbs, bound.unconfirmed, bound.flag),
        (
            verbs(&[
                "delete-experiment-template",
                "list-experiments",
                "stop-experiment"
            ]),
            Some(value(r#"["EXP1"]"#)),
            Some(Value::Bool(true))
        ),
        "with no recorded experiment the listed start is bound and stopped"
    );
    let other = deleted(false, None);
    assert_eq!(
        (other.verbs, other.unconfirmed, other.flag),
        (
            listed(),
            Some(value(r#"["EXP1"]"#)),
            Some(Value::Bool(true))
        ),
        "with no start requested the listed experiment is another principal's and is not stopped"
    );
    let started = deleted_from(Some("EXP1"), false, Some(1));
    assert_eq!(
        (started.verbs, started.unconfirmed, started.flag),
        (listed(), None, None),
        "the experiment the episode started is its own, with none recorded in the section"
    );
}

struct Verbs {
    verbs: Vec<OsString>,
    unconfirmed: Option<Value>,
    flag: Option<Value>,
}

/// Deletes `EXT1` from an episode whose start was requested at `requested`, with `EXP1` recorded
/// as its experiment where `recorded`, over a listing of `EXP1` live under the start's token.
fn deleted(recorded: bool, requested: Option<u64>) -> Verbs {
    deleted_from(None, recorded, requested)
}

/// [`deleted`] from an episode that holds `started` as the experiment it started.
fn deleted_from(started: Option<&str>, recorded: bool, requested: Option<u64>) -> Verbs {
    let listing = format!(r#"{{"experiments": [{}]}}"#, running("EXP1", "start-unit"));
    let left = deleting(
        |episode| {
            episode.requested_ns = requested;
            episode.experiment_id = started.map(Text::from);
            if recorded {
                episode.insert("experiment_id", Value::String(Text::from("EXP1")));
            }
        },
        &[DELETED, &listing, r#"{"experiment": {}}"#],
        None,
        None,
        false,
    );
    left.outcome.as_ref().expect("the deletion ends");
    Verbs {
        verbs: left.verbs,
        unconfirmed: left.section.get("unconfirmed_experiments").cloned(),
        flag: left.section.get("fault_end_unconfirmed").cloned(),
    }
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
        let mut plane = plane(replies);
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
        &[
            "null",
            r#"{"experimentTemplates": [{"id": "EXT0"}, {"id": "EXT1"}, {"id": "EXT2"}]}"#,
        ],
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
            (bound, plane.log, episode.section.clone())
        })
    };
    let untouched = with_episode(|_| {}, |episode| episode.section.clone());
    let live = running("EXP1", "start-unit");
    for listing in [
        r#"[{"state": {"status": "running"}}]"#.to_owned(),
        r#"[{"id": "EXP1", "state": "running", "tags": {"request": "start-unit"}}]"#.to_owned(),
        r#"[{"id": "EXP1", "state": {"status": "running"}, "tags": "start-unit"}]"#.to_owned(),
        format!(r#"[{live}, {{"id": 5}}]"#),
    ] {
        let (refused, log, section) = run(|_| {}, &listing);
        assert!(
            matches!(refused, Err(Failure::Unreadable(_))),
            "{listing}: {refused:?}"
        );
        assert!(log.is_empty(), "{listing}: no stop");
        assert_eq!(section, untouched, "{listing}: the refusal changes nothing");
    }
    let live = format!("[{live}]");
    let (bound, log, _) = run(
        |episode| episode.insert("unconfirmed_experiments", Value::Null),
        &live,
    );
    assert_eq!(
        (bound, log),
        (Ok(Some(Text::from("EXP1"))), vec![stop("EXP1")])
    );
    let refusals: [fn(&mut Episode<'_, Unstarted>); 2] = [
        |episode| episode.insert("unconfirmed_experiments", value(r#""EXP0""#)),
        |episode| episode.insert("unconfirmed_experiments", value(r#""EXP1 EXP2""#)),
    ];
    for before in refusals {
        let (refused, log, section) = run(before, &live);
        assert!(
            matches!(refused, Err(Failure::Unreadable(_))),
            "{refused:?}"
        );
        assert_eq!(log, [stop("EXP1")], "the stop went out before the refusal");
        let member = |key| section.get(key).cloned();
        assert_eq!(
            (
                member("experiment_id"),
                member("status"),
                member("abort"),
                member("fault_end_unconfirmed"),
            ),
            (
                Some(value(r#""EXP1""#)),
                Some(value(r#""HALTED""#)),
                Some(value(r#""issued""#)),
                Some(Value::Bool(true)),
            )
        );
        let stood = with_episode(before, |episode| {
            episode.section.get("unconfirmed_experiments").cloned()
        });
        assert_eq!(
            member("unconfirmed_experiments"),
            stood,
            "the member stands as it was"
        );
    }
    let (bound, log, _) = run(
        |episode| {
            episode
                .section
                .remove("start_token")
                .expect("the token is no owned key");
        },
        r#"[{"id": "EXP9", "state": {"status": "running"}}]"#,
    );
    assert_eq!(
        (bound, log),
        (Ok(Some(Text::from("EXP9"))), vec![stop("EXP9")]),
        "an absent token matches an absent request tag"
    );
    let (bound, log, _) = run(
        |episode| episode.insert("start_token", Value::Null),
        r#"[{"id": "EXP8", "state": {"status": "running"}, "tags": {"request": null}}]"#,
    );
    assert_eq!(
        (bound, log),
        (Ok(Some(Text::from("EXP8"))), vec![stop("EXP8")]),
        "a null token matches a null request tag"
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
    sleeps: Vec<Duration>,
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
    deleting_on(before, &[], replies, fail_after, interrupt, armed)
}

fn deleting_on(
    before: impl FnOnce(&mut Episode<'_, Unstarted>),
    readings: &[u64],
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
            plane.clock.readings = RefCell::new(readings.iter().copied().collect());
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
                sleeps: plane.clock.sleeps,
            }
        },
    )
}

#[test]
fn a_listing_deadline_that_is_no_finite_number_is_refused_before_any_change() {
    for deadline in [f64::NAN, f64::INFINITY] {
        let (calls, sleeps) = on_clock(
            |_| {},
            &[],
            &[],
            |episode, plane, record| {
                plane.clock.fails.set(true);
                let listed =
                    episode.template_experiments(plane, record, &Text::from("EXT1"), deadline);
                assert!(
                    matches!(listed, Err(Failure::Refused(_))),
                    "{deadline}: {listed:?}"
                );
                assert!(plane.clock.fails.get(), "{deadline}: no clock reading");
                assert_eq!(episode.section.get("experiment_pages"), None, "{deadline}");
            },
        );
        assert_eq!((calls.len(), sleeps.len()), (0, 0), "{deadline}");
    }
    let (calls, sleeps) = on_clock(
        |_| {},
        &[],
        &[],
        |episode, plane, record| {
            let listed = episode
                .template_experiments(plane, record, &Text::from("EXT1"), f64::NEG_INFINITY)
                .expect("a spent deadline ends the listing");
            assert_eq!(
                listed.incomplete().map(ToString::to_string).as_deref(),
                Some("the template's experiments were not listed before the quarantine lifted")
            );
            assert_eq!(episode.section.get("experiment_pages"), Some(&value("0")));
        },
    );
    assert_eq!(
        (calls.len(), sleeps.len()),
        (0, 0),
        "negative infinity is a spent deadline"
    );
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
            plane.clock.fails.set(true);
            let quiet = Delivered::new();
            let mut record = Record::new(&quiet);
            let outcome = episode.delete_template(&mut plane, &mut record);
            assert!(plane.clock.fails.get(), "no clock reading");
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

/// An error behind a confirmed deletion returns with the template gone and the episode holding
/// none: a failed reading before the first page, a failed reading after a page that continues,
/// and a signal an armed record raises at the listing's first call. A signal stored before the
/// deletion under an armed record sends nothing and leaves the template held; under a disarmed
/// record the same signal stays pending and the phase lists.
#[test]
fn an_error_behind_a_confirmed_deletion_returns_with_the_template_gone() {
    let gone = |left: &Left, name: &str| {
        assert!(left.template_gone && left.template_id.is_none(), "{name}");
    };
    let before_page = deleting(|_| {}, &[DELETED], Some(1), None, false);
    assert!(
        matches!(before_page.outcome, Err(Failure::System(_))),
        "{:?}",
        before_page.outcome
    );
    assert_eq!(before_page.verbs, verbs(&["delete-experiment-template"]));
    gone(&before_page, "a failed reading before the first page");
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
    gone(&after_page, "a failed reading after a page that continues");
    for left in [&before_page, &after_page] {
        for key in [
            "experiment_ids",
            "unconfirmed_experiments",
            "fault_end_unconfirmed",
            "template_experiments_unconfirmed",
        ] {
            assert_eq!(left.section.get(key), None, "{key}");
        }
    }
    let interrupted = deleting(|_| {}, &[DELETED], None, Some(1), true);
    assert!(
        matches!(interrupted.outcome, Err(Failure::Interrupted(_))),
        "{:?}",
        interrupted.outcome
    );
    assert_eq!(interrupted.verbs, verbs(&["delete-experiment-template"]));
    gone(&interrupted, "a signal at the listing's first call");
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
    json::dump(&listed(id, "running", request))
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
    assert_eq!(section("template_experiments_unconfirmed"), None);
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
        assert_eq!(
            (
                left.section.get("fault_end_unconfirmed"),
                left.section.get("verdict")
            ),
            (Some(&Value::Bool(true)), Some(&value(r#""INCONCLUSIVE""#))),
            "{ids:?}"
        );
    }
    let once = run(&["EXP1"]);
    once.outcome.as_ref().expect("the deletion ends");
    assert_eq!(once.stops, [stop("EXP1")]);
    assert_eq!(
        once.section.get("fault_end_unconfirmed"),
        Some(&Value::Bool(true))
    );
    assert_eq!(
        (
            once.section.get("experiment_id"),
            once.section.get("first_failure")
        ),
        (Some(&value(r#""EXP1""#)), Some(&Value::Null))
    );
}

#[test]
fn a_signal_behind_the_listing_raises_at_the_contamination_or_at_the_late_stop() {
    let member = |left: &Left, key: &str| left.section.get(key).cloned();
    let foreign = format!(r#"{{"experiments": [{}]}}"#, running("EXP0", "another"));
    let cut = deleting(|_| {}, &[DELETED, &foreign], None, Some(2), true);
    assert!(
        matches!(cut.outcome, Err(Failure::Interrupted(_))),
        "{:?}",
        cut.outcome
    );
    assert_eq!(
        (
            member(&cut, "experiment_ids"),
            member(&cut, "unconfirmed_experiments"),
            member(&cut, "fault_end_unconfirmed"),
            member(&cut, "first_failure"),
        ),
        (
            Some(value(r#"["EXP0"]"#)),
            Some(value(r#"["EXP0"]"#)),
            Some(Value::Bool(true)),
            Some(Value::Null),
        )
    );
    let kept = deleting(|_| {}, &[DELETED, &foreign], None, Some(2), false);
    kept.outcome.as_ref().expect("the phase goes on");
    assert_eq!(member(&kept, "verdict"), Some(value(r#""INCONCLUSIVE""#)));
    assert_eq!(kept.pending, Some(Signal::Terminate));

    let start = format!(r#"{{"experiments": [{}]}}"#, running("EXP1", "start-unit"));
    let requested = |episode: &mut Episode<'_, Unstarted>| episode.requested_ns = Some(1);
    let unstopped = deleting(requested, &[DELETED, &start], None, Some(2), true);
    assert!(
        matches!(unstopped.outcome, Err(Failure::Interrupted(_))),
        "{:?}",
        unstopped.outcome
    );
    assert!(unstopped.stops.is_empty(), "no stop reached the plane");
    assert_eq!(
        (
            member(&unstopped, "experiment_id"),
            member(&unstopped, "status"),
            member(&unstopped, "abort"),
            member(&unstopped, "fault_end_unconfirmed"),
        ),
        (
            Some(value(r#""EXP1""#)),
            Some(value(r#""HALTED""#)),
            Some(Value::Null),
            None,
        )
    );
    let stopped = deleting(
        requested,
        &[DELETED, &start, r#"{"experiment": {}}"#],
        None,
        Some(2),
        false,
    );
    stopped.outcome.as_ref().expect("the phase goes on");
    assert_eq!(stopped.stops, [stop("EXP1")]);
    assert_eq!(
        (
            member(&stopped, "abort"),
            member(&stopped, "fault_end_unconfirmed")
        ),
        (Some(value(r#""issued""#)), Some(Value::Bool(true)))
    );
}

#[test]
fn a_signal_at_a_retry_sleep_or_a_recorded_failure_returns_with_what_stands_before_it() {
    let member = |left: &Left, key: &str| left.section.get(key).cloned();
    let napped = deleting(|_| {}, &["null"], None, Some(1), true);
    assert!(
        matches!(napped.outcome, Err(Failure::Interrupted(_))),
        "{:?}",
        napped.outcome
    );
    assert_eq!(napped.verbs, verbs(&["delete-experiment-template"]));
    assert!(napped.sleeps.is_empty(), "the sleep raised before it slept");
    assert_eq!(
        (napped.template_id.clone(), napped.template_gone),
        (Some(Text::from("EXT1")), false)
    );
    let retried = deleting(
        |_| {},
        &["null", DELETED, r#"{"experiments": []}"#],
        None,
        Some(1),
        false,
    );
    retried.outcome.as_ref().expect("the phase goes on");
    assert_eq!(
        retried.verbs,
        verbs(&[
            "delete-experiment-template",
            "delete-experiment-template",
            "list-experiments"
        ])
    );
    assert_eq!(retried.sleeps.len(), 1);

    let past = [START, START, START + 3_000_000_000];
    let retained = deleting_on(
        |_| {},
        &past,
        &["null", r#"{"experimentTemplates": [{"id": "EXT1"}]}"#],
        None,
        Some(2),
        true,
    );
    assert!(
        matches!(retained.outcome, Err(Failure::Interrupted(_))),
        "{:?}",
        retained.outcome
    );
    assert_eq!(
        (
            member(&retained, "template_retained"),
            member(&retained, "fault_end_unconfirmed"),
            member(&retained, "first_failure"),
        ),
        (
            Some(value(r#""EXT1""#)),
            Some(Value::Bool(true)),
            Some(Value::Null)
        )
    );
    let unconfirmed = deleting_on(
        |episode| {
            episode.template_id = None;
            episode.lost_creation = Some(Text::from("template-tag"));
        },
        &past,
        &["null"],
        None,
        Some(1),
        true,
    );
    assert!(
        matches!(unconfirmed.outcome, Err(Failure::Interrupted(_))),
        "{:?}",
        unconfirmed.outcome
    );
    assert_eq!(
        (
            member(&unconfirmed, "template_unconfirmed"),
            member(&unconfirmed, "fault_end_unconfirmed"),
            member(&unconfirmed, "first_failure"),
        ),
        (
            Some(value(r#""template-tag""#)),
            Some(Value::Bool(true)),
            Some(Value::Null)
        )
    );
}

#[test]
fn a_spent_run_deadline_cuts_every_call_and_sleep_of_the_template_s_end() {
    let spent = |episode: &mut Episode<'_, Unstarted>| episode.deadlines.set_run(Some(999.0));
    let mut readings = vec![START; 8];
    readings.push(START + 4_000_000_000);
    let zero = |sleeps: &[Duration]| !sleeps.is_empty() && sleeps.iter().all(Duration::is_zero);
    let (calls, sleeps) = on_clock(
        |episode| {
            spent(episode);
            episode.template_id = Some(Text::from("EXT1"));
        },
        &readings,
        &[],
        |episode, plane, record| {
            episode
                .delete_template(plane, record)
                .expect("the deletion ends");
            assert_eq!(
                episode.section.get("template_retained"),
                Some(&value(r#""EXT1""#))
            );
        },
    );
    assert!(calls.is_empty() && zero(&sleeps), "{calls:?} {sleeps:?}");
    let (calls, _) = on_clock(
        |episode| episode.template_id = Some(Text::from("EXT1")),
        &[],
        &[DELETED, r#"{"experiments": []}"#],
        |episode, plane, record| {
            episode
                .delete_template(plane, record)
                .expect("the deletion ends");
        },
    );
    assert_eq!(
        calls,
        verbs(&["delete-experiment-template", "list-experiments"]),
        "with no run deadline the deletion reaches the plane"
    );
    let (calls, sleeps) = on_clock(
        |episode| {
            spent(episode);
            episode.lost_creation = Some(Text::from("template-tag"));
        },
        &readings,
        &[],
        |episode, plane, record| {
            episode
                .delete_template(plane, record)
                .expect("the discovery ends");
            assert_eq!(
                episode.section.get("template_unconfirmed"),
                Some(&value(r#""template-tag""#))
            );
        },
    );
    assert!(calls.is_empty() && zero(&sleeps), "{calls:?} {sleeps:?}");
    let (calls, sleeps) = on_clock(spent, &readings, &[], |episode, plane, record| {
        let listed = episode
            .template_experiments(plane, record, &Text::from("EXT1"), 1003.0)
            .expect("the listing ends");
        assert_eq!(
            listed.incomplete().map(ToString::to_string).as_deref(),
            Some("the template's experiments were not listed before the quarantine lifted")
        );
    });
    assert!(calls.is_empty() && zero(&sleeps), "{calls:?} {sleeps:?}");
    let (calls, _) = on_clock(spent, &[], &[], |episode, plane, record| {
        let live = [listed("EXP1", "running", "start-unit")];
        let bound = episode
            .late_start(plane, record, &live)
            .expect("the late start is read");
        assert_eq!(bound, Some(Text::from("EXP1")));
        assert_eq!(episode.section.get("abort"), Some(&value(r#""refused""#)));
    });
    assert!(calls.is_empty(), "the late stop reaches no plane");
}

#[derive(Debug, PartialEq)]
struct Listed {
    calls: Vec<String>,
    status: Option<Value>,
    abort: Option<Value>,
}

fn stop_listed(
    before: impl FnOnce(&mut Episode<'_, Unstarted>),
    experiments: &[Value],
    replies: Vec<Option<Value>>,
) -> Listed {
    with_episode(before, |episode| {
        let mut plane = plane(&[]);
        plane.replies = replies.into();
        let quiet = Delivered::new();
        let mut record = Record::new(&quiet);
        episode
            .stop_listed(&mut plane, &mut record, experiments)
            .expect("the listed experiments are stopped");
        let calls = plane
            .log
            .iter()
            .map(|words| words[1].to_string_lossy().into_owned())
            .collect();
        Listed {
            calls,
            status: episode.section.get("status").cloned(),
            abort: episode.section.get("abort").cloned(),
        }
    })
}

fn got(status: &str) -> Option<Value> {
    Some(value(&format!(
        r#"{{"experiment": {{"id": "EXP1", "state": {{"status": "{status}"}}}}}}"#
    )))
}

fn restored() -> Option<Value> {
    Some(value(
        r#"{"VolumeStatuses": [{"VolumeId": "vol-0123456789abcdef0", "VolumeStatus": {"Status": "ok"}}]}"#,
    ))
}

#[test]
fn a_discovered_start_keeps_a_recorded_loss_of_the_controller_as_its_status() {
    let text = |words: &str| Some(Value::String(Text::from(words)));
    let replies = || {
        vec![
            Some(value(r#"{"experiment": {}}"#)),
            got("stopped"),
            got("stopped"),
            restored(),
        ]
    };
    let own = [listed("EXP1", "running", "start-unit")];
    let lost = stop_listed(
        |episode| episode.section.set_status(Status::ControllerLost),
        &own,
        replies(),
    );
    assert_eq!(lost.status, text("CONTROLLER_LOST"));
    let failed = stop_listed(|_| {}, &own, replies());
    assert_eq!(
        failed.status,
        text("HALTED"),
        "the control arm: no loss recorded"
    );
}

#[test]
fn a_listed_entry_with_no_state_is_live_and_asked_to_stop() {
    let bare = value(r#"{"id": "EXP1", "tags": {"request": "start-unit"}}"#);
    let replies = vec![
        Some(value(r#"{"experiment": {}}"#)),
        got("stopped"),
        got("stopped"),
        restored(),
    ];
    let listed_bare = stop_listed(|_| {}, &[bare], replies);
    assert_eq!(listed_bare.calls[0], "stop-experiment");
    let ended = stop_listed(
        |_| {},
        &[listed("EXP1", "completed", "start-unit")],
        vec![got("completed"), restored()],
    );
    assert!(
        !ended.calls.iter().any(|call| call == "stop-experiment"),
        "the control arm: {:?}",
        ended.calls
    );
}

#[test]
fn a_stopping_experiment_behind_a_refused_stop_is_not_asked_again() {
    let own = [listed("EXP1", "running", "start-unit")];
    let stopping = stop_listed(
        |_| {},
        &own,
        vec![
            None,
            got("running"),
            got("stopping"),
            got("stopped"),
            restored(),
        ],
    );
    let stops = |listed: &Listed| {
        listed
            .calls
            .iter()
            .filter(|call| *call == "stop-experiment")
            .count()
    };
    assert_eq!(stops(&stopping), 1, "{:?}", stopping.calls);
    assert_eq!(stopping.abort, Some(Value::String(Text::from("refused"))));
    let running = stop_listed(
        |_| {},
        &own,
        vec![
            None,
            got("running"),
            got("running"),
            Some(value(r#"{"experiment": {}}"#)),
            got("stopped"),
            restored(),
        ],
    );
    assert_eq!(
        stops(&running),
        2,
        "the control arm asks again: {:?}",
        running.calls
    );
}

fn cleaning(
    before: impl FnOnce(&mut Episode<'_, Unstarted>),
    readings: &[u64],
    replies: &[&str],
    fails_first: bool,
    fail_after: Option<usize>,
) -> Left {
    with_episode(
        |episode| {
            episode.ran = true;
            episode.template_id = Some(Text::from("EXT1"));
            before(episode);
        },
        |episode| {
            let mut plane = plane(replies);
            plane.clock.readings = RefCell::new(readings.iter().copied().collect());
            plane.clock.fails.set(fails_first);
            plane.fail_after = fail_after;
            let quiet = Delivered::new();
            let mut record = Record::new(&quiet);
            let outcome = episode.cleanup(&mut plane, &Disk, &mut record, false);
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
                sleeps: plane.clock.sleeps,
            }
        },
    )
}

fn string(text: &str) -> Option<Value> {
    Some(Value::String(Text::from(text)))
}

const OWN_STOPPED: &str = r#"{"experiments": [{"id": "EXP1", "tags": {"request": "start-unit"},
    "state": {"status": "stopped"}}]}"#;

#[test]
fn a_failed_reconciliation_leaves_the_end_unconfirmed_for_a_start_request_or_an_experiment_id() {
    let requested = cleaning(
        |episode| {
            episode.requested_ns = Some(1);
            assert_eq!(episode.section.get("fault_end_unconfirmed"), None);
        },
        &[],
        &[DELETED, r#"{"experiments": []}"#],
        true,
        None,
    );
    let named = cleaning(
        |episode| {
            episode.experiment_id = Some(Text::from("EXP1"));
            episode.insert("abort", Value::String(Text::from("issued")));
            assert_eq!(episode.section.get("fault_end_unconfirmed"), None);
        },
        &[],
        &[DELETED, OWN_STOPPED],
        true,
        None,
    );
    for (row, left) in [
        ("a start request", &requested),
        ("an experiment ID", &named),
    ] {
        assert_eq!(left.outcome, Ok(()), "{row}");
        assert_eq!(
            left.verbs,
            verbs(&["delete-experiment-template", "list-experiments"]),
            "{row}: the template's step still runs"
        );
        let section = &left.section;
        assert_eq!(
            section.get("fault_end_unconfirmed"),
            Some(&Value::Bool(true)),
            "{row}"
        );
        assert_eq!(
            section.get("cleanup_failure").cloned(),
            string("OSError: the clock failed"),
            "{row}"
        );
        assert_eq!(
            section.get("first_failure").cloned(),
            string("cleanup failed: OSError: the clock failed"),
            "{row}"
        );
        assert_eq!(
            section.get("status").cloned(),
            string("CONTROLLER_LOST"),
            "{row}"
        );
    }
}

#[test]
fn a_reading_equal_to_the_run_deadline_leaves_the_run_uncut_and_its_stop_makes_no_call() {
    let deadline = 1_010_000_000_000;
    let at = |reading: u64, replies: &[&str]| {
        cleaning(
            |episode| {
                episode.experiment_id = Some(Text::from("EXP1"));
                episode.requested_ns = Some(1);
                episode.deadlines.set_run(Some(1010.0));
            },
            &[reading, deadline + 1_000_000],
            replies,
            false,
            None,
        )
    };
    let equal = at(deadline, &[DELETED, OWN_STOPPED]);
    assert_eq!(equal.outcome, Ok(()));
    assert_eq!(
        equal.verbs,
        verbs(&["delete-experiment-template", "list-experiments"]),
        "the stop at a reading equal to the deadline starts no call"
    );
    assert_eq!(equal.section.get("abort").cloned(), string("refused"));
    assert_eq!(
        equal.section.get("fault_end_unconfirmed"),
        Some(&Value::Bool(true))
    );
    let past = at(
        deadline + 1,
        &[r#"{"experiment": {}}"#, DELETED, OWN_STOPPED],
    );
    assert_eq!(past.outcome, Ok(()));
    assert_eq!(
        past.verbs,
        verbs(&[
            "stop-experiment",
            "delete-experiment-template",
            "list-experiments"
        ]),
        "the control arm: a reading past the deadline cuts the run and sends the stop"
    );
}

#[test]
fn a_reading_equal_to_the_discovery_window_s_end_naps_for_zero_and_lists_once_more() {
    let window = START + 2_000_000_000;
    let left = cleaning(
        |episode| episode.requested_ns = Some(1),
        &[START, START, window, window, window, window + 1],
        &[r#"{"experiments": []}"#, DELETED],
        false,
        Some(2),
    );
    assert!(
        matches!(left.outcome, Err(Failure::System(_))),
        "{:?}",
        left.outcome
    );
    assert_eq!(
        left.verbs,
        verbs(&["list-experiments", "delete-experiment-template"]),
        "the listing behind the zero-length nap has no time left and reaches no plane"
    );
    assert_eq!(left.sleeps, [Duration::ZERO]);
    assert_eq!(left.section.get("experiment_pages"), Some(&value("0")));
    assert_eq!(
        left.section.get("start_unconfirmed").cloned(),
        string("no experiment listed")
    );
}

#[test]
fn a_failure_behind_an_accepted_listed_stop_leaves_the_abort_issued_beside_the_cleanup_failure() {
    let own = r#"{"experiments": [{"id": "EXP1", "tags": {"request": "start-unit"},
        "state": {"status": "running"}}]}"#;
    let left = cleaning(
        |episode| episode.requested_ns = Some(1),
        &[],
        &[own, r#"{"experiment": {}}"#, DELETED, OWN_STOPPED],
        false,
        Some(2),
    );
    assert_eq!(left.outcome, Ok(()));
    assert_eq!(
        left.verbs,
        verbs(&[
            "list-experiments",
            "stop-experiment",
            "delete-experiment-template",
            "list-experiments"
        ])
    );
    assert_eq!(left.section.get("abort").cloned(), string("issued"));
    assert!(
        left.section.get("cleanup_failure").is_some(),
        "{:?}",
        left.section
    );
}

#[test]
fn a_recorded_loss_of_the_controller_stands_at_the_discovery_s_end() {
    let window = START + 2_000_000_000;
    let ended = |status: Status| {
        cleaning(
            |episode| {
                episode.requested_ns = Some(1);
                episode.section.set_status(status);
            },
            &[START, START, window + 1],
            &[r#"{"experiments": []}"#, DELETED, r#"{"experiments": []}"#],
            false,
            None,
        )
    };
    let lost = ended(Status::ControllerLost);
    assert_eq!(lost.outcome, Ok(()));
    assert_eq!(
        lost.section.get("status").cloned(),
        string("CONTROLLER_LOST")
    );
    assert_eq!(lost.section.get("cleanup_failure"), None);
    assert_eq!(
        lost.section.get("start_unconfirmed").cloned(),
        string("no experiment listed")
    );
    let unstarted = ended(Status::NotStarted);
    assert_eq!(
        unstarted.section.get("status").cloned(),
        string("FAILED_TO_INJECT"),
        "the control arm: an unstarted run reads failed to inject"
    );
}

#[test]
fn a_listed_entry_of_a_shape_the_listing_refuses_is_refused_before_any_change_or_call() {
    with_episode(
        |_| {},
        |episode| {
            let before = episode.section.clone();
            let mut plane = plane(&[]);
            let quiet = Delivered::new();
            let mut record = Record::new(&quiet);
            let refused = episode.stop_listed(
                &mut plane,
                &mut record,
                &[value(r#"{"id": "EXP1", "tags": "start-unit"}"#)],
            );
            assert!(
                matches!(refused, Err(Failure::Unreadable(_))),
                "{refused:?}"
            );
            assert_eq!(plane.log.len(), 0);
            assert_eq!(episode.section, before);
        },
    );
}
