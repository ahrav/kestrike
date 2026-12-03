#![cfg(target_os = "linux")]
//! Each case starts the tools binary as `readiness-admission` over a planted top: copies of
//! `CATALOG` and `PROFILES` at their tracked paths and a stand-in at `scripts/tool.sh`, which `bash`
//! reads in the place of the launcher. The stand-in writes its arguments to `$0.log`, copies the
//! catalog to `$0.catalog` and the profiles to `$0.profiles`, prints the image digest, writes the
//! record at the path of `--record=` and exits with the case's code.

use std::ffi::OsStr;
use std::fs::{self, DirBuilder, File};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::gameday::{CATALOG, PROFILES};
use kestrike_tools::json::{Value, parse_unique};
use kestrike_tools::temp_dir::make_temp_dir;

use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const IMAGE: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const SEAL: &str = "5ea15ea15ea15ea15ea15ea15ea15ea15ea15ea15ea15ea15ea15ea15ea15ea1";
/// `WITHIN` limits each run of the tool to 120 seconds.
const WITHIN: Duration = Duration::from_secs(120);

fn tree() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout's top resolves")
}

fn record(verdict: &str, seal: &str) -> String {
    format!(
        r#"{{"schema": 1, "run_status": "COMPLETED", "verdict": "{verdict}", "seal": {{"sha256": "{seal}", "algorithm": "sha256"}}}}"#
    )
}

fn folder(path: &Path) {
    DirBuilder::new()
        .mode(0o700)
        .create(path)
        .unwrap_or_else(|error| panic!("{} is made: {error}", path.display()));
}

fn put(path: &Path, bytes: &[u8]) {
    use std::io::Write;
    File::create_new(path)
        .and_then(|mut file| file.write_all(bytes))
        .unwrap_or_else(|error| panic!("{} is written: {error}", path.display()));
}

fn read(path: &Path) -> Vec<u8> {
    fs::read(path).unwrap_or_else(|error| panic!("{} reads: {error}", path.display()))
}

fn parsed(bytes: &[u8]) -> Value {
    parse_unique(std::str::from_utf8(bytes).expect("UTF-8")).expect("JSON")
}

/// `Top` owns the planted top's scratch directory and removes its whole tree on drop.
struct Top(PathBuf);

impl Drop for Top {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Top {
    /// `new` copies `CATALOG` and `PROFILES`, creates `evidence/`, and writes a stand-in that writes
    /// `written` as the rerun's record and exits with `code`.
    fn new(written: &str, code: i32) -> Self {
        let top = Self(
            make_temp_dir("readiness-admission-", scratch_root()).expect("the scratch is made"),
        );
        for directory in [
            "verification",
            "verification/readiness",
            "scripts",
            "evidence",
        ] {
            folder(&top.0.join(directory));
        }
        for document in [CATALOG, PROFILES] {
            put(&top.0.join(document), &read(&tree().join(document)));
        }
        let stand_in = format!(
            "printf '%s\\n' \"$@\" > \"$0.log\"\n\
             for arg do\n\
             \x20 case $arg in\n\
             \x20   --record=*) record=${{arg#--record=}} ;;\n\
             \x20   --catalog=*) cp -- \"${{arg#--catalog=}}\" \"$0.catalog\" ;;\n\
             \x20   --profiles=*) cp -- \"${{arg#--profiles=}}\" \"$0.profiles\" ;;\n\
             \x20 esac\n\
             done\n\
             printf 'sha256 {IMAGE}\\n'\n\
             printf '%s' '{written}' > \"$record\"\n\
             exit {code}\n"
        );
        put(&top.0.join("scripts/tool.sh"), stand_in.as_bytes());
        top
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.0.join(rel)
    }

    fn stated(&self, name: &str, bytes: &str) -> PathBuf {
        let path = self.path(name);
        put(&path, bytes.as_bytes());
        path
    }

