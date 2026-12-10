use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command as Child, Stdio};
use std::rc::Rc;

use super::RULES;
use crate::gameday::constants::{ATTEMPTS_MAX, CATALOG, FILE_LIMIT, OBSERVATION_FILES, PROFILES};
use crate::gameday::test_support::{
    Fixture, Judging, SET_BUDGETS, aborted, field, field_mut, gd2, held, int, list_mut, names,
    planted, profiles, results, simulation, text, tree, update, value,
};
use crate::gameday::{
    Command, FileId, FleetBounds, RecordFiles, Standing, Unrecorded, check_target, command, encode,
    link_outcome, load_evidence, read_evidence, run, unknown_outcome, write_record,
};
use crate::host_stop::{Disk, Files, Links};
use crate::json::{Value, parse_strict};
use crate::paths::tests::{Scratch, names_in};
use crate::python::hexdigest;
use crate::restart::{Start, role_needs_its_token, runs_its_own_rows, started_again};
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

fn refused_with(outcome: Result<u8, Unrecorded>, expected: &str) {
    let unrecorded = outcome.expect_err("the run writes no judged record");
    assert_eq!(unrecorded.line().to_string(), expected);
    assert!(!unrecorded.written(), "{expected}");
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

#[derive(Clone, Copy)]
enum WriteStep {
    Cap(usize),
    Errno(i32),
    Zero,
}

#[derive(Clone, Copy, Default)]
enum LinkStep {
    #[default]
    Real,
    Fails(i32),
    MadeThenFails(i32),
}

#[derive(Clone, Copy, Default)]
enum LookStep {
    #[default]
    Real,
    Fails(i32),
    /// Looking up `to/beneath` yields `ENOTDIR` when `to` names a regular file.
    Beneath,
    Answers(Standing),
}

type Edit = RefCell<Option<Box<dyn FnOnce()>>>;

fn edit(runs: bool, change: impl FnOnce() + 'static) -> Edit {
    RefCell::new(runs.then(|| Box::new(change) as Box<dyn FnOnce()>))
}

#[derive(Default)]
struct Fake {
    syncs: RefCell<VecDeque<Result<(), i32>>>,
    synced: Cell<usize>,
    order: RefCell<Vec<&'static str>>,
    kept: Option<OsString>,
    keep_temporary: bool,
    keep_temporary_once: Cell<bool>,
    failing_close: bool,
    closed: Cell<usize>,
    link: LinkStep,
    look: LookStep,
    after_link: Edit,
    held_at_look: Cell<Option<bool>>,
    failing_hold: bool,
    held: Cell<Option<(FileId, u64, u64)>>,
    failing_id: bool,
    failing_count: bool,
    counted: Cell<usize>,
    ids: Cell<usize>,
    id_at: Cell<Option<usize>>,
    before_count: Edit,
    after_count: Edit,
    swap: Edit,
    panicking: bool,
    panicking_sync: bool,
    failing_file_close: bool,
    writes: RefCell<VecDeque<WriteStep>>,
    wrote: Cell<usize>,
    path_answer: Option<Result<PathBuf, i32>>,
    lstat_error: Option<i32>,
    create_error: Option<i32>,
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
        self.sync("file sync", || Disk.fsync(file))
    }

    fn fsync_directory(&self, directory: &File) -> io::Result<()> {
        self.sync("dir sync", || Disk.fsync_directory(directory))
    }

    fn unlink(&self, directory: &File, name: &OsStr) -> io::Result<()> {
        self.order.borrow_mut().push("unlink");
        let temporary = name.as_encoded_bytes().starts_with(b".");
        let kept = temporary && (self.keep_temporary || self.keep_temporary_once.replace(false));
        if self.kept.as_deref() == Some(name) || kept {
            return Err(io::Error::from_raw_os_error(libc::EROFS));
        }
        Disk.unlink(directory, name)
    }

    fn write(&self, file: &File, bytes: &[u8]) -> io::Result<usize> {
        self.wrote.set(self.wrote.get() + 1);
        match self.writes.borrow_mut().pop_front() {
            Some(WriteStep::Cap(most)) => Disk.write(file, &bytes[..most.min(bytes.len())]),
            Some(WriteStep::Errno(code)) => Err(io::Error::from_raw_os_error(code)),
            Some(WriteStep::Zero) => Ok(0),
            None => Disk.write(file, bytes),
        }
    }

    fn lstat(&self, path: &Path) -> io::Result<fs::Metadata> {
        match self.lstat_error {
            Some(code) => Err(io::Error::from_raw_os_error(code)),
            None => Disk.lstat(path),
        }
    }

    fn file_id(&self, file: &File) -> io::Result<FileId> {
        self.ids.set(self.ids.get() + 1);
        self.id_at.set(Some(self.order.borrow().len()));
        if self.failing_id {
            return Err(io::Error::from_raw_os_error(libc::ESTALE));
        }
        Disk.file_id(file)
    }

    fn link_count(&self, file: &File) -> io::Result<u64> {
        self.counted.set(self.counted.get() + 1);
        if let Some(change) = self.before_count.borrow_mut().take() {
            change();
        }
        if self.failing_count {
            return Err(io::Error::from_raw_os_error(libc::ESTALE));
        }
        let count = Disk.link_count(file);
        if let Some(change) = self.after_count.borrow_mut().take() {
            change();
        }
        count
    }

    fn standing(&self, directory: &File, created: FileId, to: &OsStr) -> io::Result<Standing> {
        self.order.borrow_mut().push("look");
        self.held_at_look.set(Some(holds(self.held.get(), created)));
        match self.look {
            LookStep::Real => Disk.standing(directory, created, to),
            LookStep::Fails(code) => Err(io::Error::from_raw_os_error(code)),
            LookStep::Answers(answer) => Ok(answer),
            LookStep::Beneath => Disk.standing(
                directory,
                created,
                Path::new(to).join("beneath").as_os_str(),
            ),
        }
    }
}

impl RecordFiles for Fake {
    fn create_new(&self, directory: &File, name: &OsStr) -> io::Result<File> {
        assert!(!self.panicking, "planted");
        if let Some(swap) = self.swap.borrow_mut().take() {
            swap();
        }
        if let Some(code) = self.create_error {
            return Err(io::Error::from_raw_os_error(code));
        }
        Disk.create_new(directory, name)
    }

    fn directory_path(&self, directory: &File) -> io::Result<PathBuf> {
        match &self.path_answer {
            Some(Ok(path)) => Ok(path.clone()),
            Some(Err(code)) => Err(io::Error::from_raw_os_error(*code)),
            None => Disk.directory_path(directory),
        }
    }

    fn link_name(&self, directory: &File, from: &OsStr, to: &OsStr) -> io::Result<()> {
        self.order.borrow_mut().push("link");
        let linked = match self.link {
            LinkStep::Real => Disk.link_name(directory, from, to),
            LinkStep::Fails(code) => Err(io::Error::from_raw_os_error(code)),
            LinkStep::MadeThenFails(code) => {
                Disk.link_name(directory, from, to)
                    .expect("the link is made");
                Err(io::Error::from_raw_os_error(code))
            }
        };
        if let Some(change) = self.after_link.borrow_mut().take() {
            change();
        }
        linked
    }

    fn hold(&self, file: &File) -> io::Result<File> {
        if self.failing_hold {
            return Err(io::Error::from_raw_os_error(libc::EMFILE));
        }
        let status = file.metadata()?;
        self.held
            .set(Some((FileId::of(file)?, status.dev(), status.ino())));
        Disk.hold(file)
    }

