//! Each case builds an [`Execution`] over a scratch directory through [`Bench`]: an opened run
//! under `artifacts`, a lane, the registry row of `the::case` and a stand-in test executable. The
//! stand-in is a `/bin/sh` script that answers the two listings from the files `listed` and
//! `ignored` with the exit codes in `listed.exit` and `ignored.exit`, and runs the case by writing
//! `out` to standard output and `err` to standard error and then sourcing `then`.

use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use super::super::entry::{Prepared, RoleHost, cases, object};
use super::super::kill::tests::{Cue, Group, fifo, kinds, parsed, until, writer};
use super::super::lane::tests::Place;
use super::super::options::Options;
use super::super::role::{Execution, Halt};
use crate::environ::Environ;
use crate::hardware_host::{Kernel, Observer, System};
use crate::hardware_run::{Host, Lane, Role};
use crate::host_stop::{Delivered, Record};
use crate::json::{Object, Value};
use crate::process::Interrupt;
use crate::test_run::{self, Request, Run};
use crate::text::Text;

pub(crate) const PASSED: &str = "running 1 test\ntest the::case ... ok\n\ntest result: ok. 1 passed; \
                                 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n";
pub(crate) const SUMMARY: &str = "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 \
                                  filtered out; finished in 0.00s";
/// The controller command that acknowledges the containment of `the::case`.
pub(crate) const CONTAINS: &str = "/bin/sh -c 'echo contained the::case'";

/// The owned parts an [`Execution`] borrows: the scratch directory with its custody directory,
/// process table, boot identity and observer directory, the role's options, and the environment
/// of the run's own children.
pub(crate) struct Bench {
    pub(crate) place: Place,
    pub(crate) args: Options,
    pub(crate) interrupt: Interrupt,
    pub(crate) cue: Cue,
    kernel: Kernel,
    ambient: Environ,
    manifest: Object,
}

impl Bench {
    /// `profile` is the profile `host-pair`, whose role `owner` the execution runs on the platform
    /// row `row`.
    pub(crate) fn new(label: &str, profile: Object) -> Self {
        let place = Place::new(label);
        let root = place.scratch.0.clone();
        let plain = root.to_str().is_some_and(|root| !root.contains('\''));
        assert!(
            plain,
            "{} holds an apostrophe or is no UTF-8",
            root.display()
        );
        let exe = format!(
            "#!/bin/sh\nif [ \"$1\" = --list ]; then\n    if [ \"$3\" = --ignored ]; then name=ignored; \
             else name=listed; fi\n    /usr/bin/cat '{0}/'\"$name\"\n    read -r code < \
             '{0}/'\"$name\"'.exit'\n    exit \"$code\"\nfi\n/usr/bin/cat '{0}/out'\n/usr/bin/cat \
             '{0}/err' >&2\n. '{0}/then'\n",
            root.display()
        );
        crate::fixtures::tests::script(&root.join("exe"), &exe);
        for (name, text) in [
            ("listed", "the::case: test\n"),
            ("listed.exit", "0\n"),
            ("ignored", "the::case: test\n"),
            ("ignored.exit", "0\n"),
            ("out", PASSED),
            ("err", ""),
            ("then", "exit 0\n"),
        ] {
            fs::write(root.join(name), text).expect("the stand-in's file is written");
        }
        let mut manifest = parsed(r#"{"platforms":{"row":{}},"profiles":{}}"#);
        if let Some(Value::Object(profiles)) = manifest.get_mut("profiles") {
            profiles.insert("host-pair", Value::Object(profile));
        }
        let args = Options {
            manifest: root.join("manifest.json"),
            artifacts: root.join("artifacts"),
            custody: place.custody.clone(),
            cargo: "cargo".into(),
            platform: Some(Text::from("row")),
            profile: Text::from("host-pair"),
            role: Text::from("owner"),
            episode: "e1".into(),
            observer: place.observer.clone().into_os_string(),
            controller: None,
            environment: None,
            controller_seconds: 30.0,
            run_id: Some(Text::from("ci-7")),
        };
        let ambient = vec![
            ("PATH".into(), "/usr/bin:/bin".into()),
            (
                "GIT_DIR".into(),
                root.join("no-repository").into_os_string(),
            ),
        ];
        Self {
            cue: Cue::new(root.join("cue")),
            kernel: Kernel::new(std::array::from_fn(|_| Text::new()), Text::new(), 0, [0, 0]),
            interrupt: Interrupt::new(),
            place,
            args,
            ambient,
            manifest,
        }
    }

    pub(crate) fn at(&self, name: &str) -> PathBuf {
        self.place.scratch.0.join(name)
    }

    pub(crate) fn root(&self) -> &str {
        self.place
            .scratch
            .0
            .to_str()
            .expect("the scratch path is UTF-8")
    }

    pub(crate) fn set(&self, name: &str, text: &str) {
        fs::write(self.at(name), text).expect("the file is written");
    }

    pub(crate) fn host(&self) -> RoleHost<'_> {
        RoleHost {
            proc_root: &self.place.proc,
            sys_root: &self.place.proc,
            kernel: &self.kernel,
            boot: &self.place.boot,
        }
    }