    fn admit(&self, run: &str, record: &Path, seal: &str) -> Ran {
        let evidence = self.path("evidence");
        let args = [
            "--evidence".as_ref(),
            evidence.as_os_str(),
            "--record".as_ref(),
            record.as_os_str(),
            "--seal".as_ref(),
            seal.as_ref(),
        ];
        self.ran(run, &args)
    }

    fn ran(&self, run: &str, args: &[&OsStr]) -> Ran {
        let (out, err) = (
            self.path(&format!("{run}.out")),
            self.path(&format!("{run}.err")),
        );
        let file = |path: &Path| File::create_new(path).expect("an output file is made");
        let mut child = Command::new(BINARY)
            .arg(&self.0)
            .arg("readiness-admission")
            .args(args)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .stdin(Stdio::null())
            .stdout(file(&out))
            .stderr(file(&err))
            .spawn()
            .expect("the tool starts");
        let deadline = Instant::now() + WITHIN;
        let status = loop {
            if let Some(status) = child.try_wait().expect("the tool is waited on") {
                break status;
            }
            if Instant::now() >= deadline {
                child.kill().expect("the tool is killed");
                child.wait().expect("the tool is reaped");
                panic!("the tool ends within {WITHIN:?}");
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        Ran {
            code: status.code(),
            out: String::from_utf8(read(&out)).expect("standard output is UTF-8"),
            err: String::from_utf8(read(&err)).expect("standard error is UTF-8"),
        }
    }

    /// `log` returns the stand-in's arguments, one per line, or `None` where `scripts/tool.sh.log`
    /// is absent.
    fn log(&self) -> Option<Vec<String>> {
        let path = self.path("scripts/tool.sh.log");
        fs::symlink_metadata(&path).ok()?;
        let text = String::from_utf8(read(&path)).expect("the log is UTF-8");
        Some(text.lines().map(str::to_owned).collect())
    }
}

/// `Ran` holds the tool's exit code, `None` where a signal ended it, and its two output streams.
struct Ran {
    code: Option<i32>,
    out: String,
    err: String,
}

fn member<'v>(value: &'v Value, key: &str) -> &'v Value {
    match value {
        Value::Object(members) => members.get(key).unwrap_or_else(|| panic!("{key} stands")),
        other => panic!("{other:?} is an object"),
    }
}

fn words(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("UTF-8"),
        other => panic!("{other:?} is a text"),
    }
}