    fn close(&self, file: File) -> io::Result<()> {
        let directory = file.metadata().is_ok_and(|status| status.is_dir());
        if directory {
            self.closed.set(self.closed.get() + 1);
        }
        if !directory {
            self.order.borrow_mut().push("close");
        }
        Disk.close(file)?;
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

/// An open descriptor keeps the file's inode number allocated after its last name is removed.
/// `held` is the identity and the device and inode numbers the stand-in read from the file it was
/// asked to hold; the scan opens `/proc/self/fd` and checks descriptor metadata for a matching
/// device and inode.
fn holds(held: Option<(FileId, u64, u64)>, created: FileId) -> bool {
    let Some((id, device, inode)) = held else {
        return false;
    };
    id == created
        && fs::read_dir("/proc/self/fd")
            .expect("the descriptors list")
            .flatten()
            .filter_map(|descriptor| fs::metadata(descriptor.path()).ok())
            .any(|status| (status.dev(), status.ino()) == (device, inode))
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
            assert_eq!(judged_run(&judging, &held_dir(), &path, &Disk), Ok(0));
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
        refused(judged_run(&judging, &root, &record, &Disk), words);
        assert!(!lexists(&record), "{words}");
    }
    let scratch = Scratch::new("gameday-record");
    let root = written(&scratch.0.join("evidence"), &Fixture::held());
    let record = scratch.0.join("record.json");
    assert_eq!(judged_run(&judging, &root, &record, &Disk), Ok(0));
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
        judged_run(&judging, &held_dir(), &record, &Disk),
        "replaces none",
    );
    assert_eq!(fs::read(&record).expect("reads"), b"an earlier record\n");
    let dangling = scratch.0.join("dangling.json");
    symlink("nowhere", &dangling).expect("linked");
    refused(
        judged_run(&judging, &held_dir(), &dangling, &Disk),
        "replaces none",
    );
    fs::remove_file(&dangling).expect("removed");
    let root = written(&scratch.0.join("evidence"), &Fixture::held());
    let inside = root.join("injection/record.json");
    let outcome = judged_run(&judging, &root, &inside, &Disk);
    refused(outcome, "inside the evidence directory");
    assert!(!lexists(&inside));
    assert_eq!(names_in(&scratch.0), ["evidence", "record.json"]);
    let sibling = scratch.0.join("evidence-records");
    fs::create_dir(&sibling).expect("made");
    let prefixed = sibling.join("record.json");
    assert_eq!(judged_run(&judging, &root, &prefixed, &Disk), Ok(0));
    assert!(
        lexists(&prefixed),
        "a sibling whose name extends the evidence's is outside it"
    );
    let beside = Scratch::new("gameday-record");
    let outside = beside.0.join("record.json");
    assert_eq!(judged_run(&judging, &root, &outside, &Disk), Ok(0));
    assert!(
        lexists(&outside),
        "a record outside the evidence is written"
    );
    let working = Scratch::new("gameday-record");
    let mut role = Child::new(std::env::current_exe().expect("the test executable"));
    role.args([
        "--exact",
        "gameday::judge::record_tests::empty_evidence_role",
    ])
    .args(["--test-threads=1", "-q"])
    .env(EMPTY_EVIDENCE_ROLE, &beside.0)
    .current_dir(&working.0)
    .stdin(Stdio::null());
    let start = Start::of(&mut role, EMPTY_EVIDENCE_STARTED);
    let role = role.output().expect("the role starts");
    let said = String::from_utf8_lossy(&role.stdout) + String::from_utf8_lossy(&role.stderr);
    assert!(
        role.status.success() && said.contains("1 passed"),
        "the role's two refusals hold: {said}"
    );
    start.expect_taken();
    assert!(crate::restart::beside_profiles(&working.0).is_empty());
    assert_eq!(
        names_in(&beside.0),
        ["record.json", REFUSED_TWICE],
        "the role reached the end of its refusals and wrote no record: {said}"
    );
}

const EMPTY_EVIDENCE_ROLE: &str = "KESTRIKE_TOOLS_GAMEDAY_EMPTY_EVIDENCE_ROLE";
const EMPTY_EVIDENCE_STARTED: &str = "KESTRIKE_TOOLS_GAMEDAY_EMPTY_EVIDENCE_STARTED";
const REFUSED_TWICE: &str = "refused-twice";

#[test]
fn empty_evidence_role() {
    if started_again(EMPTY_EVIDENCE_STARTED).is_none() {
        return;
    }
    let beside = std::env::var_os(EMPTY_EVIDENCE_ROLE).expect("the role is given a directory");
    let beside = PathBuf::from(beside);
    let judging = Judging::blocked_alone();
    let relative = judged_run(&judging, Path::new(""), Path::new("r.json"), &Disk);
    refused(relative, "r.json lies inside the evidence directory");
    let elsewhere = beside.join("unnamed.json");
    let unnamed = judged_run(&judging, Path::new(""), &elsewhere, &Disk);
    refused(unnamed, "no evidence directory is named");
    File::create_new(beside.join(REFUSED_TWICE)).expect("the role records its end");
}

#[test]
fn the_record_roles_run_only_with_the_token_of_their_start() {
    role_needs_its_token(
        module_path!(),
        "empty_evidence_role",
        EMPTY_EVIDENCE_STARTED,
        &[EMPTY_EVIDENCE_ROLE],
        &|_| {},
        "unnamed.json cannot be opened",
    );
    role_needs_its_token(
        module_path!(),
        "umask_role",
        UMASK_STARTED,
        &[UMASK_ROLE],
        &|top| {
            written(&top.join("evidence"), &Fixture::held());
            fs::create_dir(top.join("out")).expect("made");
        },
        "/missing/out/umask-",
    );
    runs_its_own_rows(
        module_path!(),
        "an_existing_record_path_or_one_inside_the_evidence_is_refused_and_left_as_it_stands",
        EMPTY_EVIDENCE_STARTED,
        &[EMPTY_EVIDENCE_ROLE],
        1,
    );
    runs_its_own_rows(
        module_path!(),
        "the_record_goes_where_the_kernel_resolves_its_path_with_the_umask_mode_and_no_replacement",
        UMASK_STARTED,
        &[UMASK_ROLE],
        2,
    );
}

#[test]
fn a_failed_directory_sync_leaves_no_record_or_says_that_one_stands() {
    let judging = Judging::blocked_alone();
    for (removable, resynced) in [(true, true), (true, false), (false, true)] {
        let scratch = Scratch::new("gameday-record");
        let record = scratch.0.join("record.json");
        let kept = (!removable).then(|| OsString::from("record.json"));
        let plan = [
            Ok(()),
            Err(libc::EIO),
            if resynced { Ok(()) } else { Err(libc::EROFS) },
        ];
        let fake = Fake {
            kept: kept.clone(),
            ..Fake::with_syncs(&plan)
        };
        let unrecorded = judged_run(&judging, &held_dir(), &record, &fake)
            .expect_err("the run writes no judged record");
        let stands = !(removable && resynced);
        let expected = if stands {
            format!(
                "{} may stand: its directory cannot be synced (Input/output error) and its removal is not known \
                 to be durable (Read-only file system), so it is no judged record",
                record.display()
            )
        } else {
            "the record's directory cannot be synced, so the record is removed: Input/output error; \
             no record written"
                .to_owned()
        };
        assert_eq!(unrecorded.line().to_string(), expected);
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
            assert_eq!(err, format!("gameday-judge: {expected}\n"));
        }
        assert_eq!(unrecorded.written(), stands);
        assert_eq!(fake.synced.get(), if removable { 3 } else { 2 });
        assert_eq!(lexists(&record), !removable);
        let left: &[&str] = if removable { &[] } else { &["record.json"] };
        assert_eq!(names_in(&scratch.0), left);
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
    // `past_limit` extends to `FILE_LIMIT + 1` bytes the regular files directly in a tree's top
    // directory, in its `injection` and in its `records`, other than the top's `package.json`.
    // The case applies it to the `control` tree and to `root`.
    let past = usize::try_from(FILE_LIMIT + 1).expect("the length fits usize");
    crate::hit_gate::test_support::fitting(&root.join("activations.jsonl"), past);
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
        let outcome = judged_run(&judging, &root, &out.join(record), &Disk);
        refused(outcome, "cannot be opened");
    }
    assert_eq!(names_in(&out), ["file"]);
    let plain = out.join("record.json");
    assert_eq!(judged_run(&judging, &root, &plain, &Disk), Ok(0));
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
                    crate::hit_gate::test_support::sparse(&file, FILE_LIMIT + 1);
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
                &Disk,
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
            &Disk,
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
const UMASK_STARTED: &str = "KESTRIKE_TOOLS_GAMEDAY_UMASK_STARTED";

