#![cfg(target_os = "linux")]

use std::fs::{self, DirBuilder, File};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::gameday::{CATALOG, FILE_LIMIT, FleetBounds, PROFILES, parse_input, run};
use kestrike_tools::host_stop::Disk;
use kestrike_tools::json::{Value, indented_by, line, parse_unique};
use kestrike_tools::python::hexdigest;
use kestrike_tools::temp_dir::make_temp_dir;
use kestrike_tools::text::Text;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");

fn tree() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout's top resolves")
}

fn held() -> PathBuf {
    tree().join("scripts/gameday-fixtures/held")
}

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let parent = std::env::temp_dir()
            .canonicalize()
            .expect("the temporary directory resolves");
        Self(
            make_temp_dir("kestrike-tools-gameday-judge-", &parent)
                .expect("the scratch directory is made"),
        )
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn input(path: &Path, what: &str) -> Value {
    let data = fs::read(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    parse_input(&data, what).unwrap_or_else(|refusal| panic!("{refusal}"))
}

fn decoded(path: &Path) -> Value {
    let data = fs::read(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    parse_unique(std::str::from_utf8(&data).expect("UTF-8")).expect("JSON")
}

fn member<'v>(value: &'v Value, key: &str) -> &'v Value {
    match value {
        Value::Object(object) => object.get(key).unwrap_or_else(|| panic!("{key} stands")),
        other => panic!("{other:?} is an object"),
    }
}

fn text(words: &str) -> Value {
    Value::String(Text::from(words))
}

fn judge(evidence: &Path, record: &Path) -> Command {
    let mut command = Command::new(BINARY);
    command
        .arg(tree())
        .arg("gameday-judge")
        .arg("--evidence")
        .arg(evidence)
        .arg("--record")
        .arg(record)
        .stdin(Stdio::null());
    command
}