/// The tool prints `{refused, doubt, image}` in the `json.dumps` layout. The stand-in's arguments
/// are `--fresh-build`, `<scratch>/build` (where `<scratch>` is a `readiness-rerun-*` directory
/// under `<top>/target`), `gameday-judge`, `--evidence=<top>/evidence`,
/// `--record=<scratch>/record.json`, `--catalog=<scratch>/catalog.json`,
/// `--profiles=<scratch>/profiles.json` and `--identity`. The stand-in's catalog and profiles parse
/// to the same values as `CATALOG` and `PROFILES`, and `<top>/target` is empty behind the run.
#[test]
fn a_record_the_rerun_reproduces_under_the_pinned_seal_prints_the_image_and_no_refusal_or_doubt() {
    let written = record("HELD", SEAL);
    let top = Top::new(&written, 0);
    let stated = top.stated("stated.json", &written);
    let ran = top.admit("held", &stated, SEAL);
    assert_eq!((ran.code, ran.err.as_str()), (Some(0), ""));
    let line = format!("{{\"refused\": null, \"doubt\": null, \"image\": \"{IMAGE}\"}}\n");
    assert_eq!(ran.out, line);
    let log = top.log().expect("the stand-in ran");
    let [
        fresh,
        build,
        tool,
        evidence,
        record,
        catalog,
        profiles,
        identity,
    ] = log.as_slice()
    else {
        panic!("the stand-in's words: {log:?}");
    };
    let fixed = [fresh, tool, identity].map(String::as_str);
    assert_eq!(fixed, ["--fresh-build", "gameday-judge", "--identity"]);
    let target = top.path("target");
    let scratch = Path::new(build)
        .parent()
        .expect("the build directory has a parent");
    assert_eq!(Path::new(build), scratch.join("build"));
    assert_eq!(scratch.parent(), Some(target.as_path()));
    let name = scratch
        .file_name()
        .and_then(|name| name.to_str())
        .expect("a name");
    assert!(name.starts_with("readiness-rerun-"), "{name}");
    let given = format!("--evidence={}", top.path("evidence").display());
    assert_eq!(evidence, &given);
    for (word, option, file) in [
        (record, "--record=", "record.json"),
        (catalog, "--catalog=", "catalog.json"),
        (profiles, "--profiles=", "profiles.json"),
    ] {
        assert_eq!(word, &format!("{option}{}", scratch.join(file).display()));
    }
    for (copy, document) in [("catalog", CATALOG), ("profiles", PROFILES)] {
        let copy = read(&top.path(&format!("scripts/tool.sh.{copy}")));
        assert_eq!(
            parsed(&copy),
            parsed(&read(&top.path(document))),
            "{document}"
        );
    }
    let left: Vec<_> = fs::read_dir(&target).expect("the target lists").collect();
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn an_absent_evidence_directory_prints_the_doubt_that_names_it_and_starts_no_rerun() {
    let written = record("HELD", SEAL);
    let top = Top::new(&written, 0);
    let stated = top.stated("stated.json", &written);
    let evidence = top.path("evidence");
    fs::remove_dir(&evidence).expect("the evidence directory is removed");
    let ran = top.admit("absent", &stated, SEAL);
    assert_eq!((ran.code, ran.err.as_str()), (Some(0), ""));
    let doubt = format!(
        "the evidence directory '{}' is absent, so no rerun of the game-day judge confirms the record",
        evidence.display()
    );
    let line = format!("{{\"refused\": null, \"doubt\": \"{doubt}\", \"image\": null}}\n");
    assert_eq!(ran.out, line);
    assert_eq!(top.log(), None);
    folder(&evidence);
    let control = top.admit("present", &stated, SEAL);
    assert_eq!((control.code, control.err.as_str()), (Some(0), ""));
    assert!(
        top.log().is_some(),
        "the stand-in starts beside the directory"
    );
}

#[test]
fn control_a_stated_seal_other_than_the_pinned_one_is_refused_missing_by_both_seals() {
    let other = "07e507e507e507e507e507e507e507e507e507e507e507e507e507e507e507e5";
    let top = Top::new(&record("HELD", SEAL), 0);
    let stated = top.stated("stated.json", &record("HELD", other));
    let ran = top.admit("other", &stated, SEAL);
    assert_eq!((ran.code, ran.err.as_str()), (Some(0), ""));
    let printed = parsed(ran.out.as_bytes());
    let refused = member(&printed, "refused");
    assert_eq!(words(member(refused, "grade")), "MISSING", "{}", ran.out);
    let reason = words(member(refused, "reason"));
    let named = format!("the record's seal {other} differs from the seal_sha256 {SEAL}");
    assert!(reason.contains(&named), "{reason}");
    assert_eq!(member(&printed, "doubt"), &Value::Null);
    assert_eq!(words(member(&printed, "image")), IMAGE);
}

#[test]
fn control_a_stated_verdict_the_rerun_does_not_reproduce_is_refused_failed_by_both_readings() {
    let top = Top::new(&record("DISPROVEN", SEAL), 1);
    let stated = top.stated("stated.json", &record("HELD", SEAL));
    let ran = top.admit("disproven", &stated, SEAL);
    assert_eq!((ran.code, ran.err.as_str()), (Some(0), ""));
    let printed = parsed(ran.out.as_bytes());
    let refused = member(&printed, "refused");
    assert_eq!(words(member(refused, "grade")), "FAILED", "{}", ran.out);
    let reason = words(member(refused, "reason"));
    let named = "the record states COMPLETED HELD and the game-day judge's rerun over the evidence \
                 reads COMPLETED DISPROVEN";
    assert!(reason.contains(named), "{reason}");
    assert_eq!(member(&printed, "doubt"), &Value::Null);
    assert_eq!(words(member(&printed, "image")), IMAGE);
}

fn refused(top: &Top, record: &Path, restore: impl FnOnce() -> PathBuf) -> String {
    let ran = top.admit("refused", record, SEAL);
    assert_eq!((ran.code, ran.out.as_str()), (Some(1), ""), "{}", ran.err);
    assert_eq!(ran.err.find('\n'), Some(ran.err.len() - 1), "{}", ran.err);
    assert_eq!(top.log(), None);
    let control = top.admit("control", &restore(), SEAL);
    assert_eq!((control.code, control.err.as_str()), (Some(0), ""));
    assert!(top.log().is_some(), "the stand-in starts on the control");
    ran.err
}

#[test]
fn an_absent_stated_record_exits_1_with_the_reason_its_read_gives() {
    let written = record("HELD", SEAL);
    let top = Top::new(&written, 0);
    let absent = top.path("stated.json");
    let line = refused(&top, &absent, || top.stated("stated.json", &written));
    let reason = format!(
        "readiness-admission: the stated record '{}' is unreadable: No such file or directory\n",
        absent.display()
    );
    assert_eq!(line, reason);
}

#[test]
fn a_stated_record_that_is_no_json_exits_1_with_the_parsers_reason() {
    let written = record("HELD", SEAL);
    let top = Top::new(&written, 0);
    let broken = top.stated("broken.json", "{");
    let line = refused(&top, &broken, || top.stated("stated.json", &written));
    let lead = "readiness-admission: the stated record is not JSON: ";
    assert!(line.starts_with(lead), "{line}");
}

#[test]
fn a_stated_record_that_repeats_a_key_exits_1() {
    let written = record("HELD", SEAL);
    let top = Top::new(&written, 0);
    let repeated = top.stated(
        "repeated.json",
        &written.replacen('{', r#"{"schema": 0, "#, 1),
    );
    let line = refused(&top, &repeated, || top.stated("stated.json", &written));
    assert_eq!(
        line,
        "readiness-admission: the stated record repeats an object key\n"
    );
}

#[test]
fn an_absent_pinned_document_exits_1_with_the_readers_reason() {
    for (document, what) in [
        (CATALOG, "the game-day catalog"),
        (PROFILES, "the fault-injection profiles"),
    ] {
        let written = record("HELD", SEAL);
        let top = Top::new(&written, 0);
        let stated = top.stated("stated.json", &written);
        let path = top.path(document);
        fs::remove_file(&path).expect("the document is removed");
        let line = refused(&top, &stated, || {
            put(&path, &read(&tree().join(document)));
            stated.clone()
        });
        let reason = format!(
            "readiness-admission: {what} PosixPath('{}') is unreadable: No such file or directory\n",
            path.display()
        );
        assert_eq!(line, reason);
    }
}

#[test]
fn a_missing_option_is_the_readers_refusal_and_help_exits_0() {
    let written = record("HELD", SEAL);
    let top = Top::new(&written, 0);
    let stated = top.stated("stated.json", &written);
    let evidence = top.path("evidence");
    let mut args = vec![
        "--evidence".as_ref(),
        evidence.as_os_str(),
        "--record".as_ref(),
        stated.as_os_str(),
    ];
    let missing = top.ran("missing", &args);
    assert_eq!((missing.code, missing.out.as_str()), (Some(2), ""));
    let usage = "usage: readiness-admission [-h] --evidence EVIDENCE --record RECORD --seal SEAL\n";
    assert!(missing.err.starts_with(usage), "{}", missing.err);
    assert!(missing.err.contains("--seal"), "{}", missing.err);
    assert_eq!(top.log(), None);
    args.extend([OsStr::new("--seal"), OsStr::new(SEAL)]);
    let control = top.ran("sealed", &args);
    assert_eq!((control.code, control.err.as_str()), (Some(0), ""));
    assert!(top.log().is_some(), "the stand-in starts on the control");
    let help = top.ran("help", &["-h".as_ref()]);
    assert_eq!((help.code, help.err.as_str()), (Some(0), ""));
    assert!(help.out.starts_with(usage), "{}", help.out);
}