/// The parent test runs `umask_role` in a child process to isolate umask `077`.
#[test]
fn umask_role() {
    if started_again(UMASK_STARTED).is_none() {
        return;
    }
    let top = std::env::var_os(UMASK_ROLE).expect("the role is given a directory");
    let top = PathBuf::from(top);
    let umask = crate::plants::umask().expect("the umask reads");
    let root = top.join("evidence");
    let record = top.join(format!("out/umask-{umask:03o}.json"));
    let judging = Judging::blocked_alone();
    assert_eq!(judged_run(&judging, &root, &record, &Disk), Ok(0));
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
    let outcome = judged_run(&judging, &root, &through, &Disk);
    refused(outcome, "inside the evidence directory");
    assert_eq!((names_in(&root), names_in(&out)), before);
    for (umask, created) in [("077", 0o600), ("000", 0o666)] {
        let mut role = Child::new("/bin/sh");
        role.args(["-c", "umask \"$0\"; exec \"$@\"", umask])
            .arg(std::env::current_exe().expect("the test executable"))
            .args(["--exact", "gameday::judge::record_tests::umask_role"])
            .args(["--test-threads=1", "-q"])
            .env(UMASK_ROLE, &scratch.0)
            .stdin(Stdio::null());
        let start = Start::of(&mut role, UMASK_STARTED);
        let role = role.output().expect("the role starts");
        let said = String::from_utf8_lossy(&role.stdout) + String::from_utf8_lossy(&role.stderr);
        assert!(
            role.status.success() && said.contains("1 passed"),
            "the role ends with a record: {said}"
        );
        start.expect_taken();
        assert_eq!(mode(&out.join(format!("umask-{umask}.json"))), created);
    }
    let ordered = out.join("ordered.json");
    let target =
        check_target(root.as_os_str(), ordered.as_os_str(), &Disk).expect("the target is checked");
    let observed = Fake::default();
    write_record(&target, b"first\n", &observed).expect("the record is written");
    assert_eq!(
        *observed.order.borrow(),
        ["file sync", "close", "link", "unlink", "dir sync"]
    );
    let again = write_record(&target, b"second\n", &Disk);
    refused_with(
        again.map(|()| 0),
        &format!(
            "{} appeared while the judge wrote it; it is left as it stands; no record written",
            shown(&ordered)
        ),
    );
    assert_eq!(fs::read(&ordered).expect("reads"), b"first\n");
    let unsynced = out.join("unsynced.json");
    let target =
        check_target(root.as_os_str(), unsynced.as_os_str(), &Disk).expect("the target is checked");
    let failing = Fake::with_syncs(&[Err(libc::EIO), Err(libc::EIO)]);
    let outcome = write_record(&target, b"x\n", &failing);
    refused_with(
        outcome.map(|()| 0),
        "the record cannot be written: Input/output error; no record written",
    );
    let denied = out.join("denied.json");
    let target =
        check_target(root.as_os_str(), denied.as_os_str(), &Disk).expect("the target is checked");
    let refusing = Fake {
        link: LinkStep::Fails(libc::EACCES),
        ..Fake::default()
    };
    let outcome = write_record(&target, b"x\n", &refusing);
    refused_with(
        outcome.map(|()| 0),
        "the record cannot be written: Permission denied; no record written",
    );
    assert_eq!(
        *refusing.order.borrow(),
        ["file sync", "close", "link", "look", "unlink", "unlink"]
    );
    let unclosed = out.join("unclosed.json");
    let target =
        check_target(root.as_os_str(), unclosed.as_os_str(), &Disk).expect("the target is checked");
    let closing = Fake {
        failing_file_close: true,
        ..Fake::default()
    };
    let outcome = write_record(&target, b"x\n", &closing);
    refused_with(
        outcome.map(|()| 0),
        "the record cannot be written: Input/output error; no record written",
    );
    assert_eq!(*closing.order.borrow(), ["file sync", "close", "unlink"]);
    drop(target);
    assert_eq!(
        names_in(&out),
        ["link", "ordered.json", "umask-000.json", "umask-077.json"]
    );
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
    let judged = command(&tree(), &request, &Disk, &mut out, &mut err);
    assert!(matches!(judged, 0 | 1), "{judged}");
    assert!(err.is_empty(), "{}", String::from_utf8_lossy(&err));
    assert_eq!(names_in(&scratch.0), ["record.json"]);
}

#[test]
fn the_record_writer_resumes_a_short_or_interrupted_write_and_refuses_a_failed_one() {
    let scratch = Scratch::new("gameday-record");
    let root = written(&scratch.0.join("evidence"), &Fixture::held());
    let out = scratch.0.join("out");
    fs::create_dir(&out).expect("made");
    let data = b"0123456789abcdefghij\n";
    let resumed = out.join("resumed.json");
    let target = check_target(root.as_os_str(), resumed.as_os_str(), &Disk).expect("checked");
    let short = Fake {
        writes: RefCell::new(
            [
                WriteStep::Cap(3),
                WriteStep::Errno(libc::EINTR),
                WriteStep::Cap(5),
            ]
            .into(),
        ),
        ..Fake::default()
    };
    write_record(&target, data, &short).expect("the record is written");
    assert_eq!(fs::read(&resumed).expect("reads"), data);
    assert_eq!(short.wrote.get(), 4);
    let unwritable = [
        (
            "too-large.json",
            vec![WriteStep::Cap(4), WriteStep::Errno(libc::EFBIG)],
            "the record cannot be written: File too large; no record written".to_owned(),
        ),
        (
            "zero.json",
            vec![WriteStep::Zero],
            format!(
                "the record cannot be written: {}; no record written",
                io::Error::from(io::ErrorKind::WriteZero)
            ),
        ),
    ];
    for (name, steps, expected) in unwritable {
        let path = out.join(name);
        let target = check_target(root.as_os_str(), path.as_os_str(), &Disk).expect("checked");
        let failing = Fake {
            writes: RefCell::new(steps.into()),
            ..Fake::default()
        };
        refused_with(write_record(&target, data, &failing).map(|()| 0), &expected);
        assert!(!failing.order.borrow().contains(&"link"), "{name}");
        assert_eq!(names_in(&out), ["resumed.json"], "{name}");
    }
}

#[test]
fn a_target_or_a_creation_that_fails_is_refused_in_the_tools_own_words() {
    let judging = Judging::blocked_alone();
    let scratch = Scratch::new("gameday-record");
    let record = scratch.0.join("record.json");
    let shown = record.display();
    let fakes = [
        (
            Fake {
                path_answer: Some(Err(libc::EIO)),
                ..Fake::default()
            },
            format!(
                "the path of the directory of {shown} cannot be read: Input/output error; no record written"
            ),
        ),
        (
            Fake {
                path_answer: Some(Ok(PathBuf::from("relative/out"))),
                ..Fake::default()
            },
            format!(
                "the directory of {shown} has the relative path relative/out; no record written"
            ),
        ),
        (
            Fake {
                lstat_error: Some(libc::EACCES),
                ..Fake::default()
            },
            format!("{shown} cannot be inspected: Permission denied; no record written"),
        ),
        (
            Fake {
                create_error: Some(libc::EACCES),
                ..Fake::default()
            },
            format!("no file can be made beside {shown}: Permission denied; no record written"),
        ),
    ];
    for (fake, expected) in fakes {
        refused_with(judged_run(&judging, &held_dir(), &record, &fake), &expected);
        assert!(names_in(&scratch.0).is_empty(), "{expected}");
    }
    fs::write(&record, b"an earlier record\n").expect("written");
    let closing = Fake {
        failing_close: true,
        ..Fake::default()
    };
    refused_with(
        judged_run(&judging, &held_dir(), &record, &closing),
        &format!(
            "the directory of {shown} cannot be closed: Input/output error; no record written"
        ),
    );
    assert_eq!(closing.closed.get(), 1);
    assert_eq!(fs::read(&record).expect("reads"), b"an earlier record\n");
    fs::remove_file(&record).expect("removed");
    let keeping = Fake {
        keep_temporary: true,
        ..Fake::with_syncs(&[Err(libc::EIO)])
    };
    refused_with(
        judged_run(&judging, &held_dir(), &record, &keeping),
        "the record cannot be written: Input/output error; no record written",
    );
    let left = names_in(&scratch.0);
    assert_eq!(left.len(), 1, "{left:?}");
    assert!(left[0].starts_with(".record.json."), "{left:?}");
}