    /// `execution` opens the run and makes the role's lane over the process table `table`. The
    /// case's environment is `PATH` and `environment`, with each `{root}` of a value read as the
    /// scratch directory's path.
    pub(crate) fn execution<'a>(
        &'a self,
        host: &'a RoleHost<'a>,
        environment: &[(&str, &str)],
        table: &Path,
    ) -> Execution<'a> {
        let request = Request {
            test: Text::from("owner"),
            package: Text::from("kestrike"),
            cargo: "cargo".into(),
            artifacts: self.args.artifacts.clone(),
            run_id: self.args.run_id.clone(),
            lane: "hardware-host-pair-owner".to_owned(),
        };
        let mut given: Environ = vec![("PATH".into(), "/usr/bin:/bin".into())];
        for (name, value) in environment {
            given.push(((*name).into(), value.replace("{root}", self.root()).into()));
        }
        let receipt = parsed(
            r#"{"hardware":{"cases":[],"first_failure":null,
            "platform":{"row":"row","envelope":{"devices":{"0000:00:1e.0":"0x1d0f:0x8061"}}}}}"#,
        );
        let observer = |role: &str| {
            Observer::new(
                self.place.observer.as_os_str(),
                OsStr::new("e1"),
                Text::from("host-pair"),
                Text::from(role),
                Duration::from_secs(5),
            )
        };
        let prepared = Prepared {
            wait: 5.0,
            environment: given,
            run: Run::new(request, &self.interrupt, &self.ambient),
            run_artifacts: self.args.artifacts.clone(),
            run_environ: &self.ambient,
            observer: observer("owner"),
            receipt,
            manifest: self.manifest.clone(),
        };
        let mut execution = Execution::new(&self.args, host, prepared, &self.interrupt);
        let facts = test_run::Host {
            uname: Text::from("uname"),
            cpu: Text::from("cpu"),
        };
        let opened = execution.prepared.run.open(&Text::from("local-1-2"), facts);
        assert!(opened.is_ok(), "{opened:?}");
        execution.rows = parsed(r#"{"the::case":{"cause":"a cause"}}"#);
        let role = Role::new(
            OsStr::new("e1"),
            Text::from("host-pair"),
            Text::from("owner"),
            execution.role(),
        );
        let places = Host {
            custody: &self.place.custody,
            boot: &self.place.boot,
            observer: self.place.observer.as_os_str(),
        };
        let lane =
            role.and_then(|role| Lane::new_over(&places, table, role, &self.interrupt, System));
        match lane {
            Ok(lane) => execution.lane = Some(lane),
            Err(error) => panic!("the lane is made: {error}"),
        }
        execution
    }
}

/// `profile` copies `role` into `owner` and sets `owner.cases` to a single case. Members of `case`
/// override defaults including the ID `the::case`, one expected test, empty inputs and witnesses,
/// a 60 s deadline, and a 20 s grace period.
pub(crate) fn profile(role: &str, case: &str) -> Object {
    let mut declared = parsed(
        r#"{"id":"the::case","expected":1,"inputs":[],"deadline":60,"grace":20,"witnesses":[],
        "restoration":"none","closes_on_sigterm":false}"#,
    );
    for (name, value) in parsed(case).iter() {
        declared.insert(name.clone(), value.clone());
    }
    let mut owner = parsed(role);
    owner.insert("cases", Value::Array(vec![Value::Object(declared)]));
    let mut roles = Object::new();
    roles.insert("owner", Value::Object(owner));
    let mut profile = Object::new();
    profile.insert("roles", Value::Object(roles));
    profile
}

/// What one call of `run_case` left: the halt's code, the role's first failure, the case's entry,
/// the lane's held rows, the custody directory's entries, the kinds of the observer log's events
/// and the scratch directory's path.
pub(crate) struct Ran {
    pub(crate) halt: Option<u8>,
    pub(crate) failure: Option<String>,
    pub(crate) entry: Object,
    pub(crate) held: Vec<(u32, Text)>,
    pub(crate) markers: Vec<String>,
    pub(crate) kinds: Vec<String>,
    pub(crate) root: String,
}

impl Ran {
    pub(crate) fn failed(&self, sentence: &str) {
        assert_eq!(self.halt, None, "{:?}", self.failure);
        let sentence = sentence.replace("{root}", &self.root);
        assert_eq!(self.failure.as_deref(), Some(sentence.as_str()));
    }

    pub(crate) fn get(&self, name: &str) -> Value {
        self.entry.get(name).cloned().unwrap_or(Value::Null)
    }

    pub(crate) fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .entry
            .iter()
            .map(|(name, _)| name.to_string())
            .collect();
        names.sort();
        names
    }
}

/// `run` calls `run_case` on the role's first case, records the lane's held rows, and ends each
/// held group whose ID is nonzero.
pub(crate) fn run(execution: &mut Execution<'_>, bench: &Bench) -> Ran {
    let case = object(&cases(execution.role())[0]).clone();
    let ran = execution.run_case(&bench.at("exe"), &case);
    let held = match &execution.lane {
        Some(lane) => lane.held().to_vec(),
        None => Vec::new(),
    };
    let _groups: Vec<Group> = held
        .iter()
        .filter(|(group, _)| *group != 0)
        .map(|(group, _)| Group(*group))
        .collect();
    let entry = match execution.section().get("cases") {
        Some(Value::Array(entries)) => match entries.as_slice() {
            [Value::Object(entry)] => entry.clone(),
            other => panic!("the section holds one entry, not {other:?}"),
        },
        other => panic!("the section holds its cases, not {other:?}"),
    };
    Ran {
        halt: ran.err().map(|Halt(code)| code),
        failure: execution.first_failure().map(ToString::to_string),
        entry,
        held,
        markers: bench.place.markers(),
        kinds: kinds(&bench.place.observer),
        root: bench.root().to_owned(),
    }
}

pub(crate) fn went(
    label: &str,
    profile: Object,
    environment: &[(&str, &str)],
    arrange: impl FnOnce(&mut Bench),
) -> Ran {
    let mut bench = Bench::new(label, profile);
    arrange(&mut bench);
    let host = bench.host();
    let mut execution = bench.execution(&host, environment, Path::new("/proc"));
    run(&mut execution, &bench)
}

