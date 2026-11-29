use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command as Child, Stdio};

use super::RULES;
use crate::gameday::constants::{ATTEMPTS_MAX, CATALOG, FILE_LIMIT, OBSERVATION_FILES, PROFILES};
use crate::gameday::test_support::{
    Fixture, Judging, SET_BUDGETS, aborted, field, field_mut, gd2, held, int, list_mut, names,
    planted, profiles, results, simulation, text, tree, update, value,
};
use crate::gameday::{
    Command, FleetBounds, RecordDisk, RecordFiles, Unrecorded, check_target, command, encode,
    load_evidence, read_evidence, run, write_record,
};
use crate::host_stop::Files;
use crate::json::{Value, parse_strict};
use crate::paths::tests::{Scratch, names_in};
use crate::python::hexdigest;
use crate::text::Text;

fn held_dir() -> PathBuf {
    tree().join("scripts/gameday-fixtures/held")
}

fn bounds() -> FleetBounds {
    FleetBounds::new(&tree(), FILE_LIMIT).expect("the top holds no NUL")
}

fn judged_run(
    judging: &Judging,
    evidence: &Path,
    record: &Path,
    files: &impl RecordFiles,
) -> Result<u8, Unrecorded> {
    run(
        evidence.as_os_str(),
        record.as_os_str(),
        &judging.catalog,
        &profiles(),
        &bounds(),
        files,
    )
}

fn refused(outcome: Result<u8, Unrecorded>, words: &str) -> Unrecorded {
    let unrecorded = outcome.expect_err("the run writes no judged record");
    let line = unrecorded.line().to_string();
    assert!(line.contains(words), "{line} holds {words}");
    unrecorded
}

fn mode(path: &Path) -> u32 {
    fs::symlink_metadata(path)
        .expect("the record stands")
        .permissions()
        .mode()
        & 0o777
}

fn eio() -> io::Error {
    io::Error::from_raw_os_error(libc::EIO)
}

type DirectoryEdit<'e> = &'e dyn Fn(&Path);
type BoxedPlant = Box<dyn Fn(&mut Fixture)>;

#[derive(Default)]
struct Fake {
    syncs: RefCell<VecDeque<Result<(), i32>>>,
    synced: Cell<usize>,
    order: RefCell<Vec<&'static str>>,
    kept: Option<OsString>,
    failing_close: bool,
    closed: Cell<usize>,
    link: Option<i32>,
    swap: RefCell<Option<Box<dyn FnOnce()>>>,
    panicking: bool,
    panicking_sync: bool,
    failing_file_close: bool,
}

impl Fake {
    fn with_syncs(plan: &[Result<(), i32>]) -> Self {
        Self {
            syncs: RefCell::new(plan.iter().copied().collect()),
            ..Self::default()
        }
    }

    fn sync(&self, kind: &'static str, real: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
        self.synced.set(self.synced.get() + 1);
        self.order.borrow_mut().push(kind);
        match self.syncs.borrow_mut().pop_front() {
            Some(Err(code)) => Err(io::Error::from_raw_os_error(code)),
            Some(Ok(())) | None => real(),
        }
    }
}

impl Files for Fake {
    fn fsync(&self, file: &File) -> io::Result<()> {
        assert!(!self.panicking_sync, "planted");
        self.sync("file sync", || RecordDisk.fsync(file))
    }

    fn fsync_directory(&self, directory: &File) -> io::Result<()> {
        self.sync("dir sync", || RecordDisk.fsync_directory(directory))
    }

    fn unlink(&self, directory: &File, name: &OsStr) -> io::Result<()> {
        self.order.borrow_mut().push("unlink");
        if self.kept.as_deref() == Some(name) {
            return Err(eio());
        }
        RecordDisk.unlink(directory, name)
    }
}

impl RecordFiles for Fake {
    fn create_new(&self, directory: &File, name: &OsStr) -> io::Result<File> {
        assert!(!self.panicking, "planted");
        if let Some(swap) = self.swap.borrow_mut().take() {
            swap();
        }
        RecordDisk.create_new(directory, name)
    }