#[test]
fn a_link_that_reports_an_error_after_making_its_entry_publishes_the_record() {
    let judging = Judging::blocked_alone();
    let plain = Scratch::new("gameday-record");
    let expected = plain.0.join("record.json");
    assert_eq!(judged_run(&judging, &held_dir(), &expected, &Disk), Ok(0));
    let expected = fs::read(&expected).expect("the record reads");
    for code in [libc::EIO, libc::EEXIST] {
        let scratch = Scratch::new("gameday-record");
        let record = scratch.0.join("record.json");
        let made = Fake {
            link: LinkStep::MadeThenFails(code),
            ..Fake::default()
        };
        let outcome = judged_run(&judging, &held_dir(), &record, &made);
        assert_eq!(outcome, Ok(0), "{code}");
        assert_eq!(fs::read(&record).expect("the record stands"), expected);
        assert_eq!(names_in(&scratch.0), ["record.json"], "{code}");
        assert_eq!(
            *made.order.borrow(),
            ["file sync", "close", "link", "look", "unlink", "dir sync"]
        );
        let control = scratch.0.join("control.json");
        let unmade = Fake {
            link: LinkStep::Fails(code),
            ..Fake::default()
        };
        let outcome = judged_run(&judging, &held_dir(), &control, &unmade);
        let unrecorded = outcome.expect_err("a link that makes no entry writes no record");
        assert!(!unrecorded.written(), "{code}");
        assert_eq!(names_in(&scratch.0), ["record.json"], "{code}");
        assert_eq!(
            *unmade.order.borrow(),
            ["file sync", "close", "link", "look", "unlink", "unlink"],
            "{code}"
        );
    }
}

#[test]
fn a_link_error_with_no_entry_made_ends_with_no_record_written() {
    let scratch = Scratch::new("gameday-record");
    let root = held_dir();
    let record = scratch.0.join("record.json");
    let target = check_target(root.as_os_str(), record.as_os_str(), &Disk).expect("checked");
    let appeared = format!(
        "{} appeared while the judge wrote it; it is left as it stands; no record written",
        record.display()
    );
    let unwritten = "the record cannot be written: Input/output error; no record written";
    for (code, expected) in [(libc::EIO, unwritten), (libc::EEXIST, appeared.as_str())] {
        let unmade = Fake {
            link: LinkStep::Fails(code),
            ..Fake::default()
        };
        refused_with(write_record(&target, b"x\n", &unmade).map(|()| 0), expected);
        assert!(names_in(&scratch.0).is_empty(), "{code}");
        let order = unmade.order.borrow();
        let links = order.iter().filter(|step| **step == "link").count();
        assert_eq!(links, 1, "the link ran once: {code}");
    }
}

#[test]
fn another_file_at_the_records_name_behind_a_link_error_is_left_as_it_stands() {
    let scratch = Scratch::new("gameday-record");
    let root = held_dir();
    let record = scratch.0.join("record.json");
    let target = check_target(root.as_os_str(), record.as_os_str(), &Disk).expect("checked");
    let appeared = format!(
        "{} appeared while the judge wrote it; it is left as it stands; no record written",
        shown(&record)
    );
    fs::write(&record, b"another writer's record\n").expect("written");
    let planted = Fake {
        link: LinkStep::Fails(libc::EIO),
        ..Fake::default()
    };
    for fake in [planted, Fake::default()] {
        refused_with(write_record(&target, b"x\n", &fake).map(|()| 0), &appeared);
        let stands = fs::read(&record).expect("the other record reads");
        assert_eq!(stands, b"another writer's record\n");
        assert_eq!(names_in(&scratch.0), ["record.json"]);
        assert_eq!(
            *fake.order.borrow(),
            ["file sync", "close", "link", "look", "unlink", "unlink"]
        );
    }
}

#[test]
fn a_failed_look_behind_a_link_error_says_that_the_record_may_stand() {
    let (catalog, fis) = (tree().join(CATALOG), tree().join(PROFILES));
    let evidence = held_dir();
    let rows = [
        (
            true,
            LookStep::Fails(libc::EACCES),
            Some("Permission denied"),
        ),
        (
            false,
            LookStep::Fails(libc::EACCES),
            Some("Permission denied"),
        ),
        (true, LookStep::Beneath, Some("Not a directory")),
        (false, LookStep::Real, None),
    ];
    for (made, look, unknown) in rows {
        let scratch = Scratch::new("gameday-record");
        let record = scratch.0.join("record.json");
        let link = if made {
            LinkStep::MadeThenFails(libc::EIO)
        } else {
            LinkStep::Fails(libc::EIO)
        };
        let fake = Fake {
            link,
            look,
            ..Fake::default()
        };
        let request = tracked_command(&evidence, &record, &catalog, &fis);
        let (mut out, mut err) = (Vec::new(), Vec::new());
        assert_eq!(command(&tree(), &request, &fake, &mut out, &mut err), 2);
        let expected = match unknown {
            Some(reason) => format!(
                "gameday-judge: {} may stand: the link to its name failed (Input/output error) and its \
                 name cannot be compared with the file the judge wrote ({reason}), so the link's outcome \
                 is not known and it is no judged record\n",
                shown(&record)
            ),
            None => "gameday-judge: the record cannot be written: Input/output error; no record \
                     written\n"
                .to_owned(),
        };
        assert_eq!(String::from_utf8(err).expect("UTF-8"), expected);
        assert!(out.is_empty());
        assert_eq!(lexists(&record), made);
        let left: &[&str] = if made { &["record.json"] } else { &[] };
        assert_eq!(names_in(&scratch.0), left);
        let steps = ["file sync", "close", "link", "look", "unlink", "unlink"];
        let removals = if unknown.is_some() { 1 } else { 2 };
        assert_eq!(*fake.order.borrow(), steps[..4 + removals]);
    }
    let scratch = Scratch::new("gameday-record");
    let record = scratch.0.join("record.json");
    let fake = Fake {
        link: LinkStep::MadeThenFails(libc::EIO),
        look: LookStep::Fails(libc::EACCES),
        ..Fake::default()
    };
    let outcome = judged_run(&Judging::blocked_alone(), &evidence, &record, &fake);
    assert!(refused(outcome, "the link's outcome is not known").written());
}

#[test]
fn a_failed_directory_sync_behind_a_link_error_the_look_reads_as_made_removes_the_record() {
    let judging = Judging::blocked_alone();
    for resynced in [true, false] {
        let scratch = Scratch::new("gameday-record");
        let record = scratch.0.join("record.json");
        let second = if resynced { Ok(()) } else { Err(libc::EROFS) };
        let fake = Fake {
            link: LinkStep::MadeThenFails(libc::EIO),
            ..Fake::with_syncs(&[Ok(()), Err(libc::EIO), second])
        };
        let unrecorded = judged_run(&judging, &held_dir(), &record, &fake)
            .expect_err("the run writes no judged record");
        let expected = if resynced {
            "the record's directory cannot be synced, so the record is removed: Input/output error; \
             no record written"
                .to_owned()
        } else {
            format!(
                "{} may stand: its directory cannot be synced (Input/output error) and its removal is not \
                 known to be durable (Read-only file system), so it is no judged record",
                record.display()
            )
        };
        assert_eq!(unrecorded.line().to_string(), expected);
        assert_eq!(unrecorded.written(), !resynced);
        assert!(names_in(&scratch.0).is_empty(), "{resynced}");
        let steps = ["file sync", "close", "link", "look", "unlink"];
        let removal = ["dir sync", "unlink", "dir sync"];
        assert_eq!(*fake.order.borrow(), [&steps[..], &removal[..]].concat());
    }
}

fn temporary_in(top: &Path) -> PathBuf {
    let name = names_in(top).into_iter().find(|name| name.starts_with('.'));
    top.join(name.expect("the temporary name stands"))
}

#[test]
fn a_temporary_name_replaced_between_the_link_and_the_look_changes_neither_answer() {
    let root = held_dir();
    for replaced in [false, true] {
        let scratch = Scratch::new("gameday-record");
        let (top, made, other) = (
            scratch.0.clone(),
            scratch.0.join("made.json"),
            scratch.0.join("other.json"),
        );
        let target = check_target(root.as_os_str(), made.as_os_str(), &Disk).expect("checked");
        let fake = Fake {
            link: LinkStep::MadeThenFails(libc::EIO),
            after_link: edit(replaced, move || {
                let temporary = temporary_in(&top);
                fs::remove_file(&temporary).expect("removed");
                fs::write(&temporary, b"another writer's file\n").expect("written");
            }),
            ..Fake::default()
        };
        assert_eq!(write_record(&target, b"x\n", &fake), Ok(()), "{replaced}");
        assert_eq!(fs::read(&made).expect("the record reads"), b"x\n");
        let target = check_target(root.as_os_str(), other.as_os_str(), &Disk).expect("checked");
        fs::write(&other, b"another writer's record\n").expect("written");
        let (top, stands) = (scratch.0.clone(), other.clone());
        let fake = Fake {
            after_link: edit(replaced, move || {
                let temporary = temporary_in(&top);
                fs::remove_file(&temporary).expect("removed");
                fs::hard_link(&stands, &temporary).expect("linked");
            }),
            ..Fake::default()
        };
        let appeared = format!(
            "{} appeared while the judge wrote it; it is left as it stands; no record written",
            shown(&other)
        );
        refused_with(write_record(&target, b"x\n", &fake).map(|()| 0), &appeared);
        let stands = fs::read(&other).expect("the other record reads");
        assert_eq!(stands, b"another writer's record\n", "{replaced}");
        assert_eq!(names_in(&scratch.0), ["made.json", "other.json"]);
        assert_eq!(
            *fake.order.borrow(),
            ["file sync", "close", "link", "look", "unlink", "unlink"]
        );
    }
}

