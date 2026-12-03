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
use kestrike_tools::json::{Object, Text, Value, line, parse_unique};
use kestrike_tools::temp_dir::make_temp_dir;

use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const IMAGE: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const SEAL: &str = "5ea15ea15ea15ea15ea15ea15ea15ea15ea15ea15ea15ea15ea15ea15ea15ea1";
const OTHER: &str = "07e507e507e507e507e507e507e507e507e507e507e507e507e507e507e507e5";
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

/// `printed` is the tool's line for a refusal `(grade, reason)`, a doubt and an image, each null
/// where absent, written by `json::line`.
fn printed(refused: Option<(&str, &str)>, doubt: Option<&str>, image: Option<&str>) -> String {
    let text = |words: Option<&str>| words.map_or(Value::Null, |words| Value::String(words.into()));
    let refused = refused.map_or(Value::Null, |(grade, reason)| {
        let mut members = Object::new();
        members.insert("grade", text(Some(grade)));
        members.insert("reason", text(Some(reason)));
        members.insert("identity", Value::Null);
        Value::Object(members)
    });
    let mut members = Object::new();
    members.insert("refused", refused);
    members.insert("doubt", text(doubt));
    members.insert("image", text(image));
    line(&Value::Object(members)) + "\n"
}

fn repr(path: &Path) -> String {
    Text::from_os(path.as_os_str()).repr()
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

/// `Ran` holds the tool's exit code, `None` where a signal ended it, and its two output streams.
struct Ran {
    code: Option<i32>,
    out: String,
    err: String,
}

/// `Full` names the stream of a run that goes to `/dev/full`.
#[derive(Clone, Copy, PartialEq)]
enum Full {
    Neither,
    Out,
    Err,
}

impl Top {
    fn new(written: &str, code: i32) -> Self {
        Self::planted(written, code, "")
    }

    /// `planted` creates `evidence/`, copies `CATALOG` and `PROFILES`, and writes a stand-in that
    /// prints `said` on standard error, writes `written` as the rerun's record and exits with `code`.
    fn planted(written: &str, code: i32, said: &str) -> Self {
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
             printf '%s' '{said}' >&2\n\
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
        self.admit_into(run, record, seal, Full::Neither)
    }

    fn admit_into(&self, run: &str, record: &Path, seal: &str, full: Full) -> Ran {
        let evidence = self.path("evidence");
        let args = [
            "--evidence".as_ref(),
            evidence.as_os_str(),
            "--record".as_ref(),
            record.as_os_str(),
            "--seal".as_ref(),
            seal.as_ref(),
        ];
        self.ran(run, &args, full)
    }

    fn ran(&self, run: &str, args: &[&OsStr], full: Full) -> Ran {
        let (out, err) = (
            self.path(&format!("{run}.out")),
            self.path(&format!("{run}.err")),
        );
        let stream = |path: &Path, to_full: bool| {
            let file = if to_full {
                File::options().write(true).open("/dev/full")
            } else {
                File::create_new(path)
            };
            file.expect("an output file opens")
        };
        let mut child = Command::new(BINARY)
            .arg(&self.0)
            .arg("readiness-admission")
            .args(args)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .stdin(Stdio::null())
            .stdout(stream(&out, full == Full::Out))
            .stderr(stream(&err, full == Full::Err))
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
        let text = |path: &Path, to_full: bool| {
            if to_full {
                String::new()
            } else {
                String::from_utf8(read(path)).expect("UTF-8")
            }
        };
        Ran {
            code: status.code(),
            out: text(&out, full == Full::Out),
            err: text(&err, full == Full::Err),
        }
    }

    fn log(&self) -> Option<Vec<String>> {
        let path = self.path("scripts/tool.sh.log");
        fs::symlink_metadata(&path).ok()?;
        let text = String::from_utf8(read(&path)).expect("the log is UTF-8");
        Some(text.lines().map(str::to_owned).collect())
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
    let held = format!("{{\"refused\": null, \"doubt\": null, \"image\": \"{IMAGE}\"}}\n");
    assert_eq!(ran.out, held);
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
        "the evidence directory {} is absent, so no rerun of the game-day judge confirms the record",
        repr(&evidence)
    );
    assert_eq!(ran.out, printed(None, Some(&doubt), None));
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
fn a_judge_that_refuses_the_directory_gives_the_doubt_beside_its_image() {
    let said = "gameday-judge: the stand-in refuses the directory; no record written\n";
    let top = Top::planted(&record("HELD", SEAL), 2, said);
    let stated = top.stated("stated.json", &record("HELD", SEAL));
    let ran = top.admit("refusing", &stated, SEAL);
    assert_eq!((ran.code, ran.err.as_str()), (Some(0), ""));
    let doubt = format!(
        "the game-day judge refuses the evidence directory {}: the stand-in refuses the directory",
        repr(&top.path("evidence"))
    );
    assert_eq!(ran.out, printed(None, Some(&doubt), Some(IMAGE)));
}

#[test]
fn control_each_seal_other_than_the_pinned_one_is_refused_missing_by_both_seals() {
    let stated_other = format!(
        "the record's seal {OTHER} differs from the seal_sha256 {SEAL} its inputs entry pins: the \
         record is refused"
    );
    let evidence_other = format!(
        "the evidence's seal {SEAL} differs from the seal_sha256 {OTHER} its inputs entry pins: the \
         collection was sealed again after the pinned seal, and the record is refused"
    );
    for (stated, pinned, reason) in [(OTHER, SEAL, stated_other), (OTHER, OTHER, evidence_other)] {
        let top = Top::new(&record("HELD", SEAL), 0);
        let path = top.stated("stated.json", &record("HELD", stated));
        let ran = top.admit("other", &path, pinned);
        assert_eq!((ran.code, ran.err.as_str()), (Some(0), ""));
        assert_eq!(
            ran.out,
            printed(Some(("MISSING", &reason)), None, Some(IMAGE))
        );
        assert!(top.log().is_some(), "the stand-in ran");
    }
}

#[test]
fn control_a_stated_verdict_the_rerun_does_not_reproduce_is_refused_failed_by_both_readings() {
    let top = Top::new(&record("DISPROVEN", SEAL), 1);
    let stated = top.stated("stated.json", &record("HELD", SEAL));
    let ran = top.admit("disproven", &stated, SEAL);
    assert_eq!((ran.code, ran.err.as_str()), (Some(0), ""));
    let reason = "the record states COMPLETED HELD and the game-day judge's rerun over the evidence \
                  reads COMPLETED DISPROVEN: the record differs from the rerun's in ['verdict'] and \
                  is refused";
    assert_eq!(
        ran.out,
        printed(Some(("FAILED", reason)), None, Some(IMAGE))
    );
    assert!(top.log().is_some(), "the stand-in ran");
}

#[test]
fn a_seal_off_a_digests_form_is_compared_as_text() {
    let written = record("HELD", "seal");
    let top = Top::new(&written, 0);
    let stated = top.stated("stated.json", &written);
    let ran = top.admit("text", &stated, "seal");
    assert_eq!((ran.code, ran.err.as_str()), (Some(0), ""));
    assert_eq!(ran.out, printed(None, None, Some(IMAGE)));
}

fn removed(top: &Top, documents: &[&str]) {
    for document in documents {
        fs::remove_file(top.path(document)).expect("the document is removed");
    }
}

fn restored(top: &Top, documents: &[&str]) {
    for document in documents {
        put(&top.path(document), &read(&tree().join(document)));
    }
}

fn unreadable(top: &Top, what: &str, rel: &str) -> String {
    let path = repr(&top.path(rel));
    let named = if what == "the stated record" {
        path
    } else {
        format!("PosixPath({path})")
    };
    format!("readiness-admission: {what} {named} is unreadable: No such file or directory\n")
}

struct Refused {
    plant: fn(&Top) -> PathBuf,
    restore: fn(&Top),
    line: fn(&Top) -> String,
    reran: bool,
}

const REFUSED: [Refused; 10] = [
    Refused {
        plant: |top| top.path("absent.json"),
        restore: |_| {},
        line: |top| unreadable(top, "the stated record", "absent.json"),
        reran: false,
    },
    Refused {
        plant: |top| top.stated("broken.json", "{"),
        restore: |_| {},
        line: |_| {
            "readiness-admission: the stated record is not JSON: expected a key at byte 1\n".into()
        },
        reran: false,
    },
    Refused {
        plant: |top| {
            top.stated(
                "twice.json",
                &record("HELD", SEAL).replacen('{', r#"{"schema": 0, "#, 1),
            )
        },
        restore: |_| {},
        line: |_| "readiness-admission: the stated record repeats an object key\n".into(),
        reran: false,
    },
    Refused {
        plant: |top| {
            removed(top, &[CATALOG]);
            top.path("stated.json")
        },
        restore: |top| restored(top, &[CATALOG]),
        line: |top| unreadable(top, "the game-day catalog", CATALOG),
        reran: false,
    },
    Refused {
        plant: |top| {
            removed(top, &[PROFILES]);
            top.path("stated.json")
        },
        restore: |top| restored(top, &[PROFILES]),
        line: |top| unreadable(top, "the fault-injection profiles", PROFILES),
        reran: false,
    },
    Refused {
        plant: |top| {
            removed(top, &[CATALOG, PROFILES]);
            top.path("absent.json")
        },
        restore: |top| restored(top, &[CATALOG, PROFILES]),
        line: |top| unreadable(top, "the game-day catalog", CATALOG),
        reran: false,
    },
    Refused {
        plant: |top| {
            removed(top, &[PROFILES]);
            top.path("absent.json")
        },
        restore: |top| restored(top, &[PROFILES]),
        line: |top| unreadable(top, "the fault-injection profiles", PROFILES),
        reran: false,
    },
    Refused {
        plant: |top| {
            put(&top.path("target"), b"");
            top.path("stated.json")
        },
        restore: |top| fs::remove_file(top.path("target")).expect("the file is removed"),
        line: |top| {
            let target = repr(&top.path("target"));
            format!("readiness-admission: the directory {target} cannot be made: File exists\n")
        },
        reran: false,
    },
    Refused {
        plant: |top| {
            removed(top, &[CATALOG]);
            put(&top.path(CATALOG), br#"{"entries": [], "entries": []}"#);
            top.path("stated.json")
        },
        restore: |top| {
            removed(top, &[CATALOG]);
            restored(top, &[CATALOG]);
        },
        line: |_| "readiness-admission: the game-day catalog repeats an object key\n".into(),
        reran: false,
    },
    Refused {
        plant: |top| top.stated("list.json", "[]"),
        restore: |_| {},
        line: |_| "readiness-admission: the run record is no object\n".into(),
        reran: true,
    },
];

#[test]
fn each_refused_read_rerun_or_confirmation_exits_1_with_one_line_in_the_order_of_the_steps() {
    let written = record("HELD", SEAL);
    for (at, row) in REFUSED.iter().enumerate() {
        let top = Top::new(&written, 0);
        let stated = top.stated("stated.json", &written);
        let ran = top.admit("refused", &(row.plant)(&top), SEAL);
        assert_eq!(
            (ran.code, ran.out.as_str()),
            (Some(1), ""),
            "row {at}: {}",
            ran.err
        );
        assert_eq!(ran.err, (row.line)(&top), "row {at}");
        assert_eq!(top.log().is_some(), row.reran, "row {at}");
        (row.restore)(&top);
        let control = top.admit("control", &stated, SEAL);
        assert_eq!(
            (control.code, control.err.as_str()),
            (Some(0), ""),
            "row {at}"
        );
        assert_eq!(control.out, printed(None, None, Some(IMAGE)), "row {at}");
        assert!(
            top.log().is_some(),
            "row {at}: the stand-in starts on the control"
        );
    }
}

#[test]
fn a_failed_write_of_either_stream_exits_120() {
    let written = record("HELD", SEAL);
    let top = Top::new(&written, 0);
    let stated = top.stated("stated.json", &written);
    let out = top.admit_into("full-out", &stated, SEAL, Full::Out);
    let line = "readiness-admission: standard output: No space left on device (os error 28)\n";
    assert_eq!((out.code, out.err.as_str()), (Some(120), line));
    let absent = top.path("absent.json");
    let err = top.admit_into("full-err", &absent, SEAL, Full::Err);
    assert_eq!((err.code, err.out.as_str()), (Some(120), ""));
    let control = top.admit("control", &absent, SEAL);
    assert_eq!(control.code, Some(1), "{}", control.err);
    let help = top.ran("full-help", &[OsStr::new("-h")], Full::Out);
    assert_eq!(help.code, Some(120), "{}", help.err);
    let usage = top.ran(
        "full-usage",
        &[OsStr::new("--seal"), OsStr::new(SEAL)],
        Full::Err,
    );
    assert_eq!((usage.code, usage.out.as_str()), (Some(120), ""));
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
    let missing = top.ran("missing", &args, Full::Neither);
    let usage = "usage: readiness-admission [-h] --evidence EVIDENCE --record RECORD --seal SEAL\n";
    let refusal = format!(
        "{usage}readiness-admission: error: the following arguments are required: --seal\n"
    );
    assert_eq!((missing.code, missing.out.as_str()), (Some(2), ""));
    assert_eq!(missing.err, refusal);
    assert_eq!(top.log(), None);
    args.extend([OsStr::new("--seal"), OsStr::new(SEAL)]);
    let control = top.ran("sealed", &args, Full::Neither);
    assert_eq!((control.code, control.err.as_str()), (Some(0), ""));
    assert!(top.log().is_some(), "the stand-in starts on the control");
    let help = top.ran("help", &[OsStr::new("-h")], Full::Neither);
    assert_eq!((help.code, help.err.as_str()), (Some(0), ""));
    assert!(help.out.starts_with(usage), "{}", help.out);
}
