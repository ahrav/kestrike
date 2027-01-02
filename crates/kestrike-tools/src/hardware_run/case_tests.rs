//! Each case builds an [`Execution`] over a scratch directory through [`Bench`]: an opened run
//! under `artifacts`, a lane, the registry row of `the::case` and a stand-in test executable. The
//! stand-in is a `/bin/sh` script that answers the two listings from the files `listed` and
//! `ignored` with the exit codes in `listed.exit` and `ignored.exit`, and runs the case by writing
//! `out` to standard output and `err` to standard error and then sourcing `then`.
//!
//! The replay cases hold the tool to the rows of `case_recorded.json`, which a recorder took from
//! the script at [`COMMIT`]. The document's head holds the recorder's program, the blob of each
//! file it loaded and, under `in_source`, each value this file holds in the place of a recorded
//! one. A later change that departs from a rule of that script by intent retires the rows the rule
//! decides in the same change, names each with the reason, lowers the pin of the rows' family, and
//! leaves the earlier rows to the history.

use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::{FileExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use super::super::entry::{Prepared, RoleHost, cases, object};
use super::super::held::{Held, held};
use super::super::kill::tests::{Cue, Group, fifo, kinds, parsed, until, writer};
use super::super::lane::tests::Place;
use super::super::options::Options;
use super::super::role::{Execution, Halt};
use crate::environ::Environ;
use crate::hardware_host::{Kernel, Observer, System};
use crate::hardware_run::recorded::{COMMIT, INTERPRETER, SCRIPTS};
use crate::hardware_run::{Host, Lane, Role};
use crate::host_stop::{Delivered, Record};
use crate::json::{self, Object, Value};
use crate::process::Interrupt;
use crate::restart::{Start, rerun, started_again};
use crate::test_run::{self, Request, Run};
use crate::text::Text;

pub(crate) const PASSED: &str = "running 1 test\ntest the::case ... ok\n\ntest result: ok. 1 passed; \
                                 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n";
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

    /// Writes `text` to the bench's file `name`, behind a look at the soft file-size limit, so
    /// a limit below the text's length fails the calling case alone.
    pub(crate) fn set(&self, name: &str, text: &str) {
        crate::hit_gate::test_support::fitting(&self.at(name), text.len());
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
            kernel: Text::from("kernel"),
            architecture: Text::from("architecture"),
            processors: Some(2),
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

/// The outputs the tool states in its own words for a recorded row, each under the mark of the
/// head's `in_source` that gives the reason. A name `entry.<member>` is a member the tool's entry
/// holds beside the recorded ones, and a name `entry.<member>.<inner>` a member that the object
/// under `<member>` of the tool's entry holds beside the recorded ones.
const OWN: [(&str, &[&str], &str); 5] = [
    ("evidence-closed", &["failure"], "evidence-closed"),
    (
        "mappings-bound",
        &["entry.end.mappings_unchanged"],
        "mappings-unchanged",
    ),
    ("witnesses-number", &["failure"], "witnesses-number"),
    ("deadline-contained", &["entry.reaped"], "reaped"),
    ("kill-stopped", &["entry.reaped"], "reaped"),
];

fn each(names: &[&str]) {
    for name in names {
        replayed(name);
    }
}

#[test]
fn a_case_that_passes_fails_nothing_and_records_each_member_of_its_entry() {
    let ran = replayed("passes");
    assert_eq!((ran.halt, ran.failure.as_deref()), (None, None));
    assert_eq!(ran.names().len(), 19);
}

#[test]
fn a_listing_that_counts_another_number_than_the_declared_one_fails_the_case_unstarted() {
    each(&["listing-ignored-none", "listing-fails", "listing-twice"]);
}

/// The stand-in prints a listing of the case's line and one line of filler behind it. At exactly
/// the lane's bound on a listing the lane counts the case's line and runs the case. One byte past
/// the bound the lane refuses the listing: the role's first failure names the listing's file and
/// the bound, whose digits stand here as a literal, and the case's entry records neither count
/// and no command. A lane that reads a listing to its end runs both cases.
#[test]
fn a_listing_one_byte_past_the_lane_s_bound_fails_the_case_unstarted_and_names_its_file() {
    let listed = |length: usize| {
        let line = "the::case: test\n";
        format!("{line}{}\n", "x".repeat(length - line.len() - 1))
    };
    let at = went("listing-at-bound", plain(), &[], |bench| {
        bench.set("listed", &listed(super::LISTING_BYTES));
    });
    assert_eq!((at.halt, at.failure.as_deref()), (None, None));
    assert_eq!(at.get("listed"), integer(1));
    assert_eq!(at.get("exit"), integer(0));
    let past = went("listing-past-bound", plain(), &[], |bench| {
        bench.set("listed", &listed(super::LISTING_BYTES + 1));
    });
    past.failed(
        "the::case has a listing at '{root}/artifacts/ci-7-1-hardware-host-pair-owner/the-case.listed' \
         that is longer than 1048576 bytes",
    );
    assert_eq!(
        past.names(),
        ["expected", "id", "registry_cause", "restoration"]
    );
}

#[test]
fn an_input_the_environment_lacks_fails_the_case_unstarted() {
    each(&["inputs-lacking", "inputs-given"]);
}

#[test]
fn a_profile_s_evidence_gate_runs_a_case_only_with_a_regular_file_and_records_its_digest() {
    each(&["evidence-unnamed", "evidence-directory", "evidence-pipe"]);
    let ran = replayed("evidence-file");
    assert!(matches!(ran.get("evidence"), Value::Object(_)));
}

/// With the variable that the profile names for the abrupt-death evidence unset, the case is
/// unrun and its entry holds no `evidence`: the recorded row holds the entry whole. With the
/// variable set and empty, as an assignment with no value in the role's environment file sets
/// it, the case ends with the recorded row's failure and entry: an empty value names no path. A
/// lane that takes the empty text for a relative path fails the role by other words and leaves
/// an entry with no `unrun`. A lane that
/// opens a path of its own for the unset variable leaves the same entry where no regular file
/// stands there, so the case shows the absence of that open by the source: outside its comments
/// the module spells no path from the root, the literal closing behind each `"/` of it, as in
/// its test of an absolute path input. A run that counts the lane's opens could show it as well,
/// as the fixture `answering` of the crate's integration cases reports each call of one system
/// call number; this case attempts none, since that count is of every open of the thread and
/// names no path. The case observes no open, and the gate has no seam through which a case
/// could hand it an opener to count, so the check lets through each of these, which leave the
/// same entry: a default text in the variable's place, which opens the working directory; a
/// relative literal; the root itself, whose literal closes behind its `/` and which is no
/// regular file; a path that the code joins from parts; and a path that another file of the
/// lane spells. It also fails for a path from the root that the module would spell for
/// another use than this gate's.
#[test]
fn an_unset_evidence_variable_leaves_the_case_unrun_and_the_module_spells_no_path_to_open() {
    let ran = replayed("evidence-unnamed");
    assert_eq!(ran.entry.get("evidence"), None);
    let blank = [("KESTRIKE_ABRUPT_DEATH_EVIDENCE", "")];
    let empty = went("evidence-empty", gated(), &blank, |_| {});
    assert_eq!(
        (empty.halt, &empty.failure, &empty.entry),
        (ran.halt, &ran.failure, &ran.entry),
        "an empty value ends the case as the recorded row of the unset variable does"
    );
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/hardware_run/case.rs");
    let file = fs::read_to_string(&source).expect("the module's file reads");
    let code = crate::rust_text::code_text(&file, &source).expect("the file's comments close");
    let spelled: Vec<&str> = code
        .split("\"/")
        .skip(1)
        .filter(|behind| !behind.starts_with('"'))
        .map(|behind| behind.lines().next().unwrap_or_default())
        .collect();
    assert!(
        spelled.is_empty(),
        "{} spells a path from the root: {spelled:?}",
        source.display()
    );
}

#[test]
fn a_regular_evidence_file_that_does_not_open_ends_the_role_as_a_fault() {
    let row = recorded("evidence-closed");
    let bench = laid(&row);
    if File::open(bench.at("evidence")).is_ok() {
        // This process opens a file of mode 000, as the superuser does, so the gate reads it.
        let ran = ran_on(&row, &bench);
        assert_eq!((ran.halt, ran.failure.as_deref()), (None, None));
        return;
    }
    let ran = held_to_row(&row, &bench);
    let failure = ran.failure.as_deref().unwrap_or_default();
    let cannot = format!("the evidence file '{}/evidence' cannot be read: ", ran.root);
    assert!(failure.starts_with(&cannot), "{failure}");
}

const STREAMED: &str = "KESTRIKE_TOOLS_HARDWARE_RUN_CASE_STREAMED";
const LONG_EVIDENCE: &str =
    "the_digest_of_a_long_evidence_file_is_of_its_every_byte_and_is_taken_in_a_fixed_memory";

/// The length of the hole in the long evidence file: 64 times the block of 1 MiB that the digest
/// reads through.
const HOLE: u64 = 64 << 20;

/// The SHA-256 of the long evidence file's 67,108,893 bytes: the line `sha256sum` printed for a
/// file made of the line `the owner died`, the hole that `truncate -s 67108879` left behind it,
/// which is [`HOLE`] bytes long, and the line `its last line` appended.
const LONG_SHA256: &str = "0d29a0f0479367118c49bb9dee5dd9b3bc0e16b310deab10f29a8c38f523f718";

/// The peak resident memory of this process in bytes, `VmHWM` of `/proc/self/status`.
fn peak() -> u64 {
    let status = fs::read_to_string("/proc/self/status").expect("the process's status reads");
    let kilobytes: u64 = status
        .lines()
        .find_map(|line| line.strip_prefix("VmHWM:"))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|count| count.parse().ok())
        .expect("the status names VmHWM");
    kilobytes * 1024
}

/// The evidence file is a first line, a hole of [`HOLE`] bytes that reads as zeros and costs no
/// disk, and a last line. The entry's `evidence` holds the digest of every byte, [`LONG_SHA256`],
/// which another program printed for the same bytes, so a lane that digests the first block it
/// reads records another digest. The case runs in a process of its own, first over a file with
/// no hole, so that the process's peak resident memory, `VmHWM`, holds what a case's run takes of
/// itself, and then over the long file. Over that second run the peak grows by less than a quarter
/// of the hole; a second reading below the first counts as no growth. A lane that reads the file
/// whole holds the hole at once.
#[test]
fn the_digest_of_a_long_evidence_file_is_of_its_every_byte_and_is_taken_in_a_fixed_memory() {
    if started_again(STREAMED).is_none() {
        let executable = std::env::current_exe().expect("the test executable is named");
        rerun(
            Command::new(executable),
            module_path!(),
            LONG_EVIDENCE,
            STREAMED,
        );
        return;
    }
    let (first, last) = ("the owner died\n", "its last line\n");
    let mut gated = plain();
    gated.insert("evidence", text("KESTRIKE_ABRUPT_DEATH_EVIDENCE"));
    let named = [("KESTRIKE_ABRUPT_DEATH_EVIDENCE", "{root}/evidence")];
    let over = |label: &str, hole: u64| {
        let mut before = 0;
        let ran = went(label, gated.clone(), &named, |bench| {
            let evidence = File::create(bench.at("evidence")).expect("the evidence file is made");
            let behind = u64::try_from(first.len()).expect("a length fits 64 bits") + hole;
            let length = behind + u64::try_from(last.len()).expect("a length fits 64 bits");
            crate::hit_gate::test_support::sparse(&evidence, length);
            let written = evidence
                .write_all_at(first.as_bytes(), 0)
                .and_then(|()| evidence.write_all_at(last.as_bytes(), behind));
            assert!(written.is_ok(), "{written:?}");
            before = peak();
        });
        assert_eq!((ran.halt, ran.failure.as_deref()), (None, None), "{label}");
        (ran, before)
    };
    over("evidence-short", 0);
    let (ran, before) = over("evidence-long", HOLE);
    let grown = peak().saturating_sub(before);
    let Value::Object(evidence) = ran.get("evidence") else {
        panic!("the entry records its evidence: {:?}", ran.entry)
    };
    assert_eq!(
        evidence.get("path"),
        Some(&text(&format!("{}/evidence", ran.root)))
    );
    assert_eq!(evidence.get("sha256"), Some(&text(LONG_SHA256)));
    assert!(
        grown < HOLE / 4,
        "the lane's peak resident memory grew by {grown} bytes"
    );
}

#[test]
fn a_channel_case_with_no_controller_is_unrun() {
    each(&["channel-no-controller", "channel-empty-controller"]);
}

#[test]
fn a_channel_case_that_makes_no_exchange_fails_the_case() {
    let ran = replayed("channel-silent");
    assert_eq!(ran.get("channel"), Value::Array(Vec::new()));
}

#[test]
fn a_path_input_that_is_relative_fails_the_case_unstarted() {
    each(&["relative-mappings", "relative-state"]);
}

fn pathed(label: &str, input: &str, tail: &str, record: Option<&str>) -> Ran {
    let declared = format!(r#"{{"inputs":["{input}"]}}"#);
    let bench = Bench::new(label, profile("{}", &declared));
    let value = format!("{}{tail}", bench.root());
    if let Some(record) = record {
        bench.set("mappings", record);
    }
    let host = bench.host();
    let mut execution = bench.execution(&host, &[(input, &value)], Path::new("/proc"));
    run(&mut execution, &bench)
}

#[test]
fn a_mappings_file_that_is_absent_or_of_a_format_outside_4_and_5_fails_the_case_unstarted() {
    let refused = "the::case names no readable mappings file of format 4 or 5 at '{root}/mappings'";
    pathed("format-absent", "KESTRIKE_MAPPINGS", "/mappings", None).failed(refused);
    for format in [3, 6] {
        let record = format!("format={format}\nnvme.bdf=0000:00:1e.0\nnvme.volume=vol-1\n");
        let label = format!("format-{format}");
        pathed(&label, "KESTRIKE_MAPPINGS", "/mappings", Some(&record)).failed(refused);
    }
    pathed("format-state", "KESTRIKE_RELEASE_STATE_DIR", "/state", None).failed(
        "the::case names no readable mappings file of format 4 or 5 at '{root}/state/mappings'",
    );
}

#[test]
fn a_mappings_file_of_format_5_that_binds_the_platform_row_s_function_runs_its_case() {
    let record = "format=5\nnvme.bdf=0000:00:1e.0\nnvme.volume=vol-1\nnvme.mark=41\n";
    let ran = pathed("format-5", "KESTRIKE_MAPPINGS", "/mappings", Some(record));
    assert_eq!((ran.halt, ran.failure.as_deref()), (None, None));
    let Value::Object(mappings) = ran.get("mappings") else {
        panic!("the entry records its mappings file: {:?}", ran.entry)
    };
    assert_eq!(mappings.get("format"), Some(&text("5")));
}

#[test]
fn a_mappings_file_runs_its_case_only_where_it_binds_functions_of_the_platform_row() {
    each(&["mappings-unbound", "mappings-outside", "mappings-bound"]);
}

/// [`went`] for a role whose `env` pins `KESTRIKE_MAPPINGS` at `value`, with no path input declared
/// by its case and the same value in the lane's environment; each `{root}` of `value` reads as the
/// scratch directory's path. `mappings` is the text of the file `mappings` under that directory,
/// where one is written.
fn pinned(label: &str, value: &str, mappings: Option<&str>) -> Ran {
    let mut bench = Bench::new(label, plain());
    let value = value.replace("{root}", bench.root());
    let mut env = Object::new();
    env.insert("KESTRIKE_MAPPINGS", text(&value));
    let mut role = Object::new();
    role.insert("env", Value::Object(env));
    let Some(Value::Object(profiles)) = bench.manifest.get_mut("profiles") else {
        panic!("the bench's manifest holds its profiles")
    };
    profiles.insert(
        "host-pair",
        Value::Object(profile(&json::text(&Value::Object(role)), "{}")),
    );
    if let Some(mappings) = mappings {
        bench.set("mappings", mappings);
    }
    let host = bench.host();
    let mut execution =
        bench.execution(&host, &[("KESTRIKE_MAPPINGS", &value)], Path::new("/proc"));
    run(&mut execution, &bench)
}

/// The lane gives a case the names of its role's `env` beside its own inputs and reads the case's
/// mappings file from them, so a path input that the role alone names comes under the lane's path
/// checks as a declared one does: a relative path, a file that does not read and a file that binds
/// a function outside the platform row each fail the case unstarted with the sentence a declared
/// input gets, and a file of the row's function runs the case, with its digest recorded ahead of
/// the case and behind it. A lane that reads the case's inputs alone starts all four cases.
#[test]
fn a_path_input_that_the_role_s_env_alone_names_comes_under_the_lane_s_path_checks() {
    pinned("pinned-relative", "relative/mappings", None).failed(
        "the::case names a relative KESTRIKE_MAPPINGS 'relative/mappings'; the lane takes an \
         absolute path",
    );
    pinned("pinned-absent", "{root}/mappings", None)
        .failed("the::case names no readable mappings file of format 4 or 5 at '{root}/mappings'");
    pinned(
        "pinned-outside",
        "{root}/mappings",
        Some("format=4\nnvme.bdf=0000:00:1f.0\n"),
    )
    .failed(
        "the::case binds PCI functions ['0000:00:1f.0'] outside platform row row's envelope \
         devices ['0000:00:1e.0']",
    );
    let ran = pinned(
        "pinned-bound",
        "{root}/mappings",
        Some("format=4\nnvme.bdf=0000:00:1e.0\nnvme.volume=vol-1\n"),
    );
    assert_eq!((ran.halt, ran.failure.as_deref()), (None, None));
    // The SHA-256 of the file's 49 bytes, which `sha256sum` gives for them and the recorded row
    // `mappings-bound` holds.
    let digest = text("e3212a87731d8fd2a080644d617e39e9210c1a9124170ec47dca21a042c309d4");
    let Value::Object(mappings) = ran.get("mappings") else {
        panic!("the entry records its mappings file: {:?}", ran.entry)
    };
    assert_eq!(mappings.get("sha256"), Some(&digest));
    assert_eq!(ran.get("mappings_after"), digest);
    // Both reads gave that digest, so the exit event holds it, and no word of a second one.
    let Value::Object(end) = ran.get("end") else {
        panic!("the entry records its exit event: {:?}", ran.entry)
    };
    let held = ["mappings_unchanged", "mappings_changed"].map(|member| end.get(member));
    assert_eq!(held, [Some(&digest), None]);
}

#[test]
fn an_input_that_differs_from_the_role_s_declared_value_fails_the_case_unstarted() {
    each(&["declared-differs", "declared-absent"]);
}

#[test]
fn a_case_s_environment_holds_its_inputs_and_the_episode_and_no_other_lane_variable() {
    let row = recorded("environment");
    assert!(matches!(output(&row, "seen"), Value::Array(lines) if lines.len() == 4));
    replayed("environment");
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

#[test]
fn a_case_starts_behind_its_predecessor_s_readiness_and_fails_where_the_predecessor_ended_unready()
{
    each(&["after-ended", "after-ready"]);
    let unnamed = replayed("after-unnamed");
    assert_eq!(
        unnamed.entry.get("ack"),
        None,
        "an empty name waits on no role"
    );
}

/// The second listing's stand-in blocks in its read of the FIFO `ignored.exit` until a second
/// thread opens it for writing. That thread then records a signal, or writes the listing's exit
/// code.
#[test]
fn a_signal_during_the_second_listing_ends_the_role_with_neither_count_recorded() {
    assert!(!mark(&document(), "listing-signal").is_empty());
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
    each(&["rows-none", "rows-no-cause"]);
}

#[test]
fn a_summary_count_past_the_integer_bound_ends_the_role_as_a_fault() {
    assert!(!mark(&document(), "integer-bound").is_empty());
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

/// The lane's first use of the log, the wait for the predecessor's readiness or the append of the
/// start event, blocks on the log's lock, which the test holds until a second thread sees the
/// lane's descriptor of the log. A signal that thread records before it releases the lock arrives
/// behind the lane's earlier look at the signal and ahead of the case's start.
#[test]
fn a_signal_recorded_during_the_wait_for_the_predecessor_fails_the_case_ahead_of_its_start() {
    assert!(!mark(&document(), "after-signal").is_empty());
    for (name, signalled) in [
        ("after-ready", false),
        ("after-signal", true),
        ("start-signal", true),
    ] {
        let row = recorded(name);
        assert_eq!(row.get("signal").is_some(), signalled);
        let bench = laid(&row);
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
        agrees(&row, &ran, &[]);
    }
}

/// A mappings record of the release state's directory that binds the platform row's function.
const RECORD: &str = "format=4\nnvme.bdf=0000:00:1e.0\nnvme.kind=ebs\n";

/// The SHA-256 of [`RECORD`]'s bytes, as `sha256sum` gives it.
const RECORD_DIGEST: &str = "3ce86b42c12d8078c16f6813508b6e414390d675984c614bc299ff01de07da21";

/// The bytes of another record, which take [`RECORD`]'s place behind the lane's read of it.
const OTHER: &str = "format=4\nnvme.bdf=0000:00:1f.0\nnvme.kind=ebs\n";

/// The SHA-256 of [`OTHER`]'s bytes, as `sha256sum` gives it.
const OTHER_DIGEST: &str = "a92b3254b33ea492969dfa34efd20863289fe63879c58c278d391cb447426a04";

/// The lane hands a case the digest it recorded of the case's mappings file ahead of the case, under
/// [`super::RECORD_SHA256`], and records it as no input. The case waits for its predecessor's
/// readiness, the lane's first use of the log, behind the lane's read of the file; the test holds
/// the log's lock until a second thread sees the lane's descriptor of the log, and that thread puts
/// other bytes in the file's place before it releases the lock. The lane's own environment holds
/// another value under the name.
///
/// The stand-in writes the value it starts with into a file: it is the digest of the first bytes,
/// which the entry's `mappings` records, while `mappings_after` is the digest of the bytes put in
/// their place. A lane that sets no such variable leaves the stand-in without one, a lane that
/// reads the file again at the start hands over the second digest, a lane that passes its own
/// environment's value through hands over that one, and a lane that takes the value as an input
/// records it among the entry's `inputs`.
#[test]
fn a_case_starts_with_the_digest_the_lane_recorded_of_its_mappings_file_ahead_of_it() {
    let declared = profile(
        r#"{"after":"first"}"#,
        r#"{"inputs":["KESTRIKE_RELEASE_STATE_DIR"]}"#,
    );
    let bench = Bench::new("case-record-digest", declared);
    fs::create_dir(bench.at("state")).expect("the state directory is made");
    let record = bench.at("state/mappings");
    fs::write(&record, RECORD).expect("the record is written");
    let handed = format!(
        "printf '%s\\n' \"${{KESTRIKE_RECORD_SHA256-unset}}\" > '{}/handed'\nexit 0\n",
        bench.root()
    );
    bench.set("then", &handed);
    publish(&bench, "first", "ready");
    let host = bench.host();
    let ambient = [
        ("KESTRIKE_RELEASE_STATE_DIR", "{root}/state"),
        ("KESTRIKE_RECORD_SHA256", "the lane's own environment"),
    ];
    let mut execution = bench.execution(&host, &ambient, Path::new("/proc"));
    let (lock, log) = (locked(&bench), log(&bench));
    let ran = thread::scope(|scope| {
        scope.spawn(move || {
            until("the lane waits for the log's lock", || opened_twice(&log));
            fs::write(&record, OTHER).expect("the record is replaced");
            drop(lock);
        });
        run(&mut execution, &bench)
    });
    assert_eq!((ran.halt, ran.failure.as_deref()), (None, None));
    let Value::Object(mappings) = ran.get("mappings") else {
        panic!("the entry records its mappings file: {:?}", ran.entry)
    };
    let value = fs::read_to_string(bench.at("handed")).expect("the case wrote its value");
    let (first, inputs) = (
        text(RECORD_DIGEST),
        format!(r#"{{"KESTRIKE_RELEASE_STATE_DIR":"{}/state"}}"#, ran.root),
    );
    assert_eq!(
        (
            value,
            mappings.get("sha256"),
            ran.get("mappings_after"),
            json::text(&ran.get("inputs")),
        ),
        (
            format!("{RECORD_DIGEST}\n"),
            Some(&first),
            text(OTHER_DIGEST),
            inputs,
        ),
        "(the value the case starts with, the digest recorded ahead of the case, the digest \
         recorded behind it, the entry's inputs)"
    );
}

/// The hardware release case reads the digest of its record under the name the lane sets it under:
/// outside its comments, the case's file reads the variable [`super::RECORD_SHA256`] on exactly one
/// line. A case that read another name would start without the lane's digest on a hardware host
/// alone, where no case of a worker runs it.
#[test]
fn the_release_case_reads_the_record_s_digest_under_the_name_the_lane_sets() {
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../kestrike/src/bind/group_hardware_tests.rs");
    let file = fs::read_to_string(&source).expect("the release case's file reads");
    let code = crate::rust_text::code_text(&file, &source).expect("the file's comments close");
    let read = format!("std::env::var(\"{}\")", super::RECORD_SHA256);
    let lines = code.lines().filter(|line| line.contains(&read)).count();
    assert_eq!(lines, 1, "{} reads {read} on one line", source.display());
}

/// `declared` adds `name` to the `inputs` of each case of `manifest` whose `id` is `id`, at any depth,
/// and returns the count of those cases.
fn declared(manifest: &mut Value, id: &str, name: &str) -> usize {
    let members = match manifest {
        Value::Array(items) => return items.iter_mut().map(|item| declared(item, id, name)).sum(),
        Value::Object(members) => members,
        _ => return 0,
    };
    if members.get("id") == Some(&text(id)) {
        let Some(Value::Array(inputs)) = members.get_mut("inputs") else {
            return 0;
        };
        inputs.push(text(name));
        return 1;
    }
    let names: Vec<String> = members.iter().map(|(name, _)| name.to_string()).collect();
    let mut cases = 0;
    for member in names {
        cases += members
            .get_mut(&member)
            .map_or(0, |inner| declared(inner, id, name));
    }
    cases
}

/// The manifest check refuses a case that names the variable of the record's digest, under the name
/// the lane sets that variable by. The committed manifest passes the check, and the same document
/// with [`super::RECORD_SHA256`] among the inputs of its one release case is refused with the
/// sentence that names the case and the variable. The check holds the name as a text of its own:
/// where that text and the lane's constant differ, the check passes the changed document, and a
/// case could declare as an input the variable that the lane sets.
#[test]
fn the_manifest_check_refuses_the_name_under_which_the_lane_sets_the_record_s_digest() {
    const RELEASE: &str = "bind::group_hardware_tests::a_device_only_holder_refuses_release";
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let committed = fs::read_to_string(crate::hardware_lane::manifest_path(&top))
        .expect("the committed manifest reads");
    let mut manifest = json::parse_unique(&committed).expect("the committed manifest is JSON");
    let checked = crate::hardware_lane::check_manifest(&manifest).map(drop);
    assert!(
        checked.is_ok(),
        "the committed manifest passes: {checked:?}"
    );
    assert_eq!(
        declared(&mut manifest, RELEASE, super::RECORD_SHA256),
        1,
        "the committed manifest holds the release case once, with a list of inputs"
    );
    let refused = crate::hardware_lane::check_manifest(&manifest).map(drop);
    let sentence = format!(
        "malformed hardware manifest: case {RELEASE} names {}, which the lane sets itself",
        super::RECORD_SHA256
    );
    assert!(
        matches!(&refused, Err(crate::hardware_lane::Error::Refused(said)) if *said == sentence.as_str()),
        "the check refuses the lane's own name: {refused:?}"
    );
}

/// `waits` returns one shell command for the stand-in's `then`: it blocks reading from the bench's
/// `cue`.
pub(crate) fn waits(bench: &Bench) -> String {
    format!("read line < '{}/cue'\n", bench.root())
}

#[test]
fn a_case_stopped_at_its_deadline_fails_with_its_stop_and_records_no_exit() {
    let contained = replayed("deadline-contained");
    assert_eq!(contained.get("reaped"), integer(-i64::from(libc::SIGKILL)));
    let held = replayed("deadline-held");
    assert_eq!(
        held.entry.get("reaped"),
        None,
        "a stopped leader has no wait status"
    );
}

#[test]
fn a_closing_line_in_the_output_of_a_passing_case_fails_the_case() {
    let ran = replayed("closing");
    assert_eq!(ran.get("exit"), integer(0));
}

const CLOSING: &str = "close requested by SIGTERM";

/// Gives the lane a handle of what stands at `out` and at `err`, as a start leaves it one of each
/// transcript, for a case that calls `after_case` with no start ahead of it.
fn handed(execution: &mut Execution<'_>, out: &Path, err: &Path) {
    let open = |path: &Path| File::open(path).expect("the transcript's entry opens");
    let lane = execution.lane.as_mut().expect("the lane stands");
    lane.transcripts = Some([open(out), open(err)]);
}

/// A profile whose role declares [`CLOSING`] as its closing line.
fn closing() -> Object {
    profile(&format!(r#"{{"closing":"{CLOSING}"}}"#), "{}")
}

/// The stand-in prints the role's closing line on one stream and the passing summary on the
/// other, puts a directory in the place of the first stream's transcript and exits 0. The lane's
/// read of that transcript behind the case gives no text, for the superuser as well, and the case
/// fails by a sentence that names the transcript. Its entry holds its exit and its exit event and
/// none of `summary`, `executed`, `witness_counts`, `missing_witnesses` and `closed`. A lane that
/// takes the unread stream as an empty one records `closed` as null and fails nothing here. The
/// entry's `transcripts` holds the passing line under the stream the lane read and a null under
/// the other: what one stream says is stored, and it is no summary of the case.
#[test]
fn a_transcript_the_lane_cannot_read_fails_the_case_and_its_entry_holds_none_of_the_five_members() {
    let passing = "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; \
                   finished in 0.00s";
    for (stream, printed, other) in [("stdout", "out", "err"), ("stderr", "err", "out")] {
        let ran = went(&format!("unread-{stream}"), closing(), &[], |bench| {
            let run = format!("{}/artifacts/ci-7-1-hardware-host-pair-owner", bench.root());
            let transcript = format!("{run}/the-case.{stream}");
            bench.set(printed, &format!("{CLOSING}\n"));
            bench.set(other, PASSED);
            let replace = format!(
                "/usr/bin/unlink '{transcript}' && /usr/bin/mkdir '{transcript}'\nexit 0\n"
            );
            bench.set("then", &replace);
        });
        ran.failed(&format!(
            "the::case has a transcript at \
             '{{root}}/artifacts/ci-7-1-hardware-host-pair-owner/the-case.{stream}' that cannot be read"
        ));
        let members = [
            "command",
            "end",
            "exit",
            "expected",
            "id",
            "ignored",
            "inputs",
            "listed",
            "mappings",
            "mappings_after",
            "registry_cause",
            "restoration",
            "seconds",
            "start",
            "transcripts",
        ];
        assert_eq!(ran.names(), members, "{stream}");
        let mut transcripts = Object::new();
        for name in ["stdout", "stderr"] {
            let lines = match name == stream {
                true => Value::Null,
                false => Value::Array(vec![text(passing)]),
            };
            transcripts.insert(name, lines);
        }
        assert_eq!(
            ran.get("transcripts"),
            Value::Object(transcripts),
            "{stream}"
        );
        assert_eq!(ran.get("exit"), integer(0), "{stream}");
        let Value::Object(end) = ran.get("end") else {
            panic!("{stream}: the entry records its exit event");
        };
        let exited = (Some(&text("exit")), Some(&integer(0)));
        assert_eq!((end.get("kind"), end.get("status")), exited, "{stream}");
        assert_eq!(ran.kinds, ["start", "exit"], "{stream}");
    }
}

/// The read of the transcripts stands ahead of the kill's and the stop's verdicts. Each row calls
/// `after_case` with a directory in the place of standard error's transcript: for a role with a
/// `kill` whose entry holds no `killed`, and for an entry with a `stop` and no exit status. The
/// role's failure is the transcript's sentence, and the entry keeps what it held, gains its
/// `exit`, its `end` and the `transcripts` of a case read by half, and holds no `summary`,
/// `executed`, `witness_counts`,
/// `missing_witnesses` or `closed`. A lane that gives the kill's or the stop's verdict first
/// fails the first row's role by `was not killed at its declared point` and the second's by
/// `stopped by deadline`.
#[test]
fn an_unread_transcript_fails_the_role_ahead_of_the_kill_s_and_the_stop_s_verdicts() {
    let killing = r#"{"ready":"READY","kill":0}"#;
    let half = r#""transcripts":{"stdout":["test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s"],"stderr":null}"#;
    for (role, status, before, after) in [
        (
            killing,
            Some(0),
            r#"{"id":"the::case"}"#,
            format!(r#"{{"id":"the::case","exit":0,{half}}}"#),
        ),
        (
            "{}",
            None,
            r#"{"id":"the::case","stop":"deadline"}"#,
            format!(r#"{{"id":"the::case","stop":"deadline","exit":null,{half}}}"#),
        ),
    ] {
        let bench = Bench::new("unread-ahead", profile(role, "{}"));
        let host = bench.host();
        let mut execution = bench.execution(&host, &[], Path::new("/proc"));
        let case = object(&cases(execution.role())[0]).clone();
        let mut entry = parsed(before);
        let id = Text::from("the::case");
        let (out, err) = (bench.at("out"), bench.at("unread"));
        fs::create_dir(&err).expect("the directory is made");
        handed(&mut execution, &out, &err);
        let ended = execution.after_case(&case, &id, &mut entry, status, &out, &err, false);
        assert!(ended.is_ok(), "{role}");
        let failure = execution.first_failure().map(ToString::to_string);
        let unread = format!(
            "the::case has a transcript at '{}/unread' that cannot be read",
            bench.root()
        );
        assert_eq!(failure, Some(unread), "{role}");
        assert!(entry.remove("end").is_some(), "{role}");
        assert_eq!(entry, parsed(&after), "{role}");
    }
}

/// The summary of a failed test, as libtest prints it.
const FAILED: &str = "running 1 test\ntest the::case ... FAILED\n\ntest result: FAILED. 0 passed; \
                      1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n";

/// Runs a case whose stand-in prints a failed summary on the stream `read`, puts a directory in
/// the place of the other stream's transcript and exits 101, and holds the entry to what the
/// lane stores of a case it read by half: the role fails by the sentence that names the unread
/// transcript, the entry's `transcripts` holds the failed line under `read` and a null under
/// the other stream, and the entry holds none of the five members of a whole read.
fn half_read(read: &str) {
    let line = "test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; \
                finished in 0.00s";
    let (printed, unread, silent) = match read {
        "stdout" => ("out", "stderr", "err"),
        _ => ("err", "stdout", "out"),
    };
    let ran = went(&format!("half-read-{read}"), plain(), &[], |bench| {
        let run = format!("{}/artifacts/ci-7-1-hardware-host-pair-owner", bench.root());
        let transcript = format!("{run}/the-case.{unread}");
        bench.set(printed, FAILED);
        bench.set(silent, "");
        let replace =
            format!("/usr/bin/unlink '{transcript}' && /usr/bin/mkdir '{transcript}'\nexit 101\n");
        bench.set("then", &replace);
    });
    ran.failed(&format!(
        "the::case has a transcript at \
         '{{root}}/artifacts/ci-7-1-hardware-host-pair-owner/the-case.{unread}' that cannot be read"
    ));
    assert_eq!(ran.get("exit"), integer(101));
    let lines = |stream: &str| match stream == read {
        true => Value::Array(vec![text(line)]),
        false => Value::Null,
    };
    let mut transcripts = Object::new();
    for stream in ["stdout", "stderr"] {
        transcripts.insert(stream, lines(stream));
    }
    assert_eq!(ran.get("transcripts"), Value::Object(transcripts));
    for whole in [
        "summary",
        "executed",
        "witness_counts",
        "missing_witnesses",
        "closed",
    ] {
        assert!(ran.entry.get(whole).is_none(), "{whole}");
    }
}

/// A transcript of standard error that the lane cannot read hides nothing of standard output:
/// the failed summary line that the lane read there stands in the entry, as [`half_read`] holds
/// it. A lane that returns at the stream it cannot read has read that line and drops it.
#[test]
fn a_failed_line_on_standard_output_is_stored_where_standard_error_cannot_be_read() {
    half_read("stdout");
}

/// A transcript of standard output that the lane cannot read hides nothing of standard error:
/// the failed summary line of that stream stands in the entry, as [`half_read`] holds it. A lane
/// that returns at the first stream it cannot read never opens the stream that holds the line.
#[test]
fn a_failed_line_on_standard_error_is_stored_where_standard_output_cannot_be_read() {
    half_read("stderr");
}

/// The kill's verdict takes what a lane with no observer log stores of a kill behind a leader
/// that had ended, an object that holds `ended` alone, as it takes the `killed` event that
/// holds the member. Each row calls `after_case` for a role with a `kill`, an exit of -9 and two
/// transcripts that read. The entry whose `killed` is that object fails the role by the words
/// of a case that was not killed at its declared point, and the entry whose `killed` is the
/// null that such a lane stores of a leader it found running fails nothing. A verdict that
/// reads the member only in a `killed` event credits the first row.
#[test]
fn a_kill_stored_with_no_log_behind_a_leader_that_had_ended_fails_the_role() {
    let killing = r#"{"ready":"READY","kill":0}"#;
    let unkilled = "the::case was not killed at its declared point; exit -9";
    for (killed, failure) in [(r#"{"ended":-9}"#, Some(unkilled)), ("null", None)] {
        let bench = Bench::new("kill-unlogged-verdict", profile(killing, "{}"));
        let host = bench.host();
        let mut execution = bench.execution(&host, &[], Path::new("/proc"));
        let case = object(&cases(execution.role())[0]).clone();
        let mut entry = parsed(&format!(r#"{{"id":"the::case","killed":{killed}}}"#));
        let id = Text::from("the::case");
        let (out, err) = (bench.at("out"), bench.at("err"));
        handed(&mut execution, &out, &err);
        let status = Some(-libc::SIGKILL);
        let ended = execution.after_case(&case, &id, &mut entry, status, &out, &err, false);
        assert!(ended.is_ok(), "{killed}");
        let first = execution.first_failure().map(ToString::to_string);
        assert_eq!(first.as_deref(), failure, "{killed}");
    }
}

#[test]
fn a_declared_input_whose_name_is_no_utf_8_is_read_and_forwarded_by_its_os_form() {
    let bench = Bench::new(
        "case-os-name",
        profile("{}", r#"{"inputs":["KESTRIKE_\udcff"]}"#),
    );
    let seen = format!("/usr/bin/env > '{}/seen'\nexit 0\n", bench.root());
    bench.set("then", &seen);
    let host = bench.host();
    let mut execution = bench.execution(&host, &[], Path::new("/proc"));
    let name = std::os::unix::ffi::OsStringExt::from_vec(b"KESTRIKE_\xff".to_vec());
    execution.prepared.environment.push((name, "given".into()));
    let ran = run(&mut execution, &bench);
    assert_eq!((ran.halt, ran.failure.as_deref()), (None, None));
    assert_eq!(
        json::text(&ran.get("inputs")),
        r#"{"KESTRIKE_\udcff":"given"}"#
    );
    let seen = fs::read(bench.at("seen")).expect("the case wrote its environment");
    let mut lines = seen.split(|byte| *byte == b'\n');
    assert!(lines.any(|line| line == b"KESTRIKE_\xff=given"));
}

#[test]
fn a_case_passes_only_with_exit_0_and_one_summary_line_of_the_expected_count() {
    each(&[
        "summary-exit-3",
        "summary-failed",
        "summary-twice",
        "summary-none",
        "summary-two",
    ]);
}

const ADOPTER: &str = "KESTRIKE_TOOLS_HARDWARE_RUN_CASE_ADOPTER";
const ADOPTED: &str = "KESTRIKE_TOOLS_HARDWARE_RUN_CASE_ADOPTED";
const DESCENDANTS: &str =
    "a_member_left_in_the_group_of_a_passing_case_fails_the_case_and_is_contained";

/// The case runs two test processes down. The first makes itself a subreaper whose ended children
/// the kernel reaps at their exit, and starts the second, which replays the row. The member the
/// stand-in leaves becomes the first process's child at the leader's exit, so the kernel removes
/// the member at its SIGKILL, ahead of the lane's census of the group.
#[test]
fn a_member_left_in_the_group_of_a_passing_case_fails_the_case_and_is_contained() {
    if started_again(ADOPTED).is_some() {
        let ran = replayed("descendants");
        assert!(
            ran.held.is_empty() && ran.markers.is_empty(),
            "{:?}",
            ran.held
        );
        return;
    }
    let executable = std::env::current_exe().expect("the test executable is named");
    if started_again(ADOPTER).is_none() {
        rerun(
            Command::new(executable),
            module_path!(),
            DESCENDANTS,
            ADOPTER,
        );
        return;
    }
    let (one, zero): (libc::c_ulong, libc::c_ulong) = (1, 0);
    // SAFETY: `prctl` reads its four `c_ulong` operands after the option and no memory of the
    // caller.
    let set = unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, one, zero, zero, zero) };
    assert_eq!(set, 0, "this process is made a subreaper");
    // SAFETY: an all-zero `sigaction` is the default action with an empty mask, `sigaction` reads
    // it for the length of the call, and a null pointer asks for no earlier action.
    let reaping = unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_flags = libc::SA_NOCLDWAIT;
        libc::sigaction(libc::SIGCHLD, &action, std::ptr::null_mut())
    };
    assert_eq!(reaping, 0, "the kernel reaps this process's children");
    let mut replay = Command::new(executable);
    replay
        .args(["--exact", "--test-threads=1"])
        .arg(format!("hardware_run::case::tests::{DESCENDANTS}"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped());
    let start = Start::of(&mut replay, ADOPTED);
    let mut child = replay.spawn().expect("the replay starts");
    let mut printed = String::new();
    let mut output = child.stdout.take().expect("the replay's output is piped");
    let read = output.read_to_string(&mut printed);
    assert!(read.is_ok(), "{read:?}");
    let waited = child.wait().map_err(|error| error.raw_os_error());
    assert_eq!(waited.err(), Some(Some(libc::ECHILD)), "{printed}");
    assert!(printed.contains("test result: ok. 1 passed"), "{printed}");
    start.expect_taken();
}

/// The lane's hold writes `stopped` into the entry of a case whose leader has ended, where the
/// census of the ending step finds a member in its group. Where the group is gone behind the
/// hold's stop, the entry gains no `custody` and holds every member of a passing case beside.
/// The judge turns that entry down, and so does the lane: `after_case` fails the role with the
/// proof's line, in a role that holds no `kill` and in one that holds it. The same entry without
/// the member fails nothing.
///
/// The case rejects a lane that calls such a role credited, in either kind of role.
#[test]
fn a_case_whose_group_the_lane_stopped_behind_its_end_fails_the_role() {
    let proof = "every member stopped before custody was reported";
    let mut failures = Vec::new();
    for (role, status) in [("{}", 0), (r#"{"ready":"READY","kill":0}"#, -libc::SIGKILL)] {
        for stopped in [None, Some(proof)] {
            let bench = Bench::new("case-stopped", profile(role, "{}"));
            let host = bench.host();
            let mut execution = bench.execution(&host, &[], Path::new("/proc"));
            let case = object(&cases(execution.role())[0]).clone();
            let mut entry = parsed(r#"{"id":"the::case"}"#);
            if status != 0 {
                let killed = parsed(r#"{"kind":"killed","ordinal":1}"#);
                entry.insert("killed", Value::Object(killed));
            }
            if let Some(proof) = stopped {
                entry.insert("stopped", text(proof));
            }
            let id = Text::from("the::case");
            let (out, err) = (bench.at("out"), bench.at("err"));
            handed(&mut execution, &out, &err);
            let ended =
                execution.after_case(&case, &id, &mut entry, Some(status), &out, &err, false);
            assert!(ended.is_ok(), "{role}");
            failures.push(execution.first_failure().map(ToString::to_string));
        }
    }
    let failed = Some(format!(
        "the::case's process group was stopped by the lane: {proof}"
    ));
    assert_eq!(failures, [None, failed.clone(), None, failed]);
}

#[test]
fn a_witness_the_output_lacks_fails_the_case_with_each_witness_s_count() {
    let ran = replayed("witnesses");
    assert!(matches!(ran.get("witness_counts"), Value::Object(counts) if counts.len() == 3));
}

#[test]
fn a_kill_role_s_case_passes_only_where_the_lane_killed_it_with_its_witnesses_printed() {
    let killed = replayed("kill-killed");
    assert_eq!((killed.halt, killed.failure.as_deref()), (None, None));
    each(&["kill-short", "kill-exited"]);
    let stopped = replayed("kill-stopped");
    assert_eq!(stopped.get("reaped"), integer(-i64::from(libc::SIGKILL)));
}

fn killing(case: &str) -> Object {
    profile(r#"{"ready":"READY","kill":0}"#, case)
}

/// The lane reads the built process table. A second thread waits for the marker of the case's
/// group, writes a row of another member of that group in state `S` and gives the cue; the leader
/// prints its readiness line behind the cue, so the row stands when the lane sends SIGKILL.
#[test]
fn a_kill_role_s_group_that_outlives_its_sigkill_fails_the_case_and_is_held() {
    assert!(!mark(&document(), "outlived").is_empty());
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

/// `killed_at_its_point` runs a kill role's case whose leader leaves a member in its group
/// ahead of its readiness line, with the lane's boot identity at a FIFO: each marker the lane
/// writes by that identity waits in its read until a second thread writes one. The thread
/// answers the sentinel's write at the case's start, waits for the marker of the case's group
/// and then for the kill marker's read, which stands behind the kill's first read of the
/// group. Where `dead` holds, it sends the leader a SIGKILL of its own ahead of its second
/// answer and waits for the leader's end, so the lane's read just ahead of its send finds the
/// leader ended beside the living member.
fn killed_at_its_point(label: &str, dead: bool) -> Ran {
    let bench = Bench::new(label, killing(r#"{"witnesses":["READY"]}"#));
    bench.set("out", "");
    let then = format!(
        "/usr/bin/sleep 600 &\necho READY\nread line < '{}/cue'\n",
        bench.root()
    );
    bench.set("then", &then);
    let boot = bench.at("boot-fifo");
    fifo(&boot);
    let line = fs::read(&bench.place.boot).expect("the boot identity reads");
    let host = bench.host();
    let mut execution = bench.execution(&host, &[], Path::new("/proc"));
    let lane = execution.lane.as_mut().expect("the bench makes the lane");
    lane.boot.clone_from(&boot);
    let place = &bench.place;
    thread::scope(|scope| {
        scope.spawn(|| {
            let mut identity = writer(&boot);
            identity.write_all(&line).expect("the identity is written");
            drop(identity);
            let marked = || {
                let group = |name: &String| name.strip_suffix(".json")?.parse::<u32>().ok();
                place.markers().iter().find_map(group)
            };
            until("the lane marks the case's group", || marked().is_some());
            let pid = marked().expect("the group's marker stands");
            let mut identity = writer(&boot);
            if dead {
                let leader = libc::pid_t::try_from(pid).expect("a PID is positive");
                // SAFETY: `kill` takes no pointer, and this process holds the leader unreaped,
                // so the PID names the leader.
                let sent = unsafe { libc::kill(leader, libc::SIGKILL) };
                assert_eq!(sent, 0, "{}", std::io::Error::last_os_error());
                until("the leader ends by its signal", || {
                    held(pid).ok() == Some(Held::Ended(-libc::SIGKILL))
                });
            }
            identity.write_all(&line).expect("the identity is written");
        });
        run(&mut execution, &bench)
    })
}

/// A kill role is credited only where the lane's read just ahead of its send found the leader
/// running. The leader of the case
/// takes a SIGKILL of its own beside a living member of its group, between the kill's first
/// read of the group and its read just ahead of the send: the lane still kills the group and
/// appends the `killed` event, which holds the leader's status as `ended`, and the case exits
/// -9. The role fails, in the words of a case that was not killed at its declared point: that
/// kill did not end the leader. The control arm, a leader that runs at that read, leaves a
/// `killed` event with no such member and a credited case. A verdict that takes a `killed`
/// member beside an exit of -9 for the declared kill credits both arms.
#[test]
fn a_kill_role_whose_leader_had_ended_ahead_of_the_lane_s_kill_is_failed() {
    assert!(!mark(&document(), "kill-ended").is_empty());
    let ended = |ran: &Ran| match ran.get("killed") {
        Value::Object(killed) => {
            assert_eq!(killed.get("kind"), Some(&text("killed")), "{killed:?}");
            killed.get("ended").cloned()
        }
        other => panic!("the kill is recorded, not {other:?}"),
    };
    let sigkill = integer(-i64::from(libc::SIGKILL));
    let running = killed_at_its_point("case-kill-running", false);
    assert_eq!((running.halt, running.failure.as_deref()), (None, None));
    assert_eq!(
        (running.get("exit"), ended(&running)),
        (sigkill.clone(), None)
    );
    let dead = killed_at_its_point("case-kill-ended", true);
    assert_eq!(
        (dead.get("exit"), ended(&dead)),
        (sigkill.clone(), Some(sigkill)),
        "{:?}",
        dead.entry
    );
    assert_eq!(dead.kinds, ["start", "ready", "killed", "exit"]);
    dead.failed("the::case was not killed at its declared point; exit -9");
}

#[test]
fn an_evidence_path_with_a_trailing_slash_or_dot_names_its_regular_file() {
    each(&["evidence-slash", "evidence-dot"]);
}

#[test]
fn witnesses_declared_as_an_object_count_its_keys_and_a_number_is_a_fault() {
    replayed("witnesses-keyed");
    let ran = replayed("witnesses-number");
    assert_eq!(
        ran.failure.as_deref(),
        Some("the witnesses of the::case are no texts")
    );
}

#[test]
fn two_summary_counts_whose_sum_passes_the_integer_bound_end_the_role_as_a_fault() {
    assert!(!mark(&document(), "integer-bound").is_empty());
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

const DATA: &str = include_str!("case_recorded.json");

/// One family of a recorded document: its name, the pinned count of its rows, and the recorded
/// outputs each row holds. A row that is an object holds a member for each output, and a row that
/// is an array holds one item for each.
pub(crate) struct Family {
    pub(crate) name: &'static str,
    pub(crate) rows: usize,
    pub(crate) outputs: &'static [&'static str],
}

fn word<'a>(head: &'a Object, member: &str) -> Result<&'a str, String> {
    match head.get(member) {
        Some(Value::String(text)) => match text.to_str() {
            Some(text) if !text.is_empty() => Ok(text),
            _ => Err(format!("the head's {member} is empty or no UTF-8")),
        },
        _ => Err(format!("the head lacks its {member}")),
    }
}

fn held_to(head: &Object, blobs: &[(&str, &str)], marks: &[&str]) -> Result<(), String> {
    if word(head, "commit")? != COMMIT {
        return Err("the head names another commit".to_owned());
    }
    if word(head, "interpreter")? != INTERPRETER {
        return Err("the head names another interpreter".to_owned());
    }
    word(head, "machine")?;
    word(head, "command")?;
    if !word(head, "recorder")?.contains("--no-replace-objects") {
        return Err("the head's recorder reads no blob as stored".to_owned());
    }
    let Some(Value::Object(recorded)) = head.get("blobs") else {
        return Err("the head lacks its blobs".to_owned());
    };
    if recorded.len() != blobs.len() {
        return Err("the head names another count of blobs".to_owned());
    }
    for (path, blob) in blobs {
        if word(recorded, path).ok() != Some(*blob) {
            return Err(format!("the head names another blob of {path}"));
        }
    }
    let Some(Value::Object(named)) = head.get("in_source") else {
        return Err("the head lacks its in_source".to_owned());
    };
    if named.len() != marks.len() {
        return Err("the head names another count of marks".to_owned());
    }
    marks
        .iter()
        .try_for_each(|mark| word(named, mark).map(drop))
}

/// `admitted` parses `text`, which holds each member name once, and returns the document where its
/// head `source` names [`COMMIT`], [`INTERPRETER`], a machine, a command, a recorder program and
/// exactly `blobs`, the head's `in_source` holds exactly `marks`, the document holds exactly
/// `families` beside its head, each family holds its pinned count of rows, and each row holds its
/// outputs. `admitted` refuses a family pinned at no row.
pub(crate) fn admitted(
    text: &str,
    blobs: &[(&str, &str)],
    families: &[Family],
    marks: &[&str],
) -> Result<Object, String> {
    let document = match json::parse_unique(text) {
        Ok(Value::Object(document)) => document,
        Ok(_) => return Err("the document is no object".to_owned()),
        Err(error) => return Err(format!("the document does not parse: {error}")),
    };
    let Some(Value::Object(head)) = document.get("source") else {
        return Err("the document lacks its head".to_owned());
    };
    held_to(head, blobs, marks)?;
    if document.len() != families.len() + 1 {
        return Err("the document holds another count of families".to_owned());
    }
    for family in families {
        let Some(Value::Array(rows)) = document.get(family.name) else {
            return Err(format!("the document lacks its family {}", family.name));
        };
        if family.rows == 0 || rows.len() != family.rows {
            return Err(format!(
                "the family {} holds {} rows where {} are pinned",
                family.name,
                rows.len(),
                family.rows
            ));
        }
        for (at, row) in rows.iter().enumerate() {
            let lacks = |output: &str| format!("row {at} of {} lacks its {output}", family.name);
            match row {
                Value::Object(row) => {
                    if let Some(output) = family.outputs.iter().find(|name| row.get(name).is_none())
                    {
                        return Err(lacks(output));
                    }
                }
                Value::Array(items) if items.len() == family.outputs.len() => {}
                Value::Array(items) => {
                    return Err(lacks(family.outputs.get(items.len()).unwrap_or(&"width")));
                }
                _ => return Err(format!("row {at} of {} is no row", family.name)),
            }
        }
    }
    Ok(document)
}

/// `rows_of` returns the rows of an admitted document's family, each of which is an object.
pub(crate) fn rows_of(document: &Object, family: &str) -> Vec<Object> {
    let Some(Value::Array(rows)) = document.get(family) else {
        panic!("the admitted document holds the family {family}");
    };
    rows.iter()
        .map(|row| match row {
            Value::Object(row) => row.clone(),
            other => panic!("a row of {family} is an object, not {other:?}"),
        })
        .collect()
}

/// `output` returns the member `name` of a recorded row.
///
/// # Panics
///
/// The row lacks the member: an absent recorded output is no default.
pub(crate) fn output<'a>(row: &'a Object, name: &str) -> &'a Value {
    row.get(name)
        .unwrap_or_else(|| panic!("the row lacks its recorded {name}"))
}

/// `mark` returns the sentence under `name` of the head's `in_source`: the reason the replay's
/// source holds a value in the place of a recorded one.
///
/// # Panics
///
/// The head lacks the mark.
pub(crate) fn mark(document: &Object, name: &str) -> String {
    let Some(Value::Object(head)) = document.get("source") else {
        panic!("the admitted document holds its head");
    };
    let Some(Value::Object(marks)) = head.get("in_source") else {
        panic!("the admitted head holds its marks");
    };
    match word(marks, name) {
        Ok(reason) => reason.to_owned(),
        Err(error) => panic!("the mark {name}: {error}"),
    }
}

/// `each_alteration_is_refused` holds [`admitted`] to the document `text`, which it admits as it
/// stands. It refuses the document with another commit, interpreter, recorder or blob, with a blob
/// or a mark added or removed, without its machine or command, with a member named twice, with a
/// family added, removed, emptied or short of its last row, with an output of a row removed, and
/// with a family pinned at no row.
pub(crate) fn each_alteration_is_refused(
    text: &str,
    blobs: &[(&str, &str)],
    families: &[Family],
    marks: &[&str],
) {
    let judged = |document: &Object, families: &[Family]| {
        admitted(
            &json::text(&Value::Object(document.clone())),
            blobs,
            families,
            marks,
        )
    };
    let whole = admitted(text, blobs, families, marks).unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(judged(&whole, families), Ok(whole.clone()));
    let part = |document: &mut Object, name: &str| match document.get_mut(name) {
        Some(Value::Object(part)) => std::mem::take(part),
        other => panic!("{name} is an object, not {other:?}"),
    };
    let headed = |change: &dyn Fn(&mut Object)| {
        let mut document = whole.clone();
        let mut head = part(&mut document, "source");
        change(&mut head);
        document.insert("source", Value::Object(head));
        judged(&document, families)
    };
    let zeros = || text_of(&"0".repeat(40));
    for member in ["commit", "interpreter", "recorder", "blobs", "in_source"] {
        assert!(
            headed(&|head| drop(head.remove(member))).is_err(),
            "{member}"
        );
        assert!(
            headed(&|head| head.insert(member, zeros())).is_err(),
            "{member}"
        );
    }
    for member in ["machine", "command"] {
        assert!(
            headed(&|head| drop(head.remove(member))).is_err(),
            "{member}"
        );
        assert!(
            headed(&|head| head.insert(member, text_of(""))).is_err(),
            "{member}"
        );
    }
    for (member, name, other) in [
        ("blobs", blobs[0].0, zeros()),
        ("in_source", marks[0], text_of("")),
    ] {
        let within = |change: &dyn Fn(&mut Object)| {
            headed(&|head| {
                let mut inner = part(head, member);
                change(&mut inner);
                head.insert(member, Value::Object(inner));
            })
        };
        assert!(
            within(&|inner| inner.insert(name, other.clone())).is_err(),
            "{member}"
        );
        assert!(
            within(&|inner| drop(inner.remove(name))).is_err(),
            "{member}"
        );
        assert!(
            within(&|inner| inner.insert("another", zeros())).is_err(),
            "{member}"
        );
    }
    let twice = format!("{{\"source\": 1, {}", &text[1..]);
    assert!(admitted(&twice, blobs, families, marks).is_err());
    let with = |name: &str, rows: Option<Vec<Value>>| {
        let mut document = whole.clone();
        match rows {
            Some(rows) => document.insert(name, Value::Array(rows)),
            None => drop(document.remove(name)),
        }
        judged(&document, families)
    };
    assert!(with("another", Some(Vec::new())).is_err());
    for family in families {
        let Some(Value::Array(rows)) = whole.get(family.name) else {
            panic!("the admitted document holds {}", family.name);
        };
        assert!(with(family.name, None).is_err(), "{}", family.name);
        assert!(
            with(family.name, Some(Vec::new())).is_err(),
            "{}",
            family.name
        );
        let short = rows[..rows.len() - 1].to_vec();
        assert_eq!(
            with(family.name, Some(short)),
            Err(format!(
                "the family {} holds {} rows where {} are pinned",
                family.name,
                rows.len() - 1,
                rows.len()
            ))
        );
        for output in family.outputs {
            let mut lacking = rows.clone();
            match &mut lacking[0] {
                Value::Object(row) => drop(row.remove(output)),
                Value::Array(items) => drop(items.pop()),
                other => panic!("a row, not {other:?}"),
            }
            assert!(with(family.name, Some(lacking)).is_err(), "{output}");
        }
        let none = [Family {
            name: family.name,
            rows: 0,
            outputs: family.outputs,
        }];
        let mut alone = Object::new();
        alone.insert(
            "source",
            whole.get("source").cloned().unwrap_or(Value::Null),
        );
        alone.insert(family.name, Value::Array(Vec::new()));
        assert_eq!(
            judged(&alone, &none),
            Err(format!(
                "the family {} holds 0 rows where 0 are pinned",
                family.name
            ))
        );
    }
}

fn text_of(words: &str) -> Value {
    Value::String(Text::from(words))
}

const FAMILIES: [Family; 1] = [Family {
    name: "cases",
    rows: 47,
    outputs: &[
        "name", "halt", "failure", "entry", "kinds", "markers", "held",
    ],
}];

/// The marks of the head's `in_source`, one for each value this file holds in the place of a
/// recorded one.
const MARKS: [&str; 9] = [
    "after-signal",
    "evidence-closed",
    "integer-bound",
    "kill-ended",
    "listing-signal",
    "mappings-unchanged",
    "outlived",
    "reaped",
    "witnesses-number",
];

fn document() -> Object {
    admitted(DATA, &SCRIPTS, &FAMILIES, &MARKS).unwrap_or_else(|error| panic!("{error}"))
}

#[test]
fn the_document_of_another_provenance_or_short_of_a_row_or_an_output_is_refused() {
    each_alteration_is_refused(DATA, &SCRIPTS, &FAMILIES, &MARKS);
}

fn recorded(name: &str) -> Object {
    let rows = rows_of(&document(), "cases");
    let mut named = rows
        .into_iter()
        .filter(|row| output(row, "name") == &text(name));
    let row = named
        .next()
        .unwrap_or_else(|| panic!("no recorded row {name}"));
    assert!(named.next().is_none(), "two recorded rows {name}");
    row
}

fn said(value: &Value) -> String {
    match value {
        Value::String(text) => text.to_string(),
        other => panic!("a recorded text, not {other:?}"),
    }
}

fn members(row: &Object, name: &str) -> Vec<(String, Value)> {
    match row.get(name) {
        None => Vec::new(),
        Some(Value::Object(members)) => members
            .iter()
            .map(|(name, value)| (name.to_string(), value.clone()))
            .collect(),
        Some(other) => panic!("the row's {name} is an object, not {other:?}"),
    }
}

/// `laid` builds the bench of a recorded row: the row's role, case and profile members, its files,
/// FIFOs and permission bits under the scratch directory, the events it publishes ahead of the
/// case, and its controller.
fn laid(row: &Object) -> Bench {
    let part = |name: &str| row.get(name).map_or_else(|| "{}".to_owned(), json::text);
    let mut declared = profile(&part("role"), &part("case"));
    for (name, value) in members(row, "profile") {
        declared.insert(name, value);
    }
    let label = format!("case-{}", said(output(row, "name")));
    let mut bench = Bench::new(&label, declared);
    let root = bench.root().to_owned();
    for (file, lines) in members(row, "files") {
        bench.set(&file, &said(&lines).replace("{root}", &root));
    }
    if let Some(Value::Array(names)) = row.get("fifos") {
        for name in names {
            fifo(&bench.at(&said(name)));
        }
    }
    for (file, mode) in members(row, "modes") {
        let bits = json::text(&mode).parse::<u32>().expect("permission bits");
        fs::set_permissions(bench.at(&file), fs::Permissions::from_mode(bits))
            .expect("the mode is set");
    }
    if let Some(Value::Array(events)) = row.get("published") {
        for event in events {
            let Value::Array(pair) = event else {
                panic!("a published event is a role and a kind, not {event:?}");
            };
            publish(&bench, &said(&pair[0]), &said(&pair[1]));
        }
    }
    if let Some(Value::String(controller)) = row.get("controller") {
        bench.args.controller = Some(controller.clone());
    }
    bench
}

/// `numbered` returns `text` with each whole number `number` replaced by `456789`.
fn numbered(text: &str, number: &str) -> String {
    let word = |byte: Option<&u8>| byte.is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_');
    let bytes = text.as_bytes();
    let (mut shown, mut at) = (String::new(), 0);
    while let Some(found) = text[at..].find(number) {
        let (start, end) = (at + found, at + found + number.len());
        let whole = !word(start.checked_sub(1).and_then(|before| bytes.get(before)))
            && !word(bytes.get(end));
        shown.push_str(&text[at..start]);
        shown.push_str(if whole { "456789" } else { number });
        at = end;
    }
    shown.push_str(&text[at..]);
    shown
}

/// `leveled` replaces what a recorder replaces in a recorded value: the scratch directory by
/// `{root}`, the case's process group by 456789, and each event's host name and two clock readings
/// by null.
fn leveled(value: &Value, root: &str, group: Option<&str>) -> Value {
    match value {
        Value::Object(object) => {
            let mut shown = Object::new();
            for (name, member) in object.iter() {
                shown.insert(name.clone(), leveled(member, root, group));
            }
            if shown.get("monotonic_ns").is_some() {
                for incidental in ["host", "monotonic_ns", "wall_diagnostic"] {
                    let read = shown.get(incidental);
                    assert!(
                        read.is_some_and(|read| *read != Value::Null),
                        "{incidental}"
                    );
                    shown.insert(incidental, Value::Null);
                }
            }
            Value::Object(shown)
        }
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| leveled(item, root, group))
                .collect(),
        ),
        Value::String(words) => match words.to_str() {
            Some(words) => {
                let words = words.replace(root, "{root}");
                text(&group.map_or(words.clone(), |group| numbered(&words, group)))
            }
            None => value.clone(),
        },
        Value::Integer(_) if group == Some(json::text(value).as_str()) => integer(456_789),
        other => other.clone(),
    }
}

/// `agrees` compares what the tool left with each recorded output of `row` but those of `own`,
/// which the tool states in its own words. A name `entry.<member>` of `own` is a member that the
/// tool's entry holds and the comparison leaves out, and `entry.<member>.<inner>` one that the
/// object under `<member>` of that entry holds.
fn agrees(row: &Object, ran: &Ran, own: &[&str]) {
    let name = said(output(row, "name"));
    let asked = match ran.entry.get("containment") {
        Some(Value::Object(containment)) => match containment.get("requested") {
            Some(Value::Object(request)) => request.get("pid").map(json::text),
            _ => None,
        },
        _ => None,
    };
    let group = asked.or_else(|| ran.held.first().map(|(group, _)| group.to_string()));
    let mut entry = ran.entry.clone();
    if let Some(seconds) = entry.get("seconds") {
        assert!(
            matches!(seconds, Value::Float(_) | Value::Integer(_)),
            "{name}"
        );
        entry.insert("seconds", Value::Null);
    }
    for member in own.iter().filter_map(|own| own.strip_prefix("entry.")) {
        let removed = match member.split_once('.') {
            None => entry.remove(member),
            Some((holder, inner)) => match entry.get_mut(holder) {
                Some(Value::Object(holder)) => holder.remove(inner),
                _ => None,
            },
        };
        assert!(removed.is_some(), "{name}: {member}");
    }
    let texts = |items: Vec<String>| Value::Array(items.iter().map(|item| text(item)).collect());
    let left = [
        (
            "halt",
            ran.halt
                .map_or(Value::Null, |code| integer(i64::from(code))),
        ),
        ("failure", ran.failure.as_deref().map_or(Value::Null, text)),
        ("entry", Value::Object(entry)),
        ("kinds", texts(ran.kinds.clone())),
        ("markers", texts(ran.markers.clone())),
        (
            "held",
            texts(ran.held.iter().map(|(_, held)| held.to_string()).collect()),
        ),
    ];
    for (member, value) in left {
        if own.contains(&member) {
            continue;
        }
        assert_eq!(
            json::text_sorted(&leveled(&value, &ran.root, group.as_deref())),
            json::text_sorted(output(row, member)),
            "{name}: {member}"
        );
    }
}

/// `ran_on` runs the case of the recorded row `row` on its bench with the row's environment and
/// registry rows, and holds the lines of the file the row reads to the recorded ones.
fn ran_on(row: &Object, bench: &Bench) -> Ran {
    let pairs = members(row, "environment");
    let values: Vec<String> = pairs.iter().map(|(_, value)| said(value)).collect();
    let given: Vec<(&str, &str)> = pairs
        .iter()
        .zip(&values)
        .map(|((name, _), value)| (name.as_str(), value.as_str()))
        .collect();
    let host = bench.host();
    let mut execution = bench.execution(&host, &given, Path::new("/proc"));
    if let Some(Value::Object(rows)) = row.get("rows") {
        execution.rows = rows.clone();
    }
    let ran = run(&mut execution, bench);
    if let Some(file) = row.get("reads") {
        let lines = fs::read_to_string(bench.at(&said(file))).expect("the case wrote the file");
        let mut seen: Vec<Value> = lines
            .lines()
            .filter(|line| {
                !["PWD=", "SHLVL=", "_="]
                    .iter()
                    .any(|own| line.starts_with(own))
            })
            .map(text)
            .collect();
        seen.sort_by_key(json::text);
        assert_eq!(&Value::Array(seen), output(row, "seen"), "seen");
    }
    ran
}

/// `held_to_row` runs the row's case and holds what the tool left to each recorded output but
/// those [`OWN`] names for the row, each of which stands under a mark of the head.
fn held_to_row(row: &Object, bench: &Bench) -> Ran {
    let name = said(output(row, "name"));
    let ran = ran_on(row, bench);
    let own = OWN.iter().find(|(row, _, _)| *row == name);
    if let Some((_, _, reason)) = own {
        assert!(!mark(&document(), reason).is_empty());
    }
    agrees(row, &ran, own.map_or(&[], |(_, own, _)| own));
    ran
}

/// `replayed` lays the recorded row `name`, runs its case and holds what the tool left to the row.
fn replayed(name: &str) -> Ran {
    let row = recorded(name);
    held_to_row(&row, &laid(&row))
}

/// Every row runs here but four, each of which a case of its own runs once: the two rows that
/// record a signal, the row that closes a file to its reader, and the row `descendants`, whose
/// result holds only where the system has reaped the killed member before the lane reads the
/// group again.
#[test]
fn each_recorded_row_gives_the_recorded_verdict_entry_events_and_markers() {
    let rows = rows_of(&document(), "cases");
    let mut ran = 0;
    for row in &rows {
        let name = said(output(row, "name"));
        if row.get("signal").is_none() && row.get("modes").is_none() && name != "descendants" {
            replayed(&name);
            ran += 1;
        }
    }
    assert_eq!(ran, FAMILIES[0].rows - 4);
}

/// The path of a file of the run directory, as a failure's sentence writes it under `{root}`.
const RUN: &str = "{root}/artifacts/ci-7-1-hardware-host-pair-owner";

/// The stand-in puts a FIFO at the name of its own first listing and exits 0, so the lane's
/// reader does not return that listing. The role fails by a sentence that names the listing, and
/// the entry records neither count and no command. A lane that takes the unread listing as an
/// empty one records `listed` as 0 and fails by the count it did not establish.
#[test]
fn a_listing_the_lane_cannot_read_fails_the_case_unstarted_and_records_no_count() {
    let ran = went("listing-unread", plain(), &[], |bench| {
        let listing = format!("{}/the-case.listed", RUN.replace("{root}", bench.root()));
        let replace =
            format!("#!/bin/sh\n/usr/bin/unlink '{listing}' && /usr/bin/mkfifo '{listing}'\n");
        crate::fixtures::tests::script(&bench.at("exe"), &replace);
    });
    ran.failed(&format!(
        "the::case has a listing at '{RUN}/the-case.listed' that cannot be read"
    ));
    assert_eq!(
        ran.names(),
        ["expected", "id", "registry_cause", "restoration"]
    );
}

/// A profile whose evidence the variable `KESTRIKE_ABRUPT_DEATH_EVIDENCE` names.
fn gated() -> Object {
    let mut gated = plain();
    gated.insert("evidence", text("KESTRIKE_ABRUPT_DEATH_EVIDENCE"));
    gated
}

/// The evidence variable holds `Cargo.toml`, which names a regular file from the directory the
/// cases run in. The role fails by the words of a relative path input, and the entry holds no
/// `evidence` and no input. A lane that opens the text as it stands digests the package's
/// manifest and records it under a path that names no file without the lane's directory.
#[test]
fn a_relative_evidence_path_fails_the_case_unstarted_and_is_not_opened() {
    let named = Path::new("Cargo.toml");
    assert!(named.is_file(), "the cases run in the package's directory");
    let variable = [("KESTRIKE_ABRUPT_DEATH_EVIDENCE", "Cargo.toml")];
    let ran = went("evidence-relative", gated(), &variable, |_| {});
    ran.failed(
        "the::case names a relative KESTRIKE_ABRUPT_DEATH_EVIDENCE 'Cargo.toml'; the lane takes an \
         absolute path",
    );
    let unstarted = [
        "expected",
        "id",
        "ignored",
        "listed",
        "registry_cause",
        "restoration",
    ];
    assert_eq!(ran.names(), unstarted);
}

/// The SHA-256 of no byte, as FIPS 180-4 gives it for the empty message.
const NO_BYTE_SHA256: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

/// The digest reads up to the length the evidence file's descriptor reports when it begins, and
/// no further. This process's `stat` record under `/proc` reports a length of 0 and gives bytes
/// to a read, so its digest is that of no byte: a digest that reads to the end of the file gives
/// another. The kernel's list of online processors under `/sys` reports more bytes than a read
/// gives, so its read ends short of the captured length and the digest is refused with the count
/// it reached. With a signal recorded in the role's interrupt, the digest of a file of three
/// blocks ends ahead of its first block and gives the signal, where a digest that asks no
/// interrupt gives the file's digest; with none recorded it gives the digest of the bytes the
/// case wrote.
#[test]
fn the_evidence_digest_reads_to_the_length_it_captured_and_ends_at_a_recorded_signal() {
    let quiet = Interrupt::new();
    let open = |path: &str| File::open(path).unwrap_or_else(|error| panic!("{path}: {error}"));
    let (grown, short) = ("/proc/self/stat", "/sys/devices/system/cpu/online");
    let held = |path: &str| fs::read(path).expect("the file reads").len();
    let reported = |file: &File| file.metadata().expect("the status reads").len();
    assert!(held(grown) > 0 && reported(&open(grown)) == 0);
    let digest = super::evidence_digest(&open(grown), &quiet).expect("the digest ends");
    assert_eq!(digest, Ok(NO_BYTE_SHA256.to_owned()));
    let (file, held) = (open(short), held(short));
    let reported = reported(&file);
    assert!(u64::try_from(held).is_ok_and(|held| held < reported));
    let refused = super::evidence_digest(&file, &quiet).expect_err("a short file is refused");
    let ended = format!("it ended at {held} of {reported} bytes");
    assert_eq!(refused.to_string(), ended);
    let scratch = crate::paths::tests::Scratch::new("evidence-digest");
    let (evidence, bytes) = (scratch.0.join("evidence"), vec![0x5a; 3 << 20]);
    fs::write(&evidence, &bytes).expect("the evidence is written");
    let file = File::open(&evidence).expect("the evidence opens");
    let whole = super::evidence_digest(&file, &quiet).expect("the digest ends");
    assert_eq!(whole, Ok(crate::python::hexdigest(&bytes)));
    let signalled = Interrupt::new();
    signalled.record(libc::SIGTERM);
    let file = File::open(&evidence).expect("the evidence opens");
    let stopped = super::evidence_digest(&file, &signalled).expect("the digest ends");
    assert_eq!(stopped, Err(libc::SIGTERM));
}

/// A signal recorded while the lane digests the evidence ends the digest and leaves the case
/// unstarted: the role fails by the words of a signal ahead of a start, and the entry holds no
/// `evidence`, no input and no command. The evidence file is a hole of 4 GiB, and a second thread
/// records the signal once a descriptor of this process names that file, which the lane opens for
/// the digest alone. A lane whose digest asks no interrupt reads the hole to its end, records the
/// evidence and the inputs, and meets the signal only at its check ahead of the start.
#[test]
fn a_signal_recorded_during_the_evidence_digest_leaves_the_case_unstarted() {
    let bench = Bench::new("evidence-signal", gated());
    let evidence = bench.at("evidence");
    let hole = File::create(&evidence).expect("the evidence file is made");
    crate::hit_gate::test_support::sparse(&hole, 4 << 30);
    drop(hole);
    let wanted = fs::metadata(&evidence).expect("the evidence file's status reads");
    let open = || {
        let entries = fs::read_dir("/proc/self/fd").expect("this process's descriptors list");
        let same = |entry: fs::DirEntry| {
            fs::metadata(entry.path())
                .is_ok_and(|held| (held.dev(), held.ino()) == (wanted.dev(), wanted.ino()))
        };
        entries.filter_map(Result::ok).any(same)
    };
    let host = bench.host();
    let variable = [("KESTRIKE_ABRUPT_DEATH_EVIDENCE", "{root}/evidence")];
    let mut execution = bench.execution(&host, &variable, Path::new("/proc"));
    let interrupt = &bench.interrupt;
    let ran = thread::scope(|scope| {
        scope.spawn(move || {
            until("the lane opens the evidence file", open);
            interrupt.record(libc::SIGTERM);
        });
        run(&mut execution, &bench)
    });
    ran.failed("interrupted by signal 15 before the::case started");
    let unstarted = [
        "expected",
        "id",
        "ignored",
        "listed",
        "registry_cause",
        "restoration",
    ];
    assert_eq!(ran.names(), unstarted);
}

/// The stand-in prints the role's closing line on one stream and the passing summary on the
/// other, takes the name of the first stream's transcript away, writes a regular file there that
/// holds no closing line, and exits 0. The lane holds a handle of the file it made for the case,
/// so the file it opens at that name behind the case is another: the role fails by a sentence
/// that names the transcript, and the entry holds none of `summary`, `executed`,
/// `witness_counts`, `missing_witnesses` and `closed`. A lane that reads a transcript by its name
/// alone takes the planted file, records `closed` as null and fails nothing. The planted file
/// stands as a null in the entry's `transcripts`, beside the passing line of the stream the
/// lane read.
#[test]
fn a_file_put_at_a_transcript_s_name_fails_the_case_and_is_not_read_as_the_transcript() {
    let passing = "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; \
                   finished in 0.00s";
    for (stream, printed, other) in [("stdout", "out", "err"), ("stderr", "err", "out")] {
        let ran = went(&format!("replaced-{stream}"), closing(), &[], |bench| {
            let run = RUN.replace("{root}", bench.root());
            let transcript = format!("{run}/the-case.{stream}");
            bench.set(printed, &format!("{CLOSING}\n"));
            bench.set(other, PASSED);
            let replace = format!(
                "/usr/bin/unlink '{transcript}' && echo planted > '{transcript}'\nexit 0\n"
            );
            bench.set("then", &replace);
        });
        ran.failed(&format!(
            "the::case has a transcript at '{RUN}/the-case.{stream}' that is not the file the lane \
             gave the case"
        ));
        let members = [
            "command",
            "end",
            "exit",
            "expected",
            "id",
            "ignored",
            "inputs",
            "listed",
            "mappings",
            "mappings_after",
            "registry_cause",
            "restoration",
            "seconds",
            "start",
            "transcripts",
        ];
        assert_eq!(ran.names(), members, "{stream}");
        assert_eq!(ran.get("exit"), integer(0), "{stream}");
        let read = |name: &str| match name == stream {
            true => "null".to_owned(),
            false => format!(r#"["{passing}"]"#),
        };
        let transcripts = format!(
            r#"{{"stdout":{},"stderr":{}}}"#,
            read("stdout"),
            read("stderr")
        );
        let transcripts = Value::Object(parsed(&transcripts));
        assert_eq!(ran.get("transcripts"), transcripts, "{stream}");
    }
}

/// A transcript of one byte more than the budget of a transcript fails the role behind the case
/// by a sentence with its path and the budget, and the entry holds none of the five members read
/// from a transcript: no part of the file is read as what the case printed. The transcript is
/// the passing summary with a hole behind it. A lane that reads a transcript to its end records
/// that summary and fails nothing. The entry's `transcripts` holds a null for that stream, and
/// no line for standard error, which the lane read and which printed none.
#[test]
fn a_transcript_past_the_budget_fails_the_case_and_no_part_of_it_is_read() {
    let bench = Bench::new("transcript-budget", plain());
    let host = bench.host();
    let mut execution = bench.execution(&host, &[], Path::new("/proc"));
    let case = object(&cases(execution.role())[0]).clone();
    let mut entry = parsed(r#"{"id":"the::case"}"#);
    let id = Text::from("the::case");
    let (out, err) = (bench.at("out"), bench.at("err"));
    let past = u64::try_from(crate::hardware_host::TRANSCRIPT_BYTES).expect("the budget fits") + 1;
    let hole = OpenOptions::new().write(true).open(&out);
    crate::hit_gate::test_support::sparse(&hole.expect("the transcript opens"), past);
    handed(&mut execution, &out, &err);
    let ended = execution.after_case(&case, &id, &mut entry, Some(0), &out, &err, false);
    assert!(ended.is_ok());
    let failure = execution.first_failure().map(ToString::to_string);
    let long = format!(
        "the::case has a transcript at '{}/out' that is longer than 67108864 bytes",
        bench.root()
    );
    assert_eq!(failure, Some(long));
    assert!(entry.remove("end").is_some());
    let half = r#"{"id":"the::case","exit":0,"transcripts":{"stdout":null,"stderr":[]}}"#;
    assert_eq!(entry, parsed(half));
}