#[test]
fn the_created_file_stays_open_through_the_look_once_its_temporary_name_is_gone() {
    let scratch = Scratch::new("gameday-record");
    let root = held_dir();
    let record = scratch.0.join("record.json");
    let target = check_target(root.as_os_str(), record.as_os_str(), &Disk).expect("checked");
    let (top, stands) = (scratch.0.clone(), record.clone());
    let fake = Fake {
        link: LinkStep::Fails(libc::EIO),
        after_link: edit(true, move || {
            fs::remove_file(temporary_in(&top)).expect("removed");
            fs::write(&stands, b"another writer's record\n").expect("written");
        }),
        ..Fake::default()
    };
    let appeared = format!(
        "{} appeared while the judge wrote it; it is left as it stands; no record written",
        shown(&record)
    );
    refused_with(write_record(&target, b"x\n", &fake).map(|()| 0), &appeared);
    assert_eq!(
        fake.held_at_look.get(),
        Some(true),
        "the created file has no name at the look, and an open descriptor keeps its inode number"
    );
    let stands = fs::read(&record).expect("the other record reads");
    assert_eq!(stands, b"another writer's record\n");
    assert_eq!(names_in(&scratch.0), ["record.json"]);
    assert_eq!(
        *fake.order.borrow(),
        ["file sync", "close", "link", "look", "unlink", "unlink"]
    );
}

#[test]
fn a_failed_hold_publishes_behind_a_made_link_and_may_stand_behind_a_link_error() {
    let scratch = Scratch::new("gameday-record");
    let root = held_dir();
    let record = scratch.0.join("record.json");
    let target = check_target(root.as_os_str(), record.as_os_str(), &Disk).expect("checked");
    let may_stand = format!(
        "{} may stand: the link to its name failed (Input/output error) and its name cannot be \
         compared with the file the judge wrote (Too many open files), so the link's outcome is not \
         known and it is no judged record",
        record.display()
    );
    let unwritten = "the record cannot be written: Input/output error; no record written";
    for failing_hold in [true, false] {
        let fake = Fake {
            link: LinkStep::Fails(libc::EIO),
            failing_hold,
            ..Fake::default()
        };
        let unrecorded = write_record(&target, b"x\n", &fake).expect_err("the link failed");
        let expected = if failing_hold { &may_stand } else { unwritten };
        assert_eq!(unrecorded.line().to_string(), *expected);
        assert_eq!(unrecorded.written(), failing_hold);
        let looked = fake.order.borrow().contains(&"look");
        assert_eq!(looked, !failing_hold, "the look needs the held file");
        assert!(names_in(&scratch.0).is_empty(), "{failing_hold}");
    }
    let fake = Fake {
        failing_hold: true,
        ..Fake::default()
    };
    assert_eq!(write_record(&target, b"x\n", &fake), Ok(()));
    assert_eq!(fs::read(&record).expect("the record reads"), b"x\n");
    assert_eq!(
        *fake.order.borrow(),
        ["file sync", "close", "link", "unlink", "dir sync"]
    );
}

/// The record reads the held file's device and inode numbers through `Files::file_id`. After a
/// link error, a failed read ends the write as a record that may stand, with the read's error and
/// before any look; the control arm reads the numbers, looks, and ends as an unwritten record. A
/// link that returns success publishes the record whether the read failed or succeeded.
#[test]
fn a_failed_read_of_the_held_files_numbers_may_stand_behind_a_link_error() {
    let scratch = Scratch::new("gameday-record");
    let root = held_dir();
    let record = scratch.0.join("record.json");
    let target = check_target(root.as_os_str(), record.as_os_str(), &Disk).expect("checked");
    let may_stand = format!(
        "{} may stand: the link to its name failed (Input/output error) and its name cannot be \
         compared with the file the judge wrote (Stale file handle), so the link's outcome is not \
         known and it is no judged record",
        record.display()
    );
    let unwritten = "the record cannot be written: Input/output error; no record written";
    for failing_id in [true, false] {
        let fake = Fake {
            link: LinkStep::Fails(libc::EIO),
            failing_id,
            ..Fake::default()
        };
        let unrecorded = write_record(&target, b"x\n", &fake).expect_err("the link failed");
        let expected = if failing_id { &may_stand } else { unwritten };
        assert_eq!(unrecorded.line().to_string(), *expected);
        assert_eq!(unrecorded.written(), failing_id);
        let looked = fake.order.borrow().contains(&"look");
        assert_eq!(
            looked, !failing_id,
            "the look needs the held file's numbers"
        );
        assert!(names_in(&scratch.0).is_empty(), "{failing_id}");
    }
    let fake = Fake {
        failing_id: true,
        ..Fake::default()
    };
    assert_eq!(write_record(&target, b"x\n", &fake), Ok(()));
    assert_eq!(fs::read(&record).expect("the record reads"), b"x\n");
    assert_eq!(
        *fake.order.borrow(),
        ["file sync", "close", "link", "unlink", "dir sync"]
    );
}

/// `counted_write` attempts to write `b"x\n"` through `fake` to `record.json` in a new scratch
/// directory. It expects an error and returns the line of its refusal, whether the refusal says
/// the record may stand, the names left in the directory and the number of link-count reads,
/// followed by the `Scratch` directory handle.
fn counted_write(fake: &Fake) -> (String, bool, Vec<String>, usize, Scratch) {
    let scratch = Scratch::new("gameday-record");
    let root = held_dir();
    let record = scratch.0.join("record.json");
    let target = check_target(root.as_os_str(), record.as_os_str(), &Disk).expect("checked");
    let unrecorded = write_record(&target, b"x\n", fake).expect_err("the link failed");
    (
        unrecorded.line().to_string(),
        unrecorded.written(),
        names_in(&scratch.0),
        fake.counted.get(),
        scratch,
    )
}

/// `shown` renders `path` as the judge's line renders the record's path.
fn shown(path: &Path) -> Text {
    Text::from_os(path.as_os_str())
}

fn disagreeing(record: &Path, reads: &str, count: u64) -> String {
    format!(
        "{} may stand: the link to its name failed (Input/output error) and its name reads as \
         {reads} while the written file's link count is {count}, so the link's outcome is not \
         known and it is no judged record",
        shown(record)
    )
}

const UNWRITTEN: &str = "the record cannot be written: Input/output error; no record written";

/// The link creates `record.json`, and the test removes the created file's dot-prefixed name
/// before the look, which answers `Absent`. The judge's removal of that name finds it gone, and
/// `record.json` is the one link the count reads, so `write_record` reports a record that may
/// stand. The record holds the bytes the judge wrote.
#[test]
fn a_made_link_whose_own_name_is_gone_may_stand_beside_a_link_count_of_1() {
    let scratch = Scratch::new("gameday-record");
    let root = held_dir();
    let record = scratch.0.join("record.json");
    let target = check_target(root.as_os_str(), record.as_os_str(), &Disk).expect("checked");
    let top = scratch.0.clone();
    let fake = Fake {
        link: LinkStep::MadeThenFails(libc::EIO),
        look: LookStep::Answers(Standing::Absent),
        after_link: edit(true, move || {
            fs::remove_file(temporary_in(&top)).expect("removed");
        }),
        ..Fake::default()
    };
    let unrecorded = write_record(&target, b"x\n", &fake).expect_err("the link failed");
    assert_eq!(
        unrecorded.line().to_string(),
        disagreeing(&record, "absent", 1)
    );
    assert!(unrecorded.written());
    assert_eq!(names_in(&scratch.0), ["record.json"]);
    assert_eq!(fs::read(&record).expect("the record reads"), b"x\n");
}