fn plain() -> Object {
    profile("{}", "{}")
}

fn integer(value: i64) -> Value {
    super::integer(value)
}

fn text(value: &str) -> Value {
    Value::String(Text::from(value))
}

#[test]
fn a_case_that_passes_fails_nothing_and_records_each_member_of_its_entry() {
    let ran = went("case-passes", plain(), &[], |_| {});
    assert_eq!((ran.halt, ran.failure.as_deref()), (None, None));
    let names = [
        "command",
        "end",
        "executed",
        "exit",
        "expected",
        "id",
        "ignored",
        "inputs",
        "listed",
        "mappings",
        "mappings_after",
        "missing_witnesses",
        "registry_cause",
        "restoration",
        "seconds",
        "start",
        "summary",
        "witness_counts",
        "closed",
    ];
    let mut names = names.map(str::to_owned).to_vec();
    names.sort();
    assert_eq!(ran.names(), names);
    let exe = format!("{}/exe", ran.root);
    let command = [
        &exe,
        "--exact",
        "the::case",
        "--test-threads=1",
        "--ignored",
        "--nocapture",
    ];
    assert_eq!(ran.get("command"), Value::Array(command.map(text).to_vec()));
    for (name, value) in [
        ("id", text("the::case")),
        ("expected", integer(1)),
        ("restoration", text("none")),
        ("registry_cause", text("a cause")),
        ("listed", integer(1)),
        ("ignored", integer(1)),
        ("inputs", Value::Object(Object::new())),
        ("mappings", Value::Null),
        ("mappings_after", Value::Null),
        ("exit", integer(0)),
        ("summary", Value::Array(vec![text(SUMMARY)])),
        ("executed", integer(1)),
        ("witness_counts", Value::Object(Object::new())),
        ("missing_witnesses", Value::Array(Vec::new())),
        ("closed", Value::Null),
    ] {
        assert_eq!(ran.get(name), value, "{name}");
    }
    assert_eq!(ran.kinds, ["start", "exit"]);
    assert!(
        ran.held.is_empty() && ran.markers.is_empty(),
        "{:?}",
        ran.markers
    );
}

fn unstarted(ran: &Ran, sentence: &str) {
    ran.failed(sentence);
    assert!(ran.kinds.is_empty(), "{:?}", ran.kinds);
    assert_eq!(ran.get("command"), Value::Null);
}

#[test]
fn a_listing_that_counts_another_number_than_the_declared_one_fails_the_case_unstarted() {
    for (name, lines, code, counts, sentence) in [
        (
            "ignored",
            "other::case: test\n",
            "0",
            (1, 0),
            "the::case listed 1 and ignored 0, declared 1",
        ),
        (
            "listed",
            "the::case: test\n",
            "1",
            (-1, 1),
            "the::case listed -1 and ignored 1, declared 1",
        ),
        (
            "listed",
            "the::case: test\nthe::case: test\nthe::case: bench\n",
            "0",
            (2, 1),
            "the::case listed 2 and ignored 1, declared 1",
        ),
    ] {
        let ran = went("case-listings", plain(), &[], |bench| {
            bench.set(name, lines);
            bench.set(&format!("{name}.exit"), code);
        });
        unstarted(&ran, sentence);
        assert_eq!(ran.get("listed"), integer(counts.0), "{sentence}");
        assert_eq!(ran.get("ignored"), integer(counts.1), "{sentence}");
    }
}