    fn link_name(&self, directory: &File, from: &OsStr, to: &OsStr) -> io::Result<()> {
        self.order.borrow_mut().push("link");
        match self.link {
            Some(code) => Err(io::Error::from_raw_os_error(code)),
            None => RecordDisk.link_name(directory, from, to),
        }
    }

    fn close(&self, file: File) -> io::Result<()> {
        let directory = file.metadata().is_ok_and(|status| status.is_dir());
        if directory {
            self.closed.set(self.closed.get() + 1);
        }
        if !directory {
            self.order.borrow_mut().push("close");
        }
        RecordDisk.close(file)?;
        let failing = if directory {
            self.failing_close
        } else {
            self.failing_file_close
        };
        if failing {
            return Err(eio());
        }
        Ok(())
    }
}

fn lexists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

fn written(root: &Path, fixture: &Fixture) -> PathBuf {
    fixture.write(root);
    root.to_path_buf()
}

fn tracked_command<'a>(
    evidence: &'a Path,
    record: &'a Path,
    catalog: &'a Path,
    profiles: &'a Path,
) -> Command<'a> {
    Command {
        evidence: evidence.as_os_str(),
        record: record.as_os_str(),
        catalog,
        profiles,
        identity: false,
    }
}

#[test]
fn the_committed_directory_ends_completed_held_and_two_runs_write_equal_bytes() {
    for judging in Judging::both() {
        let scratch = Scratch::new("gameday-record");
        let expected_mode = 0o666 & !crate::plants::umask().expect("the umask reads");
        let mut bytes = Vec::new();
        for name in ["one.json", "two.json"] {
            let path = scratch.0.join(name);
            assert_eq!(judged_run(&judging, &held_dir(), &path, &RecordDisk), Ok(0));
            bytes.push(fs::read(&path).expect("the record reads"));
            assert_eq!(mode(&path), expected_mode);
        }
        assert_eq!(bytes[0], bytes[1]);
        let record = parse_strict(std::str::from_utf8(&bytes[0]).expect("UTF-8")).expect("JSON");
        assert_eq!(bytes[0], encode(&record).expect("the record encodes"));
        let package = held("package.json");
        for key in ["id", "kind", "revision", "date"] {
            assert_eq!(field(&record, key), field(&package, key), "{key}");
        }
        let pair = ["run_status", "verdict", "mode"].map(|key| field(&record, key).clone());
        assert_eq!(pair, [text("COMPLETED"), text("HELD"), text("causal")]);
        assert_eq!(*field(&record, "result"), text("held on 11 rules"));
        let every: Vec<&str> = RULES.iter().map(|rule| rule.name).collect();
        assert_eq!(results(&record, "held"), names(&every));
        let manifest = fs::read(held_dir().join("package.json")).expect("the package reads");
        assert_eq!(
            *field(&record, "package_sha256"),
            text(&hexdigest(&manifest))
        );
        let seal = fs::read(held_dir().join("injection/collected.json")).expect("the seal reads");
        let sealed = held("injection/collected.json");
        let seal_value = value(&format!(
            r#"{{"sha256": "{}", "time": {}}}"#,
            hexdigest(&seal),
            crate::json::line(field(&sealed, "time"))
        ));
        assert_eq!(*field(&record, "seal"), seal_value);
        let set = *field(
            field(field(&judging.catalog, "budgets"), "origin-load"),
            "value",
        ) != Value::Null;
        let mut budgets = crate::json::Object::new();
        for (budget, value_set) in SET_BUDGETS {
            let (value, source) = if set {
                (int(value_set), "catalog")
            } else {
                (
                    field(field(&package, "working_budgets"), budget).clone(),
                    "package",
                )
            };
            let mut entry = crate::json::Object::new();
            entry.insert("value", value);
            entry.insert("source", text(source));
            budgets.insert(budget, Value::Object(entry));
        }
        let budgets = Value::Object(budgets);
        assert_eq!(
            crate::json::text_sorted(field(&record, "budgets")),
            crate::json::text_sorted(&budgets)
        );
        let note = crate::python::str_of(field(&package, "note")).to_string();
        assert!(note.contains("synthetic"), "{note}");
        let roles = held("injection/roles.json");
        let target = field(field(&package, "target"), "host");
        let Value::Object(shards) = field(&roles, "shards") else {
            panic!("the roles hold shards")
        };
        let owned: Vec<String> = shards
            .iter()
            .filter(|(_, role)| field(role, "owner") == target)
            .map(|(shard, _)| shard.to_string())
            .collect();
        let Value::Array(witness) = field(&package, "witness") else {
            panic!("the package lists its witness keys")
        };
        let mut witnessed: Vec<String> = witness
            .iter()
            .map(|key| crate::python::str_of(field(key, "shard")).to_string())
            .collect();
        witnessed.sort();
        witnessed.dedup();
        assert_eq!(witnessed, owned);
    }
}