/// Another writer moves the made record aside before the look, which reads the name as absent.
/// Just before the count read, the writer removes the dot-prefixed name where it still stands and
/// moves the record back, so the count reads 1 and `write_record` reports a record that may
/// stand. In the `relinked` row the writer also links the record to the dot-prefixed name once
/// the count is read; the count read decides, so the line is the same. In the `stays` row the
/// record stays aside through the return, and the aside entry holds the judge's bytes. In the
/// control row the writer removes the record it moved aside: the count reads 0 and the line is
/// the unwritten record's. In every row the writer finds the dot-prefixed name already removed.
#[test]
fn a_record_moved_aside_for_the_look_and_back_at_the_count_read_may_stand() {
    for row in ["relinked", "back", "stays", "removed"] {
        let scratch = Scratch::new("gameday-record");
        let root = held_dir();
        let (record, aside) = (scratch.0.join("record.json"), scratch.0.join("aside.json"));
        let target = check_target(root.as_os_str(), record.as_os_str(), &Disk).expect("checked");
        let own = Rc::new(RefCell::new(PathBuf::new()));
        let (top, seen, again) = (scratch.0.clone(), Rc::clone(&own), Rc::clone(&own));
        let (from, to) = (record.clone(), aside.clone());
        let (moved, home) = (aside.clone(), record.clone());
        let stands = record.clone();
        let found_gone = Rc::new(Cell::new(None));
        let links_behind_the_count = Rc::new(Cell::new(None));
        let (gone, links) = (Rc::clone(&found_gone), Rc::clone(&links_behind_the_count));
        let fake = Fake {
            link: LinkStep::MadeThenFails(libc::EIO),
            after_link: edit(true, move || {
                *seen.borrow_mut() = temporary_in(&top);
                fs::rename(&from, &to).expect("moved aside");
            }),
            before_count: edit(true, move || {
                match fs::remove_file(&*own.borrow()) {
                    Ok(()) => gone.set(Some(false)),
                    Err(error) if error.kind() == io::ErrorKind::NotFound => gone.set(Some(true)),
                    Err(error) => panic!("{error}"),
                }
                match row {
                    "stays" => {}
                    "removed" => fs::remove_file(&moved).expect("removed"),
                    _ => fs::rename(&moved, &home).expect("moved back"),
                }
            }),
            after_count: edit(row == "relinked", move || {
                fs::hard_link(&stands, &*again.borrow()).expect("linked");
                links.set(Some(
                    fs::metadata(&stands).expect("the record reads").nlink(),
                ));
            }),
            ..Fake::default()
        };
        let unrecorded = write_record(&target, b"x\n", &fake).expect_err("the link failed");
        if row == "removed" {
            assert_eq!(unrecorded.line().to_string(), UNWRITTEN, "{row}");
            assert!(!unrecorded.written(), "{row}");
            assert!(names_in(&scratch.0).is_empty(), "{row}");
        } else {
            let line = unrecorded.line().to_string();
            assert_eq!(line, disagreeing(&record, "absent", 1), "{row}");
            assert!(unrecorded.written(), "{row}");
            let (left, holds) = if row == "stays" {
                ("aside.json", &aside)
            } else {
                ("record.json", &record)
            };
            assert_eq!(names_in(&scratch.0), [left], "{row}");
            assert_eq!(fs::read(holds).expect("the record reads"), b"x\n", "{row}");
        }
        assert_eq!(
            found_gone.get(),
            Some(true),
            "{row}: the judge removed its own name"
        );
        let relinked = (row == "relinked").then_some(2);
        assert_eq!(links_behind_the_count.get(), relinked, "{row}");
    }
}

/// Behind a link error, a name that holds the file gives `Ok`. An absent name beside a count of
/// 0 gives the unwritten record's line, or the appeared entry's for `EEXIST`. A failed look, a
/// name read as absent beside a count of 1, and a failed removal of the dot-prefixed name each
/// give the line of a record that may stand. In every row that reads the count, the read follows
/// removal of the dot-prefixed name.
#[test]
fn each_reading_behind_a_link_error_gives_its_line() {
    let eacces = LookStep::Fails(libc::EACCES);
    let absent = LookStep::Answers(Standing::Absent);
    let rows = [
        ("written", true, libc::EIO, LookStep::Real, false),
        ("unwritten", false, libc::EIO, LookStep::Real, false),
        ("appeared", false, libc::EEXIST, LookStep::Real, false),
        ("unread", false, libc::EIO, eacces, false),
        ("linked", true, libc::EIO, absent, false),
        ("kept", false, libc::EIO, LookStep::Real, true),
    ];
    for (row, made, code, look, keep_temporary) in rows {
        let scratch = Scratch::new("gameday-record");
        let root = held_dir();
        let record = scratch.0.join("record.json");
        let target = check_target(root.as_os_str(), record.as_os_str(), &Disk).expect("checked");
        let own = Rc::new(RefCell::new(PathBuf::new()));
        let own_at_count = Rc::new(Cell::new(None));
        let (top, seen) = (scratch.0.clone(), Rc::clone(&own));
        let (named, stood) = (Rc::clone(&own), Rc::clone(&own_at_count));
        let fake = Fake {
            link: if made {
                LinkStep::MadeThenFails(code)
            } else {
                LinkStep::Fails(code)
            },
            look,
            keep_temporary,
            after_link: edit(true, move || *seen.borrow_mut() = temporary_in(&top)),
            before_count: edit(true, move || stood.set(Some(lexists(&named.borrow())))),
            ..Fake::default()
        };
        let outcome = write_record(&target, b"x\n", &fake);
        let line = outcome.as_ref().map_or_else(
            |unrecorded| unrecorded.line().to_string(),
            |()| String::new(),
        );
        let may_stand = outcome.as_ref().is_err_and(Unrecorded::written);
        let path = shown(&record);
        let stand = |reading: &str| {
            format!(
                "{path} may stand: the link to its name failed (Input/output error) and \
                 {reading}, so the link's outcome is not known and it is no judged record"
            )
        };
        let (expected, stands, counted, left) = match row {
            "written" => (String::new(), false, None, vec!["record.json"]),
            "unwritten" => (UNWRITTEN.to_owned(), false, Some(false), vec![]),
            "appeared" => (
                format!(
                    "{path} appeared while the judge wrote it; it is left as it stands; no \
                     record written"
                ),
                false,
                Some(false),
                vec![],
            ),
            "unread" => (
                stand(
                    "its name cannot be compared with the file the judge wrote (Permission denied)",
                ),
                true,
                None,
                vec![],
            ),
            "linked" => (
                disagreeing(&record, "absent", 1),
                true,
                Some(false),
                vec!["record.json"],
            ),
            _ => (
                stand(
                    "its name reads as absent while the written file's temporary name cannot be \
                     removed (Read-only file system)",
                ),
                true,
                None,
                vec![],
            ),
        };
        assert_eq!((line, may_stand), (expected, stands), "{row}");
        assert_eq!(outcome.is_ok(), row == "written", "{row}");
        assert_eq!(
            own_at_count.get(),
            counted,
            "{row}: the own name at the count read"
        );
        assert_eq!(fake.counted.get(), usize::from(counted.is_some()), "{row}");
        let mut names = names_in(&scratch.0);
        names.retain(|name| !keep_temporary || !name.starts_with(".record.json."));
        assert_eq!(names, left, "{row}");
        assert_eq!(lexists(&own.borrow()), keep_temporary, "{row}");
    }
}