fn ended(mut child: Child, within: Duration) -> ExitStatus {
    let deadline = Instant::now() + within;
    loop {
        if let Some(status) = child.try_wait().expect("the judge is waited on") {
            return status;
        }
        if Instant::now() >= deadline {
            child.kill().expect("the judge is killed");
            child.wait().expect("the judge is reaped");
            panic!("the judge ends within {within:?}");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn copied(from: &Path, to: &Path) {
    DirBuilder::new()
        .mode(0o700)
        .create(to)
        .expect("the copy is made");
    for entry in fs::read_dir(from).expect("the fixture lists") {
        let entry = entry.expect("the fixture lists");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("the type reads").is_dir() {
            copied(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).expect("the file is copied");
        }
    }
}

fn rewritten(path: &Path, change: impl FnOnce(&mut Vec<Value>)) {
    let data = fs::read_to_string(path).expect("the lines read");
    let mut rows: Vec<Value> = data
        .lines()
        .map(|row| parse_unique(row).expect("a JSON line"))
        .collect();
    change(&mut rows);
    let lines: String = rows.iter().map(|row| line(row) + "\n").collect();
    fs::write(path, lines).expect("the lines are written");
}

fn put(object: &mut Value, key: &str, new: Value) {
    match object {
        Value::Object(members) => members.insert(key, new),
        other => panic!("{other:?} is an object"),
    }
}

fn write_json(path: &Path, value: &Value) {
    let written = indented_by(value, 1).expect("the value is finite") + "\n";
    fs::write(path, written).expect("the file is written");
}

fn resealed(root: &Path) {
    let mut coverage = decoded(&root.join("coverage.json"));
    let Value::Object(spans) = &coverage else {
        panic!("the coverage is an object")
    };
    let counts: Vec<(Text, usize)> = spans
        .iter()
        .map(|(rel, _)| {
            let data = fs::read(root.join(rel.to_str().expect("UTF-8"))).expect("reads");
            (
                rel.clone(),
                data.iter().filter(|byte| **byte == b'\n').count(),
            )
        })
        .collect();
    for (rel, count) in counts {
        let rel = rel.to_str().expect("UTF-8");
        let mut span = member(&coverage, rel).clone();
        put(
            &mut span,
            "lines",
            parse_unique(&count.to_string()).expect("a count"),
        );
        put(&mut coverage, rel, span);
    }
    write_json(&root.join("coverage.json"), &coverage);
    let seal = root.join("injection/collected.json");
    let mut sealed = decoded(&seal);
    let mut files = member(&sealed, "files").clone();
    let Value::Object(digests) = &files else {
        panic!("the seal names its files")
    };
    let rels: Vec<String> = digests
        .iter()
        .map(|(rel, _)| rel.to_str().expect("UTF-8").to_owned())
        .collect();
    for rel in rels {
        let digest = hexdigest(&fs::read(root.join(&rel)).expect("a sealed file reads"));
        put(&mut files, &rel, text(&digest));
    }
    put(&mut sealed, "files", files);
    write_json(&seal, &sealed);
}

fn planted(to: &Path, rel: &str, change: impl FnOnce(&mut Vec<Value>)) -> PathBuf {
    copied(&held(), to);
    rewritten(&to.join(rel), change);
    resealed(to);
    to.to_path_buf()
}

fn verdict(record: &Path) -> (Value, Value) {
    let record = decoded(record);
    (
        member(&record, "run_status").clone(),
        member(&record, "verdict").clone(),
    )
}

#[test]
fn the_command_writes_once_exits_by_the_verdict_and_matches_an_in_process_run() {
    let scratch = Scratch::new();
    let record = scratch.0.join("record.json");
    let first = Command::new("/bin/sh")
        .args([
            "-c",
            "\"$0\" \"$1\" gameday-judge --evidence \"$2\" --record \"$3\" >&-",
        ])
        .arg(BINARY)
        .arg(tree())
        .arg(held())
        .arg(&record)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the judge starts with standard output closed");
    let existing = scratch.0.join("existing.json");
    fs::write(&existing, b"").expect("written");
    let full = File::options()
        .write(true)
        .open("/dev/full")
        .expect("/dev/full opens");
    let refused = judge(&held(), &existing)
        .stdout(Stdio::null())
        .stderr(full)
        .spawn()
        .expect("the judge starts");
    let first = first.wait_with_output().expect("the judge ends");
    let refused = ended(refused, Duration::from_secs(30));
    let said = String::from_utf8_lossy(&first.stderr).into_owned();
    let in_process = scratch.0.join("in-process.json");
    let bounds = FleetBounds::new(&tree(), FILE_LIMIT).expect("the top holds no NUL");
    let catalog = input(&tree().join(CATALOG), "the game-day catalog");
    let profiles = input(&tree().join(PROFILES), "the fault-injection profiles");
    let code = run(
        held().as_os_str(),
        in_process.as_os_str(),
        &catalog,
        &profiles,
        &bounds,
        &Disk,
    )
    .expect("the in-process run writes a record");
    assert_eq!(first.status.code(), Some(i32::from(code)), "{said}");
    assert_eq!(refused.code(), Some(2));
    let written = fs::read(&record).expect("the record reads");
    assert_eq!(fs::read(&in_process).expect("the record reads"), written);
    let again = judge(&held(), &record).output().expect("the judge runs");
    assert_eq!(again.status.code(), Some(2));
    let said = String::from_utf8_lossy(&again.stderr);
    assert!(said.contains("no record written"), "{said}");
    assert_eq!(fs::read(&record).expect("the record reads"), written);
    let volume = |rows: &mut Vec<Value>| {
        for row in &mut rows[1..3] {
            put(row, "volume", text("vol-s1-replaced"));
        }
    };
    let root = planted(&scratch.0.join("evidence"), "records/s1.jsonl", volume);
    let disproven = scratch.0.join("disproven.json");
    let output = judge(&root, &disproven).output().expect("the judge runs");
    let said = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{said}");
    assert!(output.stdout.is_empty());
    assert_eq!(verdict(&disproven), (text("COMPLETED"), text("DISPROVEN")));
    let rules = member(&decoded(&disproven), "rules").clone();
    assert_eq!(
        *member(member(&rules, "takeover"), "result"),
        text("disproven")
    );
    let unobserved = planted(&scratch.0.join("unobserved"), "activations.jsonl", |rows| {
        rows.pop().expect("a row stands");
    });
    let inconclusive = scratch.0.join("inconclusive.json");
    let output = judge(&unobserved, &inconclusive)
        .output()
        .expect("the judge runs");
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        verdict(&inconclusive),
        (text("COMPLETED"), text("INCONCLUSIVE"))
    );
}

#[test]
fn the_identity_line_and_named_inputs_leave_the_judgment_as_the_tracked_inputs_give_it() {
    let scratch = Scratch::new();
    let plain = scratch.0.join("plain.json");
    let output = judge(&held(), &plain).output().expect("the judge runs");
    let judged = output.status.code();
    assert!(matches!(judged, Some(0 | 1)), "{judged:?}");
    assert!(output.stdout.is_empty(), "no line without --identity");
    let identified = scratch.0.join("identified.json");
    let output = judge(&held(), &identified)
        .arg("--identity")
        .output()
        .expect("the judge runs");
    assert_eq!(output.status.code(), judged);
    let image = hexdigest(&fs::read(BINARY).expect("the binary reads"));
    assert_eq!(output.stdout, format!("sha256 {image}\n").into_bytes());
    assert_eq!(
        fs::read(&identified).expect("reads"),
        fs::read(&plain).expect("reads")
    );
    let full = File::options()
        .write(true)
        .open("/dev/full")
        .expect("/dev/full opens");
    let unwritten = scratch.0.join("unwritten.json");
    let output = judge(&held(), &unwritten)
        .arg("--identity")
        .stdout(full)
        .output()
        .expect("the judge runs");
    assert_eq!(output.status.code(), Some(2));
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(
        said.starts_with("gameday-judge: standard output: "),
        "{said}"
    );
    assert!(said.ends_with("; no record written\n"), "{said}");
    assert!(!unwritten.exists());
    let (catalog, profiles) = (
        scratch.0.join("catalog.json"),
        scratch.0.join("profiles.json"),
    );
    fs::copy(tree().join(CATALOG), &catalog).expect("copied");
    fs::copy(tree().join(PROFILES), &profiles).expect("copied");
    let named = scratch.0.join("named.json");
    let output = judge(&held(), &named)
        .arg("--catalog")
        .arg(&catalog)
        .arg("--profiles")
        .arg(&profiles)
        .output()
        .expect("the judge runs");
    assert_eq!(output.status.code(), judged);
    assert_eq!(
        fs::read(&named).expect("reads"),
        fs::read(&plain).expect("reads")
    );
    fs::write(&profiles, b"{").expect("written");
    let unprofiled = scratch.0.join("unprofiled.json");
    let output = judge(&held(), &unprofiled)
        .arg("--profiles")
        .arg(&profiles)
        .output()
        .expect("the judge runs");
    assert_eq!(output.status.code(), Some(2));
    let said = String::from_utf8_lossy(&output.stderr);
    let head = "gameday-judge: Refusal: the fault-injection profiles is not JSON: ";
    assert!(said.starts_with(head), "{said}");
    assert!(said.ends_with("; no record written\n"), "{said}");
    assert!(!unprofiled.exists());
    fs::write(&catalog, b"{").expect("written");
    let refused = scratch.0.join("refused.json");
    let output = judge(&held(), &refused)
        .arg("--catalog")
        .arg(&catalog)
        .arg("--identity")
        .output()
        .expect("the judge runs");
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(output.stdout, format!("sha256 {image}\n").into_bytes());
    let said = String::from_utf8_lossy(&output.stderr);
    let head = "gameday-judge: Refusal: the game-day catalog is not JSON: ";
    assert!(said.starts_with(head), "{said}");
    assert!(said.ends_with("; no record written\n"), "{said}");
    assert!(!refused.exists());
}

/// The shell of [`behind_the_limit_step`] exits with `REFUSED` where its limit step fails. The
/// judge's own statuses in these cases are 0, 1, 2 and 120.
const REFUSED: i32 = 125;

/// The finite hard file size limit, in bytes, that a case sets ahead of a shell. It is a whole
/// number of the shell's blocks of 512 bytes and holds the judge's record.
const CEILING: u64 = 1 << 20;

/// An unprivileged process may raise its soft limit up to its hard limit.
/// A POSIX shell reads the operand of `ulimit -f` in units of 512 bytes.
///
/// `env --default-signal=XFSZ` makes the exit at the limit depend on the tool's own ignore of
/// `SIGXFSZ`, whatever disposition this test process passes on.
fn behind_the_limit_step(blocks: Option<u64>, ceiling: Option<u64>) -> Command {
    use std::os::unix::process::CommandExt;

    let step = match blocks {
        Some(blocks) => format!("ulimit -f {blocks}"),
        None => "hard=$(ulimit -H -f) && [ -n \"$hard\" ] && ulimit -S -f \"$hard\"".to_owned(),
    };
    let script =
        format!("{{ {step}; }} || exit {REFUSED}; exec /usr/bin/env --default-signal=XFSZ \"$@\"");
    let mut shell = Command::new("/bin/sh");
    shell.args(["-c", &script, "sh"]).stdin(Stdio::null());
    if let Some(ceiling) = ceiling {
        let limit = libc::rlimit64 {
            rlim_cur: 0,
            rlim_max: ceiling,
        };
        // SAFETY: the closure runs in the child between fork and exec. It calls `setrlimit64`, a
        // system call that takes no lock and allocates nothing, on the `rlimit64` it captured,
        // and reads `errno`.
        unsafe {
            shell.pre_exec(
                move || match libc::setrlimit64(libc::RLIMIT_FSIZE, &limit) {
                    0 => Ok(()),
                    _ => Err(std::io::Error::last_os_error()),
                },
            );
        }
    }
    shell
}

/// `stepped` runs a shell of [`behind_the_limit_step`] and returns the output of the program the
/// shell put in its place.
///
/// # Errors
///
/// A run that ends with [`REFUSED`] returns the shell's standard error: the limit step failed and
/// the program did not start, or the program gave that status itself.
///
/// # Panics
///
/// `stepped` panics where the shell does not start, which includes a ceiling the forked child
/// cannot set.
fn stepped(mut shell: Command) -> Result<std::process::Output, String> {
    let output = shell
        .output()
        .expect("the shell starts under its file size limits");
    if output.status.code() == Some(REFUSED) {
        return Err(format!(
            "the shell could not set its file size limit, or the program gave the shell's status \
             for that, {REFUSED}: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(output)
}

/// `limited` runs the judge on the held evidence behind the limit step of
/// [`behind_the_limit_step`], with `record` as its record.
fn limited(
    record: &Path,
    blocks: Option<u64>,
    ceiling: Option<u64>,
) -> Result<std::process::Output, String> {
    let mut shell = behind_the_limit_step(blocks, ceiling);
    shell
        .arg(BINARY)
        .arg(tree())
        .args(["gameday-judge", "--evidence"])
        .arg(held())
        .arg("--record")
        .arg(record);
    stepped(shell)
}

#[test]
fn a_refused_command_line_the_help_and_a_file_size_limit_end_with_the_tools_codes() {
    let scratch = Scratch::new();
    let usage = "usage: gameday-judge [-h] --evidence EVIDENCE --record RECORD [--catalog CATALOG] \
[--profiles PROFILES] [--identity]\n";
    let unrecorded = || {
        let mut command = Command::new(BINARY);
        command
            .arg(tree())
            .args(["gameday-judge", "--evidence"])
            .arg(held())
            .stdin(Stdio::null());
        command
    };
    let missing = unrecorded().output().expect("the judge runs");
    assert_eq!(missing.status.code(), Some(2));
    assert_eq!(
        String::from_utf8_lossy(&missing.stderr),
        format!("{usage}gameday-judge: error: the following arguments are required: --record\n")
    );
    let full = File::options()
        .write(true)
        .open("/dev/full")
        .expect("/dev/full opens");
    let unsaid = unrecorded()
        .stdout(Stdio::null())
        .stderr(full)
        .status()
        .expect("the judge runs");
    assert_eq!(unsaid.code(), Some(120));
    let record = scratch.0.join("record.json");
    let unknown = judge(&held(), &record)
        .arg("--other")
        .output()
        .expect("the judge runs");
    assert_eq!(unknown.status.code(), Some(2));
    assert_eq!(
        String::from_utf8_lossy(&unknown.stderr),
        format!("{usage}gameday-judge: error: unrecognized arguments: --other\n")
    );
    assert!(!record.exists());
    let help = Command::new(BINARY)
        .arg(tree())
        .args(["gameday-judge", "-h"])
        .stdin(Stdio::null())
        .output()
        .expect("the judge runs");
    assert_eq!(help.status.code(), Some(0));
    let shown = String::from_utf8_lossy(&help.stdout);
    let head = format!("{usage}\nJudge one run of GD-2 from its evidence directory.\n");
    assert!(shown.starts_with(&head), "{shown}");
    assert!(help.stderr.is_empty());
    let unbounded = scratch.0.join("unbounded.json");
    let output = limited(&unbounded, None, None).expect("the shell raises its soft limit");
    assert!(
        matches!(output.status.code(), Some(0 | 1)),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(unbounded.exists());
    let out = scratch.0.join("out");
    DirBuilder::new()
        .mode(0o700)
        .create(&out)
        .expect("the directory is made");
    let output =
        limited(&out.join("record.json"), Some(1), None).expect("the shell lowers its limits");
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        "gameday-judge: the record cannot be written: File too large; no record written\n"
    );
    assert_eq!(fs::read_dir(&out).expect("the directory lists").count(), 0);
}

/// `ceiling` returns [`CEILING`], the hard limit the cases below set ahead of their shells.
///
/// # Panics
///
/// `ceiling` panics, naming this process's hard file size limit and [`CEILING`], where that hard
/// limit is below [`CEILING`]: the forked child cannot raise its hard limit to the ceiling.
fn ceiling() -> u64 {
    let own = rustix::process::getrlimit(rustix::process::Resource::Fsize).maximum;
    if let Some(own) = own.filter(|own| *own < CEILING) {
        panic!(
            "the hard file size limit of {own} bytes is below the {CEILING} bytes the case \
             starts its shell under"
        );
    }
    CEILING
}

/// The shell starts under a soft file size limit of 0 and a finite hard limit. Its unbounded limit
/// step sets the soft limit equal to that hard limit: a shell started behind the step prints the
/// hard limit's blocks for both limits, and the judge behind the step writes its record, which
/// needs a soft limit above 0.
#[test]
fn an_unbounded_start_below_a_finite_hard_file_size_limit_runs_the_judge_at_that_limit() {
    let scratch = Scratch::new();
    let ceiling = ceiling();
    let mut probe = behind_the_limit_step(None, Some(ceiling));
    probe.args(["/bin/sh", "-c", "ulimit -S -f && ulimit -H -f"]);
    let shown = stepped(probe).expect("the shell raises its soft limit");
    let blocks = ceiling / 512;
    assert_eq!(
        (
            shown.status.code(),
            String::from_utf8_lossy(&shown.stdout).as_ref()
        ),
        (Some(0), format!("{blocks}\n{blocks}\n").as_str()),
        "{}",
        String::from_utf8_lossy(&shown.stderr)
    );
    let record = scratch.0.join("record.json");
    let output = limited(&record, None, Some(ceiling)).expect("the shell raises its soft limit");
    assert!(
        matches!(output.status.code(), Some(0 | 1)),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let held = fs::metadata(&record).expect("the judge wrote its record");
    assert!(held.len() > 0 && held.len() <= ceiling, "{}", held.len());
}

/// A limit step that asks for more blocks than the hard limit holds fails in a process without
/// privilege. The shell then exits with [`REFUSED`] before the judge starts, and `limited`
/// returns the shell's refusal.
#[test]
fn a_limit_step_above_the_hard_file_size_limit_is_refused_and_starts_no_judge() {
    if rustix::process::geteuid().is_root() {
        eprintln!("skipped: uid 0 may hold CAP_SYS_RESOURCE, which lets the shell raise its limit");
        return;
    }
    let scratch = Scratch::new();
    let ceiling = ceiling();
    let record = scratch.0.join("record.json");
    let refused = limited(&record, Some(ceiling / 512 * 2), Some(ceiling));
    let said = match refused {
        Ok(output) => panic!("a refused limit gave {}", output.status),
        Err(said) => said,
    };
    assert!(
        said.starts_with("the shell could not set its file size limit"),
        "{said}"
    );
    assert!(!record.exists());
}

fn changed(path: &Path, change: impl FnOnce(&mut Value)) {
    let mut value = decoded(path);
    change(&mut value);
    write_json(path, &value);
}

/// Both arms remove the stop marks and set the restoration time to 99, before the run window's
/// start, so they differ only in whether the seal names `injection/restoration.json`.
fn restored_before_the_start(to: &Path, sealed: bool) {
    copied(&held(), to);
    let mut unnamed = vec!["injection/stop.json", "injection/stopped.json"];
    for mark in &unnamed {
        fs::remove_file(to.join(mark)).expect("the mark is removed");
    }
    if !sealed {
        unnamed.push("injection/restoration.json");
    }
    changed(&to.join("injection/restoration.json"), |restoration| {
        put(restoration, "time", parse_unique("99").expect("a time"));
    });
    changed(&to.join("injection/collected.json"), |seal| {
        let Value::Object(seal) = seal else {
            panic!("the seal is an object")
        };
        let Some(Value::Object(files)) = seal.get_mut("files") else {
            panic!("the seal names its files")
        };
        for mark in unnamed {
            files.remove(mark).expect("the seal names the mark");
        }
    });
    resealed(to);
}

#[test]
fn an_unsealed_restoration_dated_before_the_run_window_exits_2_and_a_sealed_one_is_judged() {
    let scratch = Scratch::new();
    let (named, unnamed) = (scratch.0.join("named"), scratch.0.join("unnamed"));
    restored_before_the_start(&named, true);
    restored_before_the_start(&unnamed, false);
    let judged = scratch.0.join("judged.json");
    let output = judge(&named, &judged).output().expect("the judge runs");
    let said = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{said}");
    assert_eq!(
        member(&decoded(&judged), "run_status"),
        &text("FAILED_TO_INJECT")
    );
    let refused = scratch.0.join("refused.json");
    let output = judge(&unnamed, &refused).output().expect("the judge runs");
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        "gameday-judge: injection/restoration.json stands unsealed and dates 99, less than the clock \
         error after the run window's end 400, so the seal must name it; no record written\n"
    );
    assert!(!refused.exists());
}

#[test]
fn a_catalog_is_read_as_readiness_reads_it_and_a_digest_input_it_lacks_is_exit_2() {
    let read =
        |path: &str| fs::read(tree().join(path)).unwrap_or_else(|error| panic!("{path}: {error}"));
    let parsed = |data: &[u8], what: &str| {
        kestrike_tools::recovery_packages::parse(data, &Text::from(what))
            .unwrap_or_else(|refusal| panic!("{refusal}"))
    };
    let committed = String::from_utf8(read(CATALOG)).expect("the catalog reads as UTF-8");
    let mut raw = kestrike_tools::text::newlines(committed);
    for (name, value) in [
        ("re-enrollment-drain", "100"),
        ("origin-load", "2.0000000000000001"),
    ] {
        let mark = "\"value\": ";
        let named = raw
            .find(&format!("\"{name}\""))
            .unwrap_or_else(|| panic!("{name} stands"));
        let at = named + raw[named..].find(mark).expect("a value follows the name") + mark.len();
        let ends = [",", "\n", "}"]
            .iter()
            .filter_map(|end| raw[at..].find(end));
        let end = at + ends.min().expect("the value ends");
        raw.replace_range(at..end, value);
    }
    let catalog = parsed(raw.as_bytes(), "catalog");
    let budget = member(member(member(&catalog, "budgets"), "origin-load"), "value");
    assert_eq!(budget, &Value::Float(2.0));
    let scratch = Scratch(
        make_temp_dir(
            "kestrike-tools-gameday-judge-",
            crate::scratch_support::scratch_root(),
        )
        .expect("the scratch directory is made"),
    );
    let launched = |name: &str, written: &str| {
        let path = scratch.0.join(format!("{name}.json"));
        fs::write(&path, written).expect("the catalog is written");
        let record = scratch.0.join(format!("{name}-record.json"));
        let output = judge(&held(), &record)
            .arg("--catalog")
            .arg(&path)
            .output()
            .expect("the judge runs");
        let kept = fs::symlink_metadata(&record)
            .is_ok()
            .then(|| decoded(&record));
        let said = String::from_utf8(output.stderr).expect("the judge's standard error is UTF-8");
        (output.status.code(), said, kept)
    };
    let (code, said, kept) = launched("kept", &raw);
    let kept = kept.unwrap_or_else(|| panic!("the tool refused: {said}"));
    let Value::Array(entries) = member(&catalog, "entries") else {
        panic!("the catalog's entries are a list")
    };
    let mut packages = kestrike_tools::json::Object::new();
    for entry in entries {
        let Value::String(id) = member(entry, "id") else {
            panic!("{entry:?} holds a text id")
        };
        packages.insert(id.clone(), entry.clone());
    }
    let context = kestrike_tools::readiness::Context {
        files: Vec::new(),
        acceptance: Value::Null,
        acceptance_cited: kestrike_tools::readiness::Cited {
            sources: std::collections::BTreeSet::new(),
            ids: std::collections::BTreeSet::new(),
        },
        catalog: kestrike_tools::json::Object::new(),
        fis: parsed(&read(PROFILES), "fault-injection profiles"),
        gamedays: Some(catalog.clone()),
        packages: Some(packages),
        root: tree(),
    };
    let readiness = parsed(&read(kestrike_tools::readiness::RECORD), "readiness record");
    let Value::Object(readiness) = readiness else {
        panic!("the readiness record is an object")
    };
    let (report, _) = kestrike_tools::readiness::check_gamedays(&readiness, &context)
        .unwrap_or_else(|refusal| panic!("{refusal}"));
    let report = Value::Object(report);
    assert_eq!(
        (code, member(&kept, "catalog_sha256")),
        (Some(0), member(member(&report, "GD-2"), "digest"))
    );
    let gd2_at = raw.find("\"id\": \"GD-2\"").expect("GD-2 stands");
    let injection = gd2_at
        + raw[gd2_at..]
            .find("   \"injection\": ")
            .expect("GD-2 injects");
    let end = injection + raw[injection..].find('\n').expect("the line ends") + 1;
    let lacking = format!("{}{}", &raw[..injection], &raw[end..]);
    let injects = |catalog: &Value| match member(catalog, "entries") {
        Value::Array(entries) => entries
            .iter()
            .find(|entry| member(entry, "id") == &text("GD-2"))
            .map(|gd2| matches!(gd2, Value::Object(gd2) if gd2.get("injection").is_some()))
            .expect("GD-2 stands"),
        other => panic!("{other:?} is a list"),
    };
    assert!(injects(&catalog));
    assert!(!injects(&parsed(lacking.as_bytes(), "catalog")));
    let (lacking_code, lacking_said, lacking_record) = launched("lacking", &lacking);
    assert_eq!(
        (lacking_code, lacking_record),
        (Some(2), None),
        "{lacking_said}"
    );
    assert!(
        lacking_said.contains("lack a field the package digest reads"),
        "{lacking_said}"
    );
}