#[test]
fn a_directory_holding_a_link_or_another_directory_is_refused() {
    let link = |root: &Path| {
        fs::rename(root.join("blockers.jsonl"), root.join("elsewhere")).expect("renamed");
        symlink("elsewhere", root.join("blockers.jsonl")).expect("linked");
    };
    let outer = |root: &Path| fs::create_dir(root.join("records-old")).expect("made");
    let inner = |root: &Path| fs::create_dir(root.join("records/old")).expect("made");
    let edits: [(DirectoryEdit<'_>, &str); 3] = [
        (&link, "a link or a special file"),
        (&outer, "no directory of the layout"),
        (&inner, "no directory of the layout"),
    ];
    let judging = Judging::blocked_alone();
    for (edit, words) in edits {
        let scratch = Scratch::new("gameday-record");
        let root = written(&scratch.0.join("evidence"), &Fixture::held());
        edit(&root);
        let record = scratch.0.join("record.json");
        refused(judged_run(&judging, &root, &record, &RecordDisk), words);
        assert!(!lexists(&record), "{words}");
    }
    let scratch = Scratch::new("gameday-record");
    let root = written(&scratch.0.join("evidence"), &Fixture::held());
    let record = scratch.0.join("record.json");
    assert_eq!(judged_run(&judging, &root, &record, &RecordDisk), Ok(0));
    assert!(lexists(&record), "the unedited directory gives a record");
}

/// The judge resolves an empty evidence path to the working directory for the record containment
/// check before it validates the evidence path.
#[test]
fn an_existing_record_path_or_one_inside_the_evidence_is_refused_and_left_as_it_stands() {
    let judging = Judging::blocked_alone();
    let scratch = Scratch::new("gameday-record");
    let record = scratch.0.join("record.json");
    fs::write(&record, b"an earlier record\n").expect("written");
    refused(
        judged_run(&judging, &held_dir(), &record, &RecordDisk),
        "replaces none",
    );
    assert_eq!(fs::read(&record).expect("reads"), b"an earlier record\n");
    let dangling = scratch.0.join("dangling.json");
    symlink("nowhere", &dangling).expect("linked");
    refused(
        judged_run(&judging, &held_dir(), &dangling, &RecordDisk),
        "replaces none",
    );
    fs::remove_file(&dangling).expect("removed");
    let root = written(&scratch.0.join("evidence"), &Fixture::held());
    let inside = root.join("injection/record.json");
    let outcome = judged_run(&judging, &root, &inside, &RecordDisk);
    refused(outcome, "inside the evidence directory");
    assert!(!lexists(&inside));
    assert_eq!(names_in(&scratch.0), ["evidence", "record.json"]);
    let beside = Scratch::new("gameday-record");
    let outside = beside.0.join("record.json");
    assert_eq!(judged_run(&judging, &root, &outside, &RecordDisk), Ok(0));
    assert!(
        lexists(&outside),
        "a record outside the evidence is written"
    );
    let working = Scratch::new("gameday-record");
    let role = Child::new(std::env::current_exe().expect("the test executable"))
        .args([
            "--exact",
            "gameday::judge::record_tests::empty_evidence_role",
        ])
        .args(["--test-threads=1", "-q"])
        .env(EMPTY_EVIDENCE_ROLE, &beside.0)
        .current_dir(&working.0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("the role starts");
    let said = String::from_utf8_lossy(&role.stdout) + String::from_utf8_lossy(&role.stderr);
    assert!(
        role.status.success(),
        "the role's two refusals hold: {said}"
    );
    assert!(names_in(&working.0).is_empty());
    assert_eq!(names_in(&beside.0), ["record.json"]);
}

const EMPTY_EVIDENCE_ROLE: &str = "KESTRIKE_TOOLS_GAMEDAY_EMPTY_EVIDENCE_ROLE";

#[test]
fn empty_evidence_role() {
    let Some(beside) = std::env::var_os(EMPTY_EVIDENCE_ROLE) else {
        return;
    };
    let judging = Judging::blocked_alone();
    let relative = judged_run(&judging, Path::new(""), Path::new("r.json"), &RecordDisk);
    refused(relative, "r.json lies inside the evidence directory");
    let elsewhere = PathBuf::from(beside).join("unnamed.json");
    let unnamed = judged_run(&judging, Path::new(""), &elsewhere, &RecordDisk);
    refused(unnamed, "no evidence directory is named");
}

#[test]
fn a_failed_directory_sync_leaves_no_record_or_says_that_one_stands() {
    let judging = Judging::blocked_alone();
    for (removable, resynced) in [(true, true), (true, false), (false, true)] {
        let scratch = Scratch::new("gameday-record");
        let record = scratch.0.join("record.json");
        let plan = [
            Ok(()),
            Err(libc::EIO),
            if resynced { Ok(()) } else { Err(libc::EIO) },
        ];
        let kept = (!removable).then(|| OsString::from("record.json"));
        let fake = Fake {
            kept: kept.clone(),
            ..Fake::with_syncs(&plan)
        };
        let unrecorded = judged_run(&judging, &held_dir(), &record, &fake)
            .expect_err("the run writes no judged record");
        if !removable {
            fs::remove_file(&record).expect("the standing record is removed");
            let again = Fake {
                kept,
                ..Fake::with_syncs(&plan)
            };
            let (catalog, fis) = (tree().join(CATALOG), tree().join(PROFILES));
            let evidence = held_dir();
            let request = tracked_command(&evidence, &record, &catalog, &fis);
            let (mut out, mut err) = (Vec::new(), Vec::new());
            assert_eq!(command(&tree(), &request, &again, &mut out, &mut err), 2);
            let err = String::from_utf8(err).expect("UTF-8");
            assert!(err.contains("may stand"), "{err}");
            assert!(!err.contains("no record written"), "{err}");
        }
        let stands = !(removable && resynced);
        assert_eq!(unrecorded.written(), stands);
        assert_eq!(fake.synced.get(), if removable { 3 } else { 2 });
        assert_eq!(lexists(&record), !removable);
        let left: &[&str] = if removable { &[] } else { &["record.json"] };
        assert_eq!(names_in(&scratch.0), left);
        let words = if stands {
            "may stand"
        } else {
            "the record is removed"
        };
        let line = unrecorded.line().to_string();
        assert!(line.contains(words), "{line}");
        assert_eq!(line.ends_with("; no record written"), !stands, "{line}");
    }
}

#[test]
fn the_reader_and_the_writer_refuse_paths_the_kernel_resolves_otherwise() {
    for literal in ["1e-999999999999999999999", "0e999999999999999999999"] {
        let mut files = Fixture::held().bytes();
        let origin = files
            .get_mut(&Text::from("origin.jsonl"))
            .expect("origin.jsonl stands");
        origin.extend(format!("{{\"time\": {literal}, \"key\": \"k\"}}\n").as_bytes());
        let refusal = load_evidence(&files, &bounds()).expect_err("the literal is refused");
        let words = refusal.to_string();
        assert!(words.contains("origin.jsonl line"), "{literal}: {words}");
    }
    let judging = Judging::blocked_alone();
    let scratch = Scratch::new("gameday-record");
    let (root, out) = (scratch.0.join("evidence"), scratch.0.join("out"));
    written(&root, &Fixture::held());
    fs::create_dir(&out).expect("made");
    fs::write(out.join("file"), b"").expect("written");
    let link = scratch.0.join("link");
    symlink(&root, &link).expect("linked");
    let unnamed = read_evidence(Path::new(""), FILE_LIMIT, &bounds()).expect_err("refused");
    let words = format!("{unnamed:?}");
    assert!(words.contains("no evidence directory is named"), "{words}");
    for tail in ["/.", "/./", "//."] {
        let mut spelling = link.clone().into_os_string();
        spelling.push(tail);
        let read = read_evidence(Path::new(&spelling), FILE_LIMIT, &bounds());
        assert!(
            matches!(read, Err(crate::gameday::ReadError::Refused(_))),
            "{spelling:?} is refused"
        );
    }
    for record in ["missing/../record.json", "file/../record.json"] {
        let outcome = judged_run(&judging, &root, &out.join(record), &RecordDisk);
        refused(outcome, "cannot be opened");
    }
    assert_eq!(names_in(&out), ["file"]);
    let plain = out.join("record.json");
    assert_eq!(judged_run(&judging, &root, &plain, &RecordDisk), Ok(0));
    assert_eq!(names_in(&out), ["file", "record.json"]);
    let past_limit = |root: &Path| {
        for directory in [
            root.to_path_buf(),
            root.join("injection"),
            root.join("records"),
        ] {
            for entry in fs::read_dir(&directory).expect("the directory lists") {
                let path = entry.expect("the directory lists").path();
                if path.is_file() && path != root.join("package.json") {
                    let file = File::options().write(true).open(&path).expect("opens");
                    file.set_len(FILE_LIMIT + 1)
                        .expect("the file takes its length");
                }
            }
        }
    };
    let control = written(&scratch.0.join("control"), &Fixture::held());
    past_limit(&control);
    let read = read_evidence(&control, FILE_LIMIT, &bounds()).expect_err("refused");
    let words = format!("{read:?}");
    assert!(
        words.contains("activations.jsonl holds more than"),
        "{words}"
    );
    past_limit(&root);
    fs::remove_file(root.join("witness.jsonl")).expect("removed");
    let read = read_evidence(&root, FILE_LIMIT, &bounds()).expect_err("refused");
    let words = format!("{read:?}");
    assert!(words.contains("witness.jsonl is missing"), "{words}");
}

#[test]
fn a_failed_close_of_the_records_directory_leaves_the_outcome() {
    let judging = Judging::blocked_alone();
    let unsynced = [Ok(()), Err(libc::EIO), Err(libc::EIO)];
    for syncs in [&[][..], &unsynced[..]] {
        let scratch = Scratch::new("gameday-record");
        let record = scratch.0.join("record.json");
        let fake = Fake {
            failing_close: true,
            ..Fake::with_syncs(syncs)
        };
        let outcome = judged_run(&judging, &held_dir(), &record, &fake);
        assert_eq!(fake.closed.get(), 1, "the directory is closed once");
        if syncs.is_empty() {
            assert_eq!(outcome, Ok(0));
        } else {
            assert!(refused(outcome, "may stand").written());
        }
    }
}

fn restore(changes: Vec<(&'static str, Value)>) -> impl Fn(&mut Fixture) {
    move |fixture: &mut Fixture| update(fixture.file("injection/restoration.json"), &changes)
}

fn baseline_end(at: i64) -> impl Fn(&mut Fixture) {
    move |fixture: &mut Fixture| {
        update(
            field_mut(fixture.package(), "baseline"),
            &[("end", int(at))],
        );
    }
}

fn surrogate(codes: &[u32]) -> Value {
    Value::String(Text::from_code_points(codes.iter().copied()).expect("code points"))
}

fn listed(fixture: &mut Fixture, key: &str) -> Vec<Value> {
    match field(fixture.package(), key) {
        Value::Array(items) => items.clone(),
        other => panic!("{key} is a list: {other:?}"),
    }
}

fn set_listed(fixture: &mut Fixture, key: &str, items: Vec<Value>) {
    update(fixture.package(), &[(key, Value::Array(items))]);
}

fn whole(count: u64) -> Value {
    value(&count.to_string())
}

#[test]
fn marks_names_counts_and_budgets_off_the_layout_are_refused() {
    let note: Vec<u32> = [0xd800]
        .into_iter()
        .chain(" a lone surrogate".chars().map(u32::from))
        .collect();
    let key: Vec<u32> = "img/".chars().map(u32::from).chain([0xdfff]).collect();
    let note = surrogate(&note);
    let key = surrogate(&key);
    let late_abort = aborted("deadline", None, 395);
    let plants: Vec<(BoxedPlant, &str)> = vec![
        (
            Box::new(restore(vec![("instance", text("i-h2"))])),
            "names another instance",
        ),
        (
            Box::new(restore(vec![("state", text("stopped"))])),
            "reads a state other than running",
        ),
        (
            Box::new(restore(vec![("time", int(109))])),
            "restoration.json precedes the stop request",
        ),
        (
            Box::new(restore(vec![("time", int(111))])),
            "restoration.json precedes the stop request, the stopped report",
        ),
        (
            Box::new(baseline_end(400)),
            "the baseline window ends after the stop",
        ),
        (Box::new(baseline_end(90)), "or before it starts"),
        (
            Box::new(move |fixture: &mut Fixture| {
                late_abort(fixture);
                restore(vec![("time", int(390))])(fixture);
            }),
            "or the abort mark",
        ),
        (
            Box::new(move |fixture: &mut Fixture| {
                update(fixture.package(), &[("note", note.clone())])
            }),
            "package.json note is no name",
        ),
        (
            Box::new(move |fixture: &mut Fixture| {
                let mut witness = listed(fixture, "witness");
                update(&mut witness[0], &[("key", key.clone())]);
                set_listed(fixture, "witness", witness);
            }),
            "is no name",
        ),
        (
            Box::new(|fixture: &mut Fixture| {
                let mut shards = listed(fixture, "shards");
                shards.push(text("s1"));
                set_listed(fixture, "shards", shards);
            }),
            "repeats a name",
        ),
        (
            Box::new(|fixture: &mut Fixture| {
                let rows = fixture.rows("witness.jsonl");
                let mut row = rows[1].clone();
                update(&mut row, &[("host", text("h3")), ("time", int(139))]);
                rows.insert(2, row);
            }),
            "not in send order",
        ),
        (
            Box::new(|fixture: &mut Fixture| fixture.role("s5", &[("generation", whole(1 << 32))])),
            "generation is no generation of the layout",
        ),
        (
            Box::new(|fixture: &mut Fixture| fixture.role("s5", &[("generation", int(0))])),
            "generation is no generation of the layout",
        ),
        (
            Box::new(|fixture: &mut Fixture| {
                fixture.version("s1", 150, &[("attempts", whole(ATTEMPTS_MAX + 1))]);
            }),
            "no attempts of the layout",
        ),
        (
            Box::new(|fixture: &mut Fixture| {
                let first = &mut fixture.activations("h2")[0];
                update(first, &[("attempt", whole(2 * ATTEMPTS_MAX + 1))]);
            }),
            "no epoch of the layout",
        ),
        (
            Box::new(|fixture: &mut Fixture| {
                let mut witness = listed(fixture, "witness");
                let mut again = witness[0].clone();
                update(&mut again, &[("shard", text("s3"))]);
                witness.push(again);
                set_listed(fixture, "witness", witness);
            }),
            "repeats a witness key",
        ),
    ];
    let judging = Judging::blocked_alone();
    for (plant, words) in &plants {
        judging.assert_refused(&planted(&[plant.as_ref()]), words, None);
    }
    let unrestored = |fixture: &mut Fixture| fixture.drop_file("injection/restoration.json");
    judging.assert_pair(&planted(&[&unrestored]), "COMPLETED", "HELD");
    let deadline = aborted("deadline", None, 390);
    let at_abort = restore(vec![("time", int(390))]);
    judging.assert_pair(&planted(&[&deadline, &at_abort]), "HALTED", "INCONCLUSIVE");
    let late_report = |fixture: &mut Fixture| {
        update(
            fixture.file("injection/stopped.json"),
            &[("time", int(400))],
        );
    };
    let before_end = restore(vec![("time", int(399))]);
    let fixture = planted(&[&late_report, &before_end]);
    judging.assert_pair(&fixture, "FAILED_TO_INJECT", "INCONCLUSIVE");
    for (_, rel) in OBSERVATION_FILES {
        let mut fixture = Fixture::held();
        simulation(&mut fixture);
        fixture.put(rel, Fixture::held().file(rel).clone());
        let words = format!("{rel} stands, but the package names its observation outside");
        judging.assert_refused(&fixture, &words, None);
    }
    for (budget, _) in SET_BUDGETS {
        for set in [Some(int(0)), Some(int(-1)), Some(Value::Bool(true)), None] {
            let scratch = Scratch::new("gameday-record");
            let mut catalog = judging.catalog.clone();
            let entry = field_mut(field_mut(&mut catalog, "budgets"), budget);
            match (&set, entry) {
                (Some(new), entry) => update(entry, &[("value", new.clone())]),
                (None, Value::Object(entry)) => {
                    entry.remove("value").expect("the budget holds a value");
                }
                (None, other) => panic!("{other:?} is an object"),
            }
            let record = scratch.0.join("record.json");
            let outcome = run(
                held_dir().as_os_str(),
                record.as_os_str(),
                &catalog,
                &profiles(),
                &bounds(),
                &RecordDisk,
            );
            let words = format!("no budget {budget} with a null or positive value");
            refused(outcome, &words);
            assert!(names_in(&scratch.0).is_empty(), "{budget}: {set:?}");
        }
        let scratch = Scratch::new("gameday-record");
        let mut catalog = judging.catalog.clone();
        update(
            field_mut(field_mut(&mut catalog, "budgets"), budget),
            &[("value", int(1))],
        );
        let record = scratch.0.join("record.json");
        let outcome = run(
            held_dir().as_os_str(),
            record.as_os_str(),
            &catalog,
            &profiles(),
            &bounds(),
            &RecordDisk,
        );
        assert!(outcome.is_ok(), "{budget} of 1 gives a record: {outcome:?}");
        assert_eq!(names_in(&scratch.0), ["record.json"]);
    }
    let mut catalog = judging.catalog.clone();
    let clauses = list_mut(field_mut(gd2(&mut catalog), "hypothesis"));
    match &mut clauses[0] {
        Value::Object(clause) => {
            clause.remove("bound").expect("the clause holds a bound");
        }
        other => panic!("{other:?} is an object"),
    }
    let words = "hypothesis clauses or their bounds";
    judging.assert_refused(&Fixture::held(), words, Some(&catalog));
}

const UMASK_ROLE: &str = "KESTRIKE_TOOLS_GAMEDAY_UMASK_ROLE";

/// The parent test runs `umask_role` in a child process to isolate umask `077`.
#[test]
fn umask_role() {
    let Some(top) = std::env::var_os(UMASK_ROLE) else {
        return;
    };
    let top = PathBuf::from(top);
    let (root, record) = (top.join("evidence"), top.join("out/private.json"));
    let judging = Judging::blocked_alone();
    assert_eq!(judged_run(&judging, &root, &record, &RecordDisk), Ok(0));
}

#[test]
fn the_record_goes_where_the_kernel_resolves_its_path_with_the_umask_mode_and_no_replacement() {
    let judging = Judging::blocked_alone();
    let scratch = Scratch::new("gameday-record");
    let (root, out) = (scratch.0.join("evidence"), scratch.0.join("out"));
    written(&root, &Fixture::held());
    fs::create_dir(&out).expect("made");
    symlink(root.join("injection"), out.join("link")).expect("linked");
    let before = (names_in(&root), names_in(&out));
    let through = out.join("link/../record.json");
    let outcome = judged_run(&judging, &root, &through, &RecordDisk);
    refused(outcome, "inside the evidence directory");
    assert_eq!((names_in(&root), names_in(&out)), before);
    let role = Child::new("/bin/sh")
        .args(["-c", "umask 077; exec \"$0\" \"$@\""])
        .arg(std::env::current_exe().expect("the test executable"))
        .args(["--exact", "gameday::judge::record_tests::umask_role"])
        .args(["--test-threads=1", "-q"])
        .env(UMASK_ROLE, &scratch.0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("the role starts");
    let said = String::from_utf8_lossy(&role.stdout) + String::from_utf8_lossy(&role.stderr);
    assert!(role.status.success(), "the role ends with a record: {said}");
    assert_eq!(mode(&out.join("private.json")), 0o600);
    let ordered = out.join("ordered.json");
    let target = check_target(root.as_os_str(), ordered.as_os_str(), &RecordDisk)
        .expect("the target is checked");
    let observed = Fake::default();
    write_record(&target, b"first\n", &observed).expect("the record is written");
    assert_eq!(
        *observed.order.borrow(),
        ["file sync", "close", "link", "unlink", "dir sync"]
    );
    let again = write_record(&target, b"second\n", &RecordDisk);
    refused(again.map(|()| 0), "appeared while the judge wrote it");
    assert_eq!(fs::read(&ordered).expect("reads"), b"first\n");
    let unsynced = out.join("unsynced.json");
    let target = check_target(root.as_os_str(), unsynced.as_os_str(), &RecordDisk)
        .expect("the target is checked");
    let failing = Fake::with_syncs(&[Err(libc::EIO), Err(libc::EIO)]);
    let outcome = write_record(&target, b"x\n", &failing);
    refused(outcome.map(|()| 0), "the record cannot be written");
    let denied = out.join("denied.json");
    let target = check_target(root.as_os_str(), denied.as_os_str(), &RecordDisk)
        .expect("the target is checked");
    let refusing = Fake {
        link: Some(libc::EACCES),
        ..Fake::default()
    };
    let outcome = write_record(&target, b"x\n", &refusing);
    refused(
        outcome.map(|()| 0),
        "the record cannot be written: Permission denied",
    );
    let unclosed = out.join("unclosed.json");
    let target = check_target(root.as_os_str(), unclosed.as_os_str(), &RecordDisk)
        .expect("the target is checked");
    let closing = Fake {
        failing_file_close: true,
        ..Fake::default()
    };
    let outcome = write_record(&target, b"x\n", &closing);
    refused(
        outcome.map(|()| 0),
        "the record cannot be written: Input/output error",
    );
    assert_eq!(*closing.order.borrow(), ["file sync", "close", "unlink"]);
    drop(target);
    assert_eq!(names_in(&out), ["link", "ordered.json", "private.json"]);
    let (elsewhere, checked) = (scratch.0.join("elsewhere"), scratch.0.join("checked"));
    fs::create_dir(&elsewhere).expect("made");
    let (from, to, aside) = (out.clone(), elsewhere.clone(), checked.clone());
    let swapping = Fake {
        swap: RefCell::new(Some(Box::new(move || {
            fs::rename(&from, &aside).expect("the checked directory moves aside");
            symlink(&to, &from).expect("a link takes its name");
        }))),
        ..Fake::default()
    };
    let swapped = out.join("swapped.json");
    assert_eq!(judged_run(&judging, &root, &swapped, &swapping), Ok(0));
    assert!(swapping.swap.borrow().is_none(), "the swap ran");
    assert!(names_in(&elsewhere).is_empty());
    assert!(names_in(&checked).contains(&"swapped.json".to_owned()));
}

#[test]
fn an_unforeseen_failure_exits_2_and_writes_no_record() {
    let scratch = Scratch::new("gameday-record");
    let record = scratch.0.join("record.json");
    let (catalog, fis) = (tree().join(CATALOG), tree().join(PROFILES));
    let evidence = held_dir();
    let request = tracked_command(&evidence, &record, &catalog, &fis);
    let panicking = Fake {
        panicking: true,
        ..Fake::default()
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(
        command(&tree(), &request, &panicking, &mut out, &mut err),
        2
    );
    let err = String::from_utf8(err).expect("UTF-8");
    assert_eq!(err, "gameday-judge: panic: planted; no record written\n");
    assert!(out.is_empty());
    assert!(names_in(&scratch.0).is_empty());
    let syncing = Fake {
        panicking_sync: true,
        ..Fake::default()
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(command(&tree(), &request, &syncing, &mut out, &mut err), 2);
    let err = String::from_utf8(err).expect("UTF-8");
    assert_eq!(err, "gameday-judge: panic: planted; no record written\n");
    assert!(
        names_in(&scratch.0).is_empty(),
        "the random name is removed"
    );
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(
        command(&tree(), &request, &RecordDisk, &mut out, &mut err),
        0
    );
    assert!(err.is_empty(), "{}", String::from_utf8_lossy(&err));
    assert_eq!(names_in(&scratch.0), ["record.json"]);
}