/// A removal of the dot-prefixed name that fails with `EROFS` ends the write as a record that may
/// stand, with the removal's error and before any count read, whether the record's name reads
/// absent or holds another writer's file. Where that removal fails once, the line is the same and
/// `write_record` removes the dot-prefixed name on retry. A removal that succeeds, and one that
/// finds the name already gone, each lead to one count read. The write reports an appeared entry
/// if another writer's file exists or the link returned `EEXIST`; otherwise it reports
/// `UNWRITTEN`. If `record.json` names the judge's file, `write_record` returns `Ok(())` even if
/// removal of the dot-prefixed name fails.
#[test]
fn a_failed_removal_of_the_own_name_leaves_a_record_that_may_stand() {
    let root = held_dir();
    for (code, link, other) in [
        (libc::EIO, "Input/output error", false),
        (libc::EEXIST, "File exists", false),
        (libc::EIO, "Input/output error", true),
    ] {
        for removal in ["fails", "fails once", "made", "gone"] {
            let failed = removal.starts_with("fails");
            let scratch = Scratch::new("gameday-record");
            let record = scratch.0.join("record.json");
            let target =
                check_target(root.as_os_str(), record.as_os_str(), &Disk).expect("checked");
            let (top, at) = (scratch.0.clone(), record.clone());
            let fake = Fake {
                link: LinkStep::Fails(code),
                keep_temporary: removal == "fails",
                keep_temporary_once: Cell::new(removal == "fails once"),
                after_link: edit(true, move || {
                    if other {
                        fs::write(&at, b"another writer's record\n").expect("written");
                    }
                    if removal == "gone" {
                        fs::remove_file(temporary_in(&top)).expect("removed");
                    }
                }),
                ..Fake::default()
            };
            let unrecorded = write_record(&target, b"x\n", &fake).expect_err("the link failed");
            let path = shown(&record);
            let expected = if failed {
                let reads = if other { "another file" } else { "absent" };
                format!(
                    "{path} may stand: the link to its name failed ({link}) and its name reads \
                     as {reads} while the written file's temporary name cannot be removed \
                     (Read-only file system), so the link's outcome is not known and it is no \
                     judged record"
                )
            } else if other || code == libc::EEXIST {
                format!(
                    "{path} appeared while the judge wrote it; it is left as it stands; no \
                     record written"
                )
            } else {
                UNWRITTEN.to_owned()
            };
            let row = format!("{code} other {other} removal {removal}");
            assert_eq!(unrecorded.line().to_string(), expected, "{row}");
            assert_eq!(unrecorded.written(), failed, "{row}");
            let counted = usize::from(!failed);
            assert_eq!(fake.counted.get(), counted, "{row}");
            let names = names_in(&scratch.0);
            let own = names
                .iter()
                .filter(|name| name.starts_with(".record.json."))
                .count();
            assert_eq!(own, usize::from(removal == "fails"), "{row}: {names:?}");
            assert_eq!(names.len() - own, usize::from(other), "{row}: {names:?}");
            if other {
                let stands = fs::read(&record).expect("the other record reads");
                assert_eq!(stands, b"another writer's record\n", "{row}");
            }
        }
    }
    let scratch = Scratch::new("gameday-record");
    let record = scratch.0.join("record.json");
    let target = check_target(root.as_os_str(), record.as_os_str(), &Disk).expect("checked");
    let made = Fake {
        link: LinkStep::MadeThenFails(libc::EIO),
        keep_temporary: true,
        ..Fake::default()
    };
    assert_eq!(write_record(&target, b"x\n", &made), Ok(()));
    assert_eq!(fs::read(&record).expect("the record reads"), b"x\n");
    assert_eq!(made.counted.get(), 0);
}

/// `link_outcome` refuses an `own` of more than one component before any removal and any count
/// read. `link_outcome` reports that `own` cannot be removed because it is not one path
/// component. For `own = "from"`, `link_outcome` removes `from` and returns `Standing::Absent`
/// when `to` is absent and the held file's link count is 0.
#[test]
fn an_own_name_of_more_than_one_component_is_refused_before_any_removal() {
    let scratch = Scratch::new("gameday-record");
    let inner = scratch.0.join("inner");
    fs::create_dir(&inner).expect("made");
    let directory = Disk
        .open_directory(&inner, Links::Refuse)
        .expect("the directory opens");
    fs::write(inner.join("from"), b"x\n").expect("written");
    fs::write(scratch.0.join("outside"), b"another file\n").expect("written");
    let held = File::open(inner.join("from")).expect("the file opens");
    for own in ["../outside", "from/", "..", ""] {
        let fake = Fake::default();
        let created = FileId::of(&held);
        let to = OsStr::new("to");
        let refused = link_outcome(&fake, &directory, &held, created, to, Some(OsStr::new(own)))
            .expect_err("the name is refused");
        assert_eq!(
            unknown_outcome(&refused, "the judge wrote"),
            "its name reads as absent while the written file's temporary name cannot be removed \
             (it is not one path component)",
            "{own:?}"
        );
        assert_eq!(*fake.order.borrow(), ["look"], "{own:?}");
        assert_eq!(fake.counted.get(), 0, "{own:?}");
        assert_eq!(names_in(&scratch.0), ["inner", "outside"], "{own:?}");
        assert_eq!(names_in(&inner), ["from"], "{own:?}");
    }
    let fake = Fake::default();
    let (to, own) = (OsStr::new("to"), OsStr::new("from"));
    let outcome = link_outcome(&fake, &directory, &held, FileId::of(&held), to, Some(own));
    assert_eq!(outcome.expect("decided"), Standing::Absent);
    assert_eq!(*fake.order.borrow(), ["look", "unlink"]);
    assert_eq!(fake.counted.get(), 1);
    assert!(names_in(&inner).is_empty());
}

/// After the last unlink, `Disk::link` on the held file returns `ENOENT`, the count stays 0 and
/// the directory stays empty. While the file has its name, `Disk::link` succeeds.
#[test]
fn a_named_file_at_a_link_count_of_0_takes_no_link() {
    let scratch = Scratch::new("gameday-record");
    let directory = Disk
        .open_directory(&scratch.0, Links::Refuse)
        .expect("the directory opens");
    let (own, again) = (OsStr::new("own"), OsStr::new("again"));
    let held = Disk.create_new(&directory, own).expect("created");
    Disk.link(&held, &directory, again)
        .expect("a file with a name takes a link");
    assert_eq!(Disk.link_count(&held).expect("counted"), 2);
    Disk.unlink(&directory, again).expect("removed");
    Disk.unlink(&directory, own).expect("removed");
    assert_eq!(Disk.link_count(&held).expect("counted"), 0);
    let refused = Disk
        .link(&held, &directory, again)
        .expect_err("a file at a count of 0 takes no link");
    assert_eq!(refused.raw_os_error(), Some(libc::ENOENT));
    assert_eq!(Disk.link_count(&held).expect("counted"), 0);
    assert!(names_in(&scratch.0).is_empty());
}

/// The link attempt returns `EIO`, and the written file retains another name after the judge
/// removes its dot-prefixed name, as on a file system that renames an open file whose last name
/// is removed. A link count of 1 with `record.json` absent yields a diagnostic that the record
/// may stand. In the control arm, a link count of 0 yields `UNWRITTEN`.
#[test]
fn a_written_file_that_keeps_another_name_behind_the_removal_may_stand() {
    for hidden in [true, false] {
        let scratch = Scratch::new("gameday-record");
        let root = held_dir();
        let record = scratch.0.join("record.json");
        let target = check_target(root.as_os_str(), record.as_os_str(), &Disk).expect("checked");
        let top = scratch.0.clone();
        let fake = Fake {
            link: LinkStep::Fails(libc::EIO),
            after_link: edit(hidden, move || {
                fs::hard_link(temporary_in(&top), top.join("hidden")).expect("linked");
            }),
            ..Fake::default()
        };
        let unrecorded = write_record(&target, b"x\n", &fake).expect_err("the link failed");
        let line = unrecorded.line().to_string();
        if hidden {
            assert_eq!(line, disagreeing(&record, "absent", 1));
            assert_eq!(names_in(&scratch.0), ["hidden"]);
        } else {
            assert_eq!(line, UNWRITTEN);
            assert!(names_in(&scratch.0).is_empty());
        }
        assert_eq!((unrecorded.written(), fake.counted.get()), (hidden, 1));
    }
}

#[test]
fn a_write_whose_link_returns_success_reads_the_held_files_identity_once_ahead_of_the_close() {
    let scratch = Scratch::new("gameday-record");
    let root = held_dir();
    let record = scratch.0.join("record.json");
    let target = check_target(root.as_os_str(), record.as_os_str(), &Disk).expect("checked");
    let fake = Fake::default();
    assert_eq!(write_record(&target, b"x\n", &fake), Ok(()));
    assert_eq!((fake.ids.get(), fake.counted.get()), (1, 0));
    let order = fake.order.borrow();
    let read_at = fake.id_at.get().expect("the identity was read");
    assert_eq!(order[..read_at], ["file sync"]);
    assert_eq!(order[read_at], "close");
    assert!(!order.contains(&"look"));
}

