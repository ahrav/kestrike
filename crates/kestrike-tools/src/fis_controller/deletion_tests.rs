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
use crate::host_stop::{Delivered, Disk, Interrupted, Record};
use crate::json::{self, Value};
use crate::temp_dir::make_temp_dir;
use crate::text::Text;

/// A clock that gives its scripted readings in order and then stands at the last, and records each
/// sleep, which returns at once.
#[derive(Default)]
struct Still {
    readings: RefCell<VecDeque<u64>>,
    last: Cell<u64>,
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
        if let Some(next) = self.readings.borrow_mut().pop_front() {
            self.last.set(next);
        }
        Ok(self.last.get())
    }

    fn wall(&self) -> f64 {
        0.0
    }

    fn sleep(&mut self, _: &mut Record<'_>, length: Duration) -> Result<(), Interrupted> {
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

/// Calls answered in order, each logged by its words.
struct Plane {
    clock: Still,
    replies: VecDeque<Option<Value>>,
    log: Vec<Vec<OsString>>,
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

/// A directory made with mode 0700 under the temporary directory, removed on drop.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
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
    let parent = std::env::temp_dir()
        .canonicalize()
        .expect("the temporary directory resolves");
    let scratch = Scratch(
        make_temp_dir("kestrike-tools-fis-late-start-", &parent).expect("the scratch is made"),
    );
    let top = top();
    let profiles = value(
        &fs::read_to_string(top.join("scripts/fis-profiles.json")).expect("the profiles read"),
    );
    let manifest = check_manifest(&profiles).expect("the checked-in profiles are admitted");
    let contract = value(
        r#"{"account": "111122223333", "region": "us-east-1", "role_arn": "arn:aws:iam::1:role/fis",
            "volumes": ["vol-0123456789abcdef0"], "attachments": {"vol-0123456789abcdef0": ["i-1"]},
            "effect_timeout_seconds": 2, "stop_alarms": []}"#,
    );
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
    let (refused, _, _) = run(
        |episode| episode.insert("unconfirmed_experiments", value(r#""EXP0""#)),
        live,
    );
    assert!(
        matches!(refused, Err(Failure::Unreadable(_))),
        "{refused:?}"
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
