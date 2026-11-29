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

/// A clock that stands at one reading and returns from a sleep at once.
struct Still;

impl Clocks for Still {
    fn monotonic_ns(&self) -> io::Result<u64> {
        Ok(1_000_000_000_000)
    }

    fn wall(&self) -> f64 {
        0.0
    }

    fn sleep(&mut self, _: &mut Record<'_>, _: Duration) -> Result<(), Interrupted> {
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
        clock: Still,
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
/// left unconfirmed before, it joins behind it and the status is `HALTED`. Both rows of the
/// self-test's late start that set the section before the call.
#[test]
fn a_late_listed_start_is_bound_only_by_one_match_of_its_token() {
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
}

/// Where the episode holds no experiment of its own and a start was requested, the section's
/// `experiment_id`, which a discovery of the start records, is the controller's own: the deleted
/// template's listing that names it binds no late start, sends no stop and leaves nothing
/// unconfirmed. Without that member the same listing binds the start by its token and stops it.
#[test]
fn the_section_s_experiment_is_the_controller_s_own_behind_the_deletion() {
    let delete = |recorded: bool| {
        with_episode(
            |episode| {
                episode.template_id = Some(Text::from("EXT1"));
                episode.requested_ns = Some(1);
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
    };
    let verbs = |words: &[&str]| words.iter().map(OsString::from).collect::<Vec<_>>();
    assert_eq!(
        delete(true),
        (
            verbs(&["delete-experiment-template", "list-experiments"]),
            None
        )
    );
    assert_eq!(
        delete(false),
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
}