#[test]
fn an_input_the_environment_lacks_fails_the_case_unstarted() {
    let inputs = r#"{"inputs":["KESTRIKE_PEER","KESTRIKE_OTHER"]}"#;
    let lacking = went(
        "case-inputs",
        profile("{}", inputs),
        &[("KESTRIKE_PEER", "a")],
        |_| {},
    );
    unstarted(&lacking, "the::case lacks inputs ['KESTRIKE_OTHER']");
    let given = [("KESTRIKE_PEER", "a"), ("KESTRIKE_OTHER", "b")];
    let ran = went("case-inputs", profile("{}", inputs), &given, |_| {});
    assert_eq!((ran.halt, ran.failure.as_deref()), (None, None));
    let recorded = parsed(r#"{"KESTRIKE_OTHER":"b","KESTRIKE_PEER":"a"}"#);
    assert_eq!(ran.get("inputs"), Value::Object(recorded));
}

fn evidenced() -> Object {
    let mut profile = plain();
    profile.insert("evidence", text("KESTRIKE_ABRUPT_DEATH_EVIDENCE"));
    profile
}

#[test]
fn a_profile_s_evidence_gate_runs_a_case_only_with_a_regular_file_and_records_its_digest() {
    let unrun = "no abrupt-death evidence named by KESTRIKE_ABRUPT_DEATH_EVIDENCE";
    let named = |path: &'static str| [("KESTRIKE_ABRUPT_DEATH_EVIDENCE", path)];
    let none = went("case-evidence", evidenced(), &[], |_| {});
    let directory = went("case-evidence", evidenced(), &named("{root}"), |_| {});
    let pipe = went(
        "case-evidence",
        evidenced(),
        &named("{root}/pipe"),
        |bench| {
            fifo(&bench.at("pipe"));
        },
    );
    for ran in [&none, &directory, &pipe] {
        unstarted(ran, &format!("the::case unrun: {unrun}"));
        assert_eq!(ran.get("unrun"), text(unrun));
        assert_eq!(ran.get("evidence"), Value::Null);
    }
    let ran = went(
        "case-evidence",
        evidenced(),
        &named("{root}/evidence"),
        |bench| {
            bench.set("evidence", "the owner died\n");
        },
    );
    assert_eq!((ran.halt, ran.failure.as_deref()), (None, None));
    let digest = crate::python::hexdigest(b"the owner died\n");
    let recorded = parsed(&format!(
        r#"{{"path":"{}/evidence","sha256":"{digest}"}}"#,
        ran.root
    ));
    assert_eq!(ran.get("evidence"), Value::Object(recorded));
}

#[test]
fn a_regular_evidence_file_that_does_not_open_ends_the_role_as_a_fault() {
    let mut opens = false;
    let ran = went(
        "case-evidence-closed",
        evidenced(),
        &[("KESTRIKE_ABRUPT_DEATH_EVIDENCE", "{root}/evidence")],
        |bench| {
            bench.set("evidence", "the owner died\n");
            let none = fs::Permissions::from_mode(0o000);
            fs::set_permissions(bench.at("evidence"), none).expect("the mode is set");
            opens = fs::File::open(bench.at("evidence")).is_ok();
        },
    );
    if opens {
        // This process opens a file of mode 000, as the superuser does, so the gate reads it.
        assert_eq!((ran.halt, ran.failure.as_deref()), (None, None));
        return;
    }
    assert_eq!(ran.halt, Some(2));
    let failure = ran.failure.as_deref().unwrap_or_default();
    let cannot = format!("the evidence file '{}/evidence' cannot be read: ", ran.root);
    assert!(failure.starts_with(&cannot), "{failure}");
    assert_eq!(ran.get("unrun"), Value::Null);
    assert!(ran.kinds.is_empty(), "{:?}", ran.kinds);
}

#[test]
fn a_channel_case_with_no_controller_is_unrun() {
    let inputs = r#"{"inputs":["KESTRIKE_CONTROLLER_REQUESTS","KESTRIKE_CONTROLLER_ACKS"]}"#;
    let unrun = "no containment controller to fence the endpoint and contain the device and host";
    for controller in [None, Some("")] {
        let ran = went("case-channel", profile("{}", inputs), &[], |bench| {
            bench.args.controller = controller.map(Text::from);
        });
        unstarted(&ran, &format!("the::case unrun: {unrun}"));
        assert_eq!(ran.get("unrun"), text(unrun));
    }
}

#[test]
fn a_path_input_that_is_relative_fails_the_case_unstarted() {
    for (name, value) in [
        ("KESTRIKE_MAPPINGS", "relative/mappings"),
        ("KESTRIKE_RELEASE_STATE_DIR", ""),
    ] {
        let inputs = format!(r#"{{"inputs":["{name}"]}}"#);
        let ran = went(
            "case-relative",
            profile("{}", &inputs),
            &[(name, value)],
            |_| {},
        );
        let sentence =
            format!("the::case names a relative {name} '{value}'; the lane takes an absolute path");
        unstarted(&ran, &sentence);
        assert_eq!(ran.get("inputs"), Value::Null);
    }
}

const MAPPED: &str = r#"{"inputs":["KESTRIKE_MAPPINGS"]}"#;

fn mapped(lines: Option<&str>) -> Ran {
    let named = [("KESTRIKE_MAPPINGS", "{root}/mappings")];
    went("case-mappings", profile("{}", MAPPED), &named, |bench| {
        if let Some(lines) = lines {
            bench.set("mappings", lines);
        }
    })
}

#[test]
fn a_mappings_file_that_is_absent_or_of_another_format_fails_the_case_unstarted() {
    let absent = mapped(None);
    let sentence = "the::case names no readable mappings file of format 4 at '{root}/mappings'";
    unstarted(&absent, sentence);
    assert_eq!(absent.get("mappings"), Value::Null);
    let older = mapped(Some("format=3\nnvme.bdf=0000:00:1e.0\n"));
    unstarted(&older, sentence);
    let Value::Object(facts) = older.get("mappings") else {
        panic!("the file's facts are recorded: {:?}", older.entry);
    };
    assert_eq!(facts.get("format"), Some(&text("3")));
    let inputs = r#"{"inputs":["KESTRIKE_RELEASE_STATE_DIR"]}"#;
    let named = [("KESTRIKE_RELEASE_STATE_DIR", "{root}/state")];
    let state = went("case-mappings", profile("{}", inputs), &named, |_| {});
    let sentence =
        "the::case names no readable mappings file of format 4 at '{root}/state/mappings'";
    unstarted(&state, sentence);
}

#[test]
fn a_mappings_file_runs_its_case_only_where_it_binds_functions_of_the_platform_row() {
    let none = mapped(Some("format=4\n"));
    unstarted(
        &none,
        "the::case records no PCI function its mappings file binds: []",
    );
    let outside = mapped(Some("format=4\nnvme.bdf=0000:00:1f.0\n"));
    unstarted(
        &outside,
        "the::case binds PCI functions ['0000:00:1f.0'] outside platform row row's envelope \
         devices ['0000:00:1e.0']",
    );
    let lines = "format=4\nnvme.bdf=0000:00:1e.0\nnvme.volume=vol-1\n";
    let ran = mapped(Some(lines));
    assert_eq!((ran.halt, ran.failure.as_deref()), (None, None));
    let digest = crate::python::hexdigest(lines.as_bytes());
    let facts = parsed(&format!(
        r#"{{"path":"{}/mappings","sha256":"{digest}","format":"4",
        "functions":["0000:00:1e.0"],"volume":"vol-1","address":null}}"#,
        ran.root
    ));
    assert_eq!(ran.get("mappings"), Value::Object(facts));
    assert_eq!(ran.get("mappings_after"), text(&digest));
}