/// The link creates `record.json` and the look answers `Absent`. With no, one and two further
/// names of the created file in the directory, the count read after the judge's removal is 1, 2
/// and 3. Each line says the record may stand and includes the link count, and the record
/// remains. When the look answers `Absent` after a link that made nothing, the count is 0 and the
/// line is the unwritten record's for `EIO` and the appeared entry's for `EEXIST`.
#[test]
fn a_name_read_as_absent_beside_a_link_count_above_0_says_that_the_record_may_stand() {
    let look = LookStep::Answers(Standing::Absent);
    let root = held_dir();
    for extra in 0..3_u64 {
        let scratch = Scratch::new("gameday-record");
        let record = scratch.0.join("record.json");
        let target = check_target(root.as_os_str(), record.as_os_str(), &Disk).expect("checked");
        let top = scratch.0.clone();
        let made = Fake {
            link: LinkStep::MadeThenFails(libc::EIO),
            look,
            after_link: edit(true, move || {
                let own = temporary_in(&top);
                for nth in 0..extra {
                    fs::hard_link(&own, top.join(format!("extra-{nth}"))).expect("linked");
                }
            }),
            ..Fake::default()
        };
        let unrecorded = write_record(&target, b"x\n", &made).expect_err("the link failed");
        let line = unrecorded.line().to_string();
        assert_eq!(line, disagreeing(&record, "absent", 1 + extra));
        assert_eq!((unrecorded.written(), made.counted.get()), (true, 1));
        let mut names: Vec<String> = (0..extra).map(|nth| format!("extra-{nth}")).collect();
        names.push("record.json".to_owned());
        assert_eq!(names_in(&scratch.0), names);
        assert_eq!(fs::read(&record).expect("the record reads"), b"x\n");
    }
    for code in [libc::EIO, libc::EEXIST] {
        let unmade = Fake {
            link: LinkStep::Fails(code),
            look,
            ..Fake::default()
        };
        let (line, written, names, counted, scratch) = counted_write(&unmade);
        let expected = if code == libc::EEXIST {
            format!(
                "{} appeared while the judge wrote it; it is left as it stands; no record written",
                shown(&scratch.0.join("record.json"))
            )
        } else {
            UNWRITTEN.to_owned()
        };
        assert_eq!(line, expected, "{code}");
        assert_eq!((written, counted), (false, 1), "{code}");
        assert!(names.is_empty(), "{code}: {names:?}");
    }
}

/// A name read as another file beside a link count of 1 is a record that may stand. With the
/// same answer and a link count of 0, the judge reports that another entry appeared and that no
/// record was written.
#[test]
fn a_name_read_as_another_file_beside_a_link_count_of_1_says_that_the_record_may_stand() {
    let look = LookStep::Answers(Standing::Other);
    let made = Fake {
        link: LinkStep::MadeThenFails(libc::EIO),
        look,
        ..Fake::default()
    };
    let (line, written, names, counted, scratch) = counted_write(&made);
    assert_eq!(
        line,
        disagreeing(&scratch.0.join("record.json"), "another file", 1)
    );
    assert_eq!((written, counted), (true, 1));
    assert_eq!(names, ["record.json"]);
    let unmade = Fake {
        link: LinkStep::Fails(libc::EIO),
        look,
        ..Fake::default()
    };
    let (line, written, names, counted, scratch) = counted_write(&unmade);
    assert_eq!(
        line,
        format!(
            "{} appeared while the judge wrote it; it is left as it stands; no record written",
            shown(&scratch.0.join("record.json"))
        )
    );
    assert_eq!((written, counted), (false, 1));
    assert!(names.is_empty(), "{names:?}");
}

/// If the name is absent and the link-count read fails, the diagnostic says the record may stand
/// and reports both the link error and the count-read error. A link count of 0 yields
/// `UNWRITTEN`. After a link error, `write_record` publishes the record without reading the link
/// count if the name identifies the created file. A successful link publishes the record
/// directly, skipping both the name lookup and the link-count read.
#[test]
fn a_link_count_that_cannot_be_read_says_that_the_record_may_stand() {
    let uncounted = Fake {
        link: LinkStep::Fails(libc::EIO),
        failing_count: true,
        ..Fake::default()
    };
    let (line, written, names, counted, scratch) = counted_write(&uncounted);
    assert_eq!(
        line,
        format!(
            "{} may stand: the link to its name failed (Input/output error) and its name cannot \
             be compared with the file the judge wrote (Stale file handle), so the link's outcome \
             is not known and it is no judged record",
            shown(&scratch.0.join("record.json"))
        )
    );
    assert_eq!((written, counted), (true, 1));
    assert!(names.is_empty(), "{names:?}");
    let read = Fake {
        link: LinkStep::Fails(libc::EIO),
        ..Fake::default()
    };
    let (line, written, _, counted, _scratch) = counted_write(&read);
    assert_eq!(line, UNWRITTEN);
    assert_eq!((written, counted), (false, 1));
    for link in [LinkStep::MadeThenFails(libc::EIO), LinkStep::Real] {
        let scratch = Scratch::new("gameday-record");
        let root = held_dir();
        let record = scratch.0.join("record.json");
        let target = check_target(root.as_os_str(), record.as_os_str(), &Disk).expect("checked");
        let linked = Fake {
            link,
            failing_count: true,
            ..Fake::default()
        };
        assert_eq!(write_record(&target, b"x\n", &linked), Ok(()));
        assert_eq!(linked.counted.get(), 0);
        assert_eq!(fs::read(&record).expect("the record reads"), b"x\n");
        let looks = usize::from(matches!(link, LinkStep::MadeThenFails(_)));
        let order = linked.order.borrow();
        assert_eq!(order.iter().filter(|step| **step == "look").count(), looks);
        assert_eq!(order.iter().filter(|step| **step == "unlink").count(), 1);
    }
}

#[test]
fn the_look_compares_the_records_name_with_the_created_file_and_follows_no_link() {
    let scratch = Scratch::new("gameday-record");
    let (first, moved) = (scratch.0.join("first"), scratch.0.join("moved"));
    fs::create_dir(&first).expect("made");
    let directory = Disk
        .open_directory(&first, Links::Refuse)
        .expect("the directory opens");
    let (from, to) = (OsStr::new("from"), OsStr::new("to"));
    fs::write(first.join(from), b"the judge's file\n").expect("written");
    let own = File::open(first.join(from)).expect("the file opens");
    let created = FileId::of(&own).expect("the open file's numbers read");
    let look_at = |name: &OsStr| {
        Disk.standing(&directory, created, name)
            .map_err(|error| (error.kind(), error.raw_os_error()))
    };
    let look = || look_at(to);
    assert_eq!(look(), Ok(Standing::Absent));
    fs::hard_link(first.join(from), first.join(to)).expect("linked");
    assert_eq!(look(), Ok(Standing::Linked));
    let beneath = look_at(OsStr::new("to/beneath"));
    let failed = Err((io::ErrorKind::NotADirectory, Some(libc::ENOTDIR)));
    assert_eq!(beneath, failed, "a failed read is no absent name");
    let nul = look_at(OsStr::new("to\0"));
    assert_eq!(nul, Err((io::ErrorKind::InvalidInput, None)));
    fs::rename(&first, &moved).expect("the opened directory moves");
    fs::create_dir(&first).expect("made");
    assert!(
        !lexists(&first.join(to)),
        "the directory's path names no record"
    );
    assert_eq!(look(), Ok(Standing::Linked));
    fs::remove_file(moved.join(from)).expect("removed");
    assert_eq!(look(), Ok(Standing::Linked), "the other name is not read");
    fs::hard_link(moved.join(to), moved.join(from)).expect("linked");
    fs::remove_file(moved.join(to)).expect("removed");
    fs::write(moved.join(to), b"the judge's file\n").expect("written");
    assert_eq!(look(), Ok(Standing::Other));
    fs::remove_file(moved.join(to)).expect("removed");
    symlink(from, moved.join(to)).expect("linked");
    let through = File::open(moved.join(to)).expect("the link resolves");
    assert_eq!(
        FileId::of(&through).expect("the open file's numbers read"),
        created,
        "a look that followed the link would find the judge's file"
    );
    assert_eq!(look(), Ok(Standing::Other));
    fs::remove_file(moved.join(to)).expect("removed");
    assert_eq!(look(), Ok(Standing::Absent));
}