#[test]
fn an_input_that_differs_from_the_role_s_declared_value_fails_the_case_unstarted() {
    let declared = || profile(r#"{"env":{"KESTRIKE_X":"1"}}"#, "{}");
    let other = went("case-differs", declared(), &[("KESTRIKE_X", "2")], |_| {});
    unstarted(
        &other,
        "the::case inputs {'KESTRIKE_X': '2'} differ from the role's declared {'KESTRIKE_X': '1'}",
    );
    let absent = went("case-differs", declared(), &[], |_| {});
    unstarted(
        &absent,
        "the::case inputs {'KESTRIKE_X': None} differ from the role's declared {'KESTRIKE_X': '1'}",
    );
}

#[test]
fn a_case_s_environment_holds_its_inputs_and_the_episode_and_no_other_lane_variable() {
    let bench = Bench::new(
        "case-environment",
        profile(r#"{"env":{"KESTRIKE_X":"1"}}"#, "{}"),
    );
    let then = format!("/usr/bin/env > '{}/seen'\nexit 0\n", bench.root());
    bench.set("then", &then);
    let host = bench.host();
    let given = [
        ("KESTRIKE_X", "1"),
        ("KESTRIKE_UNDECLARED", "ambient"),
        ("KESTRIKE_EPISODE", "ambient"),
        ("RUNNER_TRACKING_ID", "job"),
        ("OTHER", "kept"),
    ];
    let mut execution = bench.execution(&host, &given, Path::new("/proc"));
    let ran = run(&mut execution, &bench);
    assert_eq!((ran.halt, ran.failure.as_deref()), (None, None));
    let seen = fs::read_to_string(bench.at("seen")).expect("the case wrote its environment");
    let mut seen: Vec<&str> = seen
        .lines()
        .filter(|line| {
            !line.starts_with("PWD=") && !line.starts_with("SHLVL=") && !line.starts_with("_=")
        })
        .collect();
    seen.sort_unstable();
    let wanted = [
        "KESTRIKE_EPISODE=e1",
        "KESTRIKE_X=1",
        "OTHER=kept",
        "PATH=/usr/bin:/bin",
    ];
    assert_eq!(seen, wanted);
    assert_eq!(
        ran.get("inputs"),
        Value::Object(parsed(r#"{"KESTRIKE_X":"1"}"#))
    );
}

/// `publish` appends an event of `kind` for `role` to the bench's observer log using profile
/// `host-pair` and episode `e1`.
pub(crate) fn publish(bench: &Bench, role: &str, kind: &str) {
    let observer = Observer::new(
        bench.place.observer.as_os_str(),
        OsStr::new("e1"),
        Text::from("host-pair"),
        Text::from(role),
        Duration::from_secs(5),
    );
    let delivered = Delivered::new();
    let appended = observer.append(
        &mut System,
        &mut Record::new(&delivered),
        kind,
        Object::new(),
    );
    assert!(appended.is_ok(), "{appended:?}");
}

pub(crate) fn log(bench: &Bench) -> PathBuf {
    bench.place.observer.join("e1.jsonl")
}

/// `locked` returns the observer log, created where it is absent, under an exclusive lock of the
/// returned file. A competing observer read or append retries while the file holds the lock and
/// can time out before the caller drops it.
pub(crate) fn locked(bench: &Bench) -> File {
    fs::create_dir_all(&bench.place.observer).expect("the observer directory is made");
    let opened = OpenOptions::new()
        .create(true)
        .append(true)
        .open(log(bench));
    let file = opened.expect("the log opens");
    file.try_lock().expect("the log's lock is free");
    file
}

/// `opened_twice` reports whether this process holds two or more descriptors of the file at `log`,
/// as it does while an observer of this process waits for a lock that [`locked`] holds.
pub(crate) fn opened_twice(log: &Path) -> bool {
    let wanted = fs::metadata(log).expect("the log's status reads");
    let entries = fs::read_dir("/proc/self/fd").expect("this process's descriptors list");
    let same = |entry: &fs::DirEntry| {
        fs::metadata(entry.path())
            .is_ok_and(|open| (open.dev(), open.ino()) == (wanted.dev(), wanted.ino()))
    };
    entries.filter_map(Result::ok).filter(same).count() >= 2
}

fn following() -> Object {
    profile(r#"{"after":"first"}"#, "{}")
}

#[test]
fn a_case_starts_behind_its_predecessor_s_readiness_and_fails_where_the_predecessor_ended_unready()
{
    let bench = Bench::new("case-after", following());
    publish(&bench, "first", "end");
    let host = bench.host();
    let mut execution = bench.execution(&host, &[], Path::new("/proc"));
    let ran = run(&mut execution, &bench);
    ran.failed("the::case started without the first role's readiness");
    assert_eq!(ran.entry.get("ack"), Some(&Value::Null));
    assert_eq!(ran.kinds, ["end"]);
    assert_eq!(ran.get("command"), Value::Null);

    let bench = Bench::new("case-after", following());
    publish(&bench, "first", "ready");
    let host = bench.host();
    let mut execution = bench.execution(&host, &[], Path::new("/proc"));
    let ran = run(&mut execution, &bench);
    assert_eq!((ran.halt, ran.failure.as_deref()), (None, None));
    let Value::Object(ack) = ran.get("ack") else {
        panic!("the readiness is acknowledged: {:?}", ran.entry);
    };
    assert_eq!(ack.get("kind"), Some(&text("ack")));
    assert_eq!(ack.get("acknowledges"), Some(&integer(1)));
    assert_eq!(ack.get("case"), Some(&text("the::case")));
    assert_eq!(ran.kinds, ["ready", "ack", "start", "exit"]);

    let unnamed = went("case-after", profile(r#"{"after":""}"#, "{}"), &[], |_| {});
    assert_eq!((unnamed.halt, unnamed.failure.as_deref()), (None, None));
    assert_eq!(
        unnamed.entry.get("ack"),
        None,
        "an empty name waits on no role"
    );
    assert_eq!(unnamed.kinds, ["start", "exit"]);
}

/// The second listing's stand-in blocks in its read of the FIFO `ignored.exit` until a second
/// thread opens it for writing. That thread then records a signal, or writes the listing's exit
/// code.
#[test]
fn a_signal_during_the_second_listing_ends_the_role_with_neither_count_recorded() {
    for signalled in [false, true] {
        let bench = Bench::new("case-listing-signal", plain());
        let gate = bench.at("ignored.exit");
        fs::remove_file(&gate).expect("the exit code's file goes");
        fifo(&gate);
        let host = bench.host();
        let mut execution = bench.execution(&host, &[], Path::new("/proc"));
        let interrupt = &bench.interrupt;
        let ran = thread::scope(|scope| {
            scope.spawn(move || {
                let mut code = writer(&gate);
                if signalled {
                    interrupt.record(libc::SIGTERM);
                } else {
                    code.write_all(b"0\n").expect("the exit code is written");
                }
            });
            run(&mut execution, &bench)
        });
        if signalled {
            assert_eq!(ran.halt, Some(5));
            assert_eq!(ran.failure.as_deref(), Some("interrupted by signal 15"));
            assert_eq!(ran.entry.get("listed"), None);
            assert_eq!(ran.entry.get("ignored"), None);
        } else {
            assert_eq!((ran.halt, ran.failure.as_deref()), (None, None));
            assert_eq!(ran.get("listed"), integer(1));
            assert_eq!(ran.get("ignored"), integer(1));
        }
    }
}

#[test]
fn a_case_with_no_registry_row_or_a_row_with_no_cause_ends_the_role_as_a_fault() {
    for (rows, sentence) in [
        ("{}", "KeyError: 'the::case'"),
        (r#"{"the::case":{}}"#, "KeyError: 'cause'"),
    ] {
        let bench = Bench::new("case-rows", plain());
        let host = bench.host();
        let mut execution = bench.execution(&host, &[], Path::new("/proc"));
        execution.rows = parsed(rows);
        let ran = run(&mut execution, &bench);
        assert_eq!(ran.halt, Some(2));
        assert_eq!(ran.failure.as_deref(), Some(sentence));
        assert_eq!(ran.entry.get("registry_cause"), None);
        assert_eq!(ran.entry.get("listed"), None);
    }
}

#[test]
fn a_summary_count_past_the_integer_bound_ends_the_role_as_a_fault() {
    let count = "9".repeat(crate::json::MAX_INTEGER_DIGITS + 1);
    let ran = went("case-summary-bound", plain(), &[], |bench| {
        let line = format!(
            "test result: ok. {count} passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; \
             finished in 0.00s\n"
        );
        bench.set("out", &line);
    });
    assert_eq!(ran.halt, Some(2));
    assert!(ran.failure.is_some());
    assert!(matches!(ran.get("summary"), Value::Array(lines) if lines.len() == 1));
    assert_eq!(ran.entry.get("executed"), None);
}

/// The wait for the predecessor's readiness blocks on the log's lock, which the test holds until a
/// second thread sees the lane's descriptor of the log. A signal that thread records before it
/// releases the lock arrives behind the wait's own look at the signal and ahead of the start.
#[test]
fn a_signal_recorded_during_the_wait_for_the_predecessor_fails_the_case_ahead_of_its_start() {
    for signalled in [false, true] {
        let bench = Bench::new("case-signal", following());
        publish(&bench, "first", "ready");
        let host = bench.host();
        let mut execution = bench.execution(&host, &[], Path::new("/proc"));
        let (lock, log, interrupt) = (locked(&bench), log(&bench), &bench.interrupt);
        let ran = thread::scope(|scope| {
            scope.spawn(move || {
                until("the lane waits for the log's lock", || opened_twice(&log));
                if signalled {
                    interrupt.record(libc::SIGTERM);
                }
                drop(lock);
            });
            run(&mut execution, &bench)
        });
        assert!(
            matches!(ran.get("ack"), Value::Object(_)),
            "{:?}",
            ran.entry
        );
        assert!(
            matches!(ran.get("command"), Value::Array(_)),
            "{:?}",
            ran.entry
        );
        if signalled {
            ran.failed("interrupted by signal 15 before the::case started");
            assert_eq!(ran.kinds, ["ready", "ack"]);
            assert_eq!(ran.entry.get("start"), None);
        } else {
            assert_eq!((ran.halt, ran.failure.as_deref()), (None, None));
            assert_eq!(ran.kinds, ["ready", "ack", "start", "exit"]);
        }
    }
}

/// `waits` returns one shell command for the stand-in's `then`: it blocks reading from the bench's
/// `cue`.
pub(crate) fn waits(bench: &Bench) -> String {
    format!("read line < '{}/cue'\n", bench.root())
}

fn acknowledged(ran: &Ran) -> Value {
    match ran.get("containment") {
        Value::Object(containment) => containment
            .get("acknowledged")
            .cloned()
            .unwrap_or(Value::Null),
        other => panic!("the entry records its containment, not {other:?}"),
    }
}

#[test]
fn a_case_stopped_at_its_deadline_fails_with_its_stop_and_records_no_exit() {
    let stopped = |controller: Option<&'static str>| {
        went(
            "case-stop",
            profile("{}", r#"{"deadline":0.3}"#),
            &[],
            |bench| {
                bench.set("then", &waits(bench));
                bench.args.controller = controller.map(Text::from);
            },
        )
    };
    let contained = stopped(Some(CONTAINS));
    contained.failed("the::case stopped by deadline; its output is cut off");
    assert_eq!(contained.get("stop"), text("deadline"));
    assert_eq!(contained.entry.get("exit"), Some(&Value::Null));
    assert_eq!(acknowledged(&contained), Value::Bool(true));
    assert_eq!(contained.get("reaped"), integer(-i64::from(libc::SIGKILL)));
    assert!(contained.held.is_empty() && contained.markers.is_empty());
    assert_eq!(contained.kinds, ["start", "exit"]);

    let held = stopped(None);
    held.failed("the::case stopped by deadline; its output is cut off");
    assert_eq!(acknowledged(&held), Value::Bool(false));
    assert_eq!(
        held.entry.get("reaped"),
        None,
        "a stopped leader has no wait status"
    );
    let [(group, custody)] = held.held.as_slice() else {
        panic!("the lane holds the group: {:?}", held.held);
    };
    let stands = format!("held: process group {group} stopped until an operator contains it");
    assert_eq!(custody.to_string(), stands);
    assert_eq!(held.get("custody"), text(&stands));
    assert_eq!(held.markers, [format!("{group}.json")]);
}

#[test]
fn a_closing_line_in_the_output_of_a_passing_case_fails_the_case() {
    let closing = profile(r#"{"closing":"close requested by SIGTERM"}"#, "{}");
    let ran = went("case-closing", closing, &[], |bench| {
        bench.set("err", "close requested by SIGTERM\n");
    });
    ran.failed("the::case closed on a SIGTERM the lane did not send; its run was cut short");
    assert_eq!(ran.get("closed"), text("close requested by SIGTERM"));
    assert_eq!(ran.get("exit"), integer(0));
}

#[test]
fn a_case_passes_only_with_exit_0_and_one_summary_line_of_the_expected_count() {
    let failed = "test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; \
                  finished in 0.00s";
    let two = "test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished \
               in 0.00s";
    for (out, then, sentence, executed) in [
        (
            PASSED.to_owned(),
            "exit 3\n",
            format!("the::case exited 3 with ['{SUMMARY}']"),
            integer(1),
        ),
        (
            format!("{failed}\n"),
            "exit 101\n",
            format!("the::case exited 101 with ['{failed}']"),
            integer(1),
        ),
        (
            format!("{PASSED}{SUMMARY}\n"),
            "exit 0\n",
            format!("the::case exited 0 with ['{SUMMARY}', '{SUMMARY}']"),
            Value::Null,
        ),
        (
            "no summary\n".to_owned(),
            "exit 0\n",
            "the::case exited 0 with []".to_owned(),
            Value::Null,
        ),
        (
            format!("{two}\n"),
            "exit 0\n",
            format!("the::case exited 0 with ['{two}']"),
            integer(2),
        ),
    ] {
        let ran = went("case-summary", plain(), &[], |bench| {
            bench.set("out", &out);
            bench.set("then", then);
        });
        ran.failed(&sentence);
        assert_eq!(ran.get("executed"), executed, "{sentence}");
        assert_eq!(ran.kinds, ["start", "exit"], "{sentence}");
    }
}

#[test]
fn a_member_left_in_the_group_of_a_passing_case_fails_the_case_and_is_contained() {
    let ran = went("case-descendants", plain(), &[], |bench| {
        bench.set("then", "/usr/bin/sleep 30 > /dev/null 2>&1 &\nexit 0\n");
        bench.args.controller = Some(Text::from(CONTAINS));
    });
    ran.failed("the::case left descendants running");
    let left = "left running after the case exited";
    assert_eq!(ran.get("descendants"), text(left));
    assert_eq!(ran.get("exit"), integer(0));
    assert_eq!(acknowledged(&ran), Value::Bool(true));
    assert!(
        ran.held.is_empty() && ran.markers.is_empty(),
        "{:?}",
        ran.held
    );
}

#[test]
fn a_witness_the_output_lacks_fails_the_case_with_each_witness_s_count() {
    let witnesses = r#"{"witnesses":["test the::case ... ok","second","test"]}"#;
    let ran = went("case-witnesses", profile("{}", witnesses), &[], |_| {});
    ran.failed("the::case lacks witnesses ['second']");
    let counts = parsed(r#"{"test the::case ... ok":1,"second":0,"test":3}"#);
    assert_eq!(ran.get("witness_counts"), Value::Object(counts));
    assert_eq!(
        ran.get("missing_witnesses"),
        Value::Array(vec![text("second")])
    );
}

fn killing(case: &str) -> Object {
    profile(r#"{"ready":"READY","kill":0}"#, case)
}

fn serving(bench: &mut Bench) {
    bench.set("out", "READY\n");
    bench.set("then", &waits(bench));
}

#[test]
fn a_kill_role_s_case_passes_only_where_the_lane_killed_it_with_its_witnesses_printed() {
    let killed = went(
        "case-kill",
        killing(r#"{"witnesses":["READY"]}"#),
        &[],
        serving,
    );
    assert_eq!((killed.halt, killed.failure.as_deref()), (None, None));
    assert_eq!(killed.get("exit"), integer(-i64::from(libc::SIGKILL)));
    assert!(
        matches!(killed.get("killed"), Value::Object(_)),
        "{:?}",
        killed.entry
    );
    assert_eq!(killed.markers, ["killed-e1.json"]);
    assert_eq!(killed.kinds, ["start", "ready", "killed", "exit"]);

    let short = went(
        "case-kill",
        killing(r#"{"witnesses":["absent"]}"#),
        &[],
        serving,
    );
    short.failed("the::case lacks witnesses ['absent']");
    assert!(
        matches!(short.get("killed"), Value::Object(_)),
        "{:?}",
        short.entry
    );

    let exited = went("case-kill", killing("{}"), &[], |_| {});
    exited.failed("the::case was not killed at its declared point; exit 0");
    assert_eq!(exited.entry.get("killed"), None);
    assert!(exited.markers.is_empty(), "{:?}", exited.markers);

    let stopped = went("case-kill", killing(r#"{"deadline":0.3}"#), &[], |bench| {
        bench.set("out", "");
        bench.set("then", &waits(bench));
        bench.args.controller = Some(Text::from(CONTAINS));
    });
    stopped.failed("the::case was not killed at its declared point; exit None");
    assert_eq!(stopped.get("stop"), text("deadline"));
    assert_eq!(stopped.entry.get("killed"), None);
}

/// The lane reads the built process table. A second thread waits for the marker of the case's
/// group, writes a row of another member of that group in state `S` and gives the cue; the leader
/// prints its readiness line behind the cue, so the row stands when the lane sends SIGKILL.
#[test]
fn a_kill_role_s_group_that_outlives_its_sigkill_fails_the_case_and_is_held() {
    let bench = Bench::new("case-outlived", killing(r#"{"grace":0.2}"#));
    let second = Cue::new(bench.at("cue2"));
    bench.set("out", "");
    let then = format!(
        "read line < '{0}/cue'\necho READY\nread line < '{0}/cue2'\n",
        bench.root()
    );
    bench.set("then", &then);
    let host = bench.host();
    let mut execution = bench.execution(&host, &[], &bench.place.proc);
    let (place, cue) = (&bench.place, &bench.cue);
    let ran = thread::scope(|scope| {
        scope.spawn(move || {
            let marked = || {
                let group = |name: &String| name.strip_suffix(".json")?.parse::<u32>().ok();
                place.markers().iter().find_map(group)
            };
            until("the lane marks the case's group", || marked().is_some());
            let pid = marked().expect("the group's marker stands");
            let other = pid + 1;
            let row = place.proc.join(other.to_string());
            fs::create_dir(&row).expect("the member's row is made");
            let stat =
                format!("{other} (member) S 1 {pid} {pid} 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 777 0\n");
            fs::write(row.join("stat"), stat).expect("the member's record is written");
            cue.give();
        });
        run(&mut execution, &bench)
    });
    drop(second);
    ran.failed("the::case's process group outlived its scheduled SIGKILL");
    let [(pid, custody)] = ran.held.as_slice() else {
        panic!("the lane holds the group: {:?}", ran.held);
    };
    let stands = format!(
        "unknown: members [{}] of process group {pid} alive 0.2 s after the SIGKILL of the role's \
         kill point: the kill has not completed; the group is left for an operator",
        pid + 1
    );
    assert_eq!(custody.to_string(), stands);
    assert_eq!(ran.get("custody"), text(&stands));
    assert!(
        matches!(ran.get("killed"), Value::Object(_)),
        "{:?}",
        ran.entry
    );
    assert_eq!(ran.get("exit"), integer(-i64::from(libc::SIGKILL)));
    assert_eq!(
        ran.markers,
        [format!("{pid}.json"), "killed-e1.json".to_owned()]
    );
}

#[test]
fn an_evidence_path_with_a_trailing_slash_or_dot_names_its_regular_file() {
    for spelling in ["{root}/evidence/", "{root}/evidence/."] {
        let ran = went(
            "case-evidence-spelled",
            evidenced(),
            &[("KESTRIKE_ABRUPT_DEATH_EVIDENCE", spelling)],
            |bench| bench.set("evidence", "the owner died\n"),
        );
        assert_eq!(
            (ran.halt, ran.failure.as_deref()),
            (None, None),
            "{spelling}"
        );
        let digest = crate::python::hexdigest(b"the owner died\n");
        let path = spelling.replace("{root}", &ran.root);
        let recorded = parsed(&format!(r#"{{"path":"{path}","sha256":"{digest}"}}"#));
        assert_eq!(ran.get("evidence"), Value::Object(recorded));
    }
}

#[test]
fn witnesses_declared_as_an_object_count_its_keys_and_a_number_is_a_fault() {
    let keyed = profile("{}", r#"{"witnesses":{"observe: absent":1}}"#);
    let ran = went("case-witness-keys", keyed, &[], |_| {});
    ran.failed("the::case lacks witnesses ['observe: absent']");
    let absent = Value::Array(vec![text("observe: absent")]);
    assert_eq!(ran.get("missing_witnesses"), absent);
    let number = profile("{}", r#"{"witnesses":7}"#);
    let ran = went("case-witness-number", number, &[], |_| {});
    assert_eq!(ran.halt, Some(2));
    assert_eq!(
        ran.failure.as_deref(),
        Some("the witnesses of the::case are no texts")
    );
}

#[test]
fn two_summary_counts_whose_sum_passes_the_integer_bound_end_the_role_as_a_fault() {
    let count = "9".repeat(crate::json::MAX_INTEGER_DIGITS);
    let ran = went("case-summary-sum", plain(), &[], |bench| {
        let line = format!(
            "test result: FAILED. {count} passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; \
             finished in 0.00s\n"
        );
        bench.set("out", &line);
    });
    assert_eq!(ran.halt, Some(2));
    assert_eq!(
        ran.failure.as_deref(),
        Some("the executed count passes the integer bound")
    );
}
