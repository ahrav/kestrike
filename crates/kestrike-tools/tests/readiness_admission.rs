#![cfg(target_os = "linux")]
//! Each case starts the tools binary as `readiness-admission` over a planted top: copies of
//! `CATALOG` and `PROFILES` at their tracked paths and a stand-in at `scripts/tool.sh`, which `bash`
//! reads in the place of the launcher. The stand-in appends its argument count and its arguments,
//! each ended by a NUL byte, to `$0.log`, writes `READINESS_ADMISSION_CASE` to `$0.case`, copies its
//! own command line to `$0.cmdline`, the catalog to `$0.catalog` and the profiles to `$0.profiles`,
//! prints the image digest, writes the record at the path of `--record=` and exits with the case's
//! code.

use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, File};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::process::CommandExt;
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
/// `REAP` limits the wait for a run whose process group got SIGKILL.
const REAP: Duration = Duration::from_secs(10);
/// `LIMIT` is the soft file size limit of a run under `prlimit`, in bytes.
const LIMIT: usize = 4096;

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

/// `Kind` names where one standard stream of a run goes: a new file, `/dev/full`, `/dev/null`
/// opened for reading alone, or a new file of `LIMIT` bytes opened to append.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    File,
    Full,
    ReadOnly,
    AtLimit,
}

#[derive(Clone, Copy)]
struct Sink {
    out: Kind,
    err: Kind,
}

const FILES: Sink = Sink {
    out: Kind::File,
    err: Kind::File,
};

fn flag(option: &str, path: &Path) -> OsString {
    let mut word = OsString::from(option);
    word.push(path);
    word
}

impl Top {
    fn new(written: &str, code: i32) -> Self {
        Self::planted(written, code, "")
    }

    /// `planted` creates `evidence/`, copies `CATALOG` and `PROFILES`, and writes a stand-in that
    /// prints `said` on standard error, writes `written` as the rerun's record and exits with `code`.
    fn planted(written: &str, code: i32, said: &str) -> Self {
        let root = scratch_root()
            .canonicalize()
            .expect("the scratch root resolves");
        let top = Self(make_temp_dir("readiness-admission-", &root).expect("the scratch is made"));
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
            "printf '%s\\0' \"$#\" \"$@\" >> \"$0.log\"\n\
             printf '%s' \"$READINESS_ADMISSION_CASE\" > \"$0.case\"\n\
             cp /proc/$$/cmdline \"$0.cmdline\"\n\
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
        self.admit_with(run, &[], &self.path("evidence"), record, seal, FILES)
    }

    fn admit_with(
        &self,
        run: &str,
        under: &[&str],
        evidence: &Path,
        record: &Path,
        seal: &str,
        sink: Sink,
    ) -> Ran {
        let args = [
            "--evidence".as_ref(),
            evidence.as_os_str(),
            "--record".as_ref(),
            record.as_os_str(),
            "--seal".as_ref(),
            seal.as_ref(),
        ];
        self.started(run, under, &args, sink)
    }

    fn ran(&self, run: &str, args: &[&OsStr], sink: Sink) -> Ran {
        self.started(run, &[], args, sink)
    }

    fn started(&self, run: &str, under: &[&str], args: &[&OsStr], sink: Sink) -> Ran {
        let (out, err) = (
            self.path(&format!("{run}.out")),
            self.path(&format!("{run}.err")),
        );
        let stream = |path: &Path, kind: Kind| {
            let file = match kind {
                Kind::File => File::create_new(path),
                Kind::Full => File::options().write(true).open("/dev/full"),
                Kind::ReadOnly => File::open("/dev/null"),
                Kind::AtLimit => {
                    use std::io::Write;
                    let opened = File::options().append(true).create_new(true).open(path);
                    opened.and_then(|mut file| file.write_all(&[b'x'; LIMIT]).map(|()| file))
                }
            };
            file.expect("an output file opens")
        };
        let mut command = match under {
            [] => Command::new(BINARY),
            [program, words @ ..] => {
                let mut command = Command::new(program);
                command.args(words).arg(BINARY);
                command
            }
        };
        let mut child = command
            .arg(&self.0)
            .arg("readiness-admission")
            .args(args)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("READINESS_ADMISSION_CASE", run)
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(stream(&out, sink.out))
            .stderr(stream(&err, sink.err))
            .spawn()
            .expect("the tool starts");
        let deadline = Instant::now() + WITHIN;
        let status = loop {
            if let Some(status) = child.try_wait().expect("the tool is waited on") {
                break status;
            }
            if Instant::now() >= deadline {
                let killed = Command::new("/usr/bin/kill")
                    .args(["-KILL", "--", &format!("-{}", child.id())])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
                if !killed.is_ok_and(|status| status.success()) {
                    let _ = child.kill();
                }
                let reaped = Instant::now() + REAP;
                while matches!(child.try_wait(), Ok(None)) && Instant::now() < reaped {
                    std::thread::sleep(Duration::from_millis(10));
                }
                panic!("the tool ends within {WITHIN:?}");
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        let text = |path: &Path, kind: Kind| {
            let bytes = match kind {
                Kind::File => read(path),
                Kind::AtLimit => read(path).split_off(LIMIT),
                Kind::Full | Kind::ReadOnly => Vec::new(),
            };
            String::from_utf8(bytes).expect("UTF-8")
        };
        Ran {
            code: status.code(),
            out: text(&out, sink.out),
            err: text(&err, sink.err),
        }
    }

    /// `log` returns the words of each start of the stand-in in order, and `None` where the log is
    /// absent.
    fn log(&self) -> Option<Vec<Vec<OsString>>> {
        let path = self.path("scripts/tool.sh.log");
        fs::symlink_metadata(&path).ok()?;
        let bytes = read(&path);
        let ended = bytes
            .strip_suffix(b"\0")
            .expect("each word ends in a NUL byte");
        let mut words = ended.split(|&byte| byte == 0);
        let mut starts = Vec::new();
        while let Some(count) = words.next() {
            let count: usize = std::str::from_utf8(count)
                .ok()
                .and_then(|count| count.parse().ok())
                .expect("a start's word count");
            let start: Vec<OsString> = words
                .by_ref()
                .take(count)
                .map(|word| OsString::from_vec(word.to_vec()))
                .collect();
            assert_eq!(start.len(), count, "a start's words");
            starts.push(start);
        }
        Some(starts)
    }
}

/// The tool prints `{refused, doubt, image}` in the `json.dumps` layout. The stand-in's arguments
/// are `--fresh-build`, `<scratch>/build` (where `<scratch>` is a `readiness-rerun-*` directory
/// under `<top>/target`), `gameday-judge`, `--evidence=<top>/evidence`,
/// `--record=<scratch>/record.json`, `--catalog=<scratch>/catalog.json`,
/// `--profiles=<scratch>/profiles.json` and `--identity`. The stand-in's catalog and profiles parse
/// to the same values as `CATALOG` and `PROFILES`, and `<top>/target` is empty after the run. The
/// stand-in starts once, as `bash <top>/scripts/tool.sh`, and reads the tool's
/// `READINESS_ADMISSION_CASE`.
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
    let [start] = log.as_slice() else {
        panic!("the stand-in's starts: {log:?}");
    };
    let [
        fresh,
        build,
        tool,
        evidence,
        record,
        catalog,
        profiles,
        identity,
    ] = start.as_slice()
    else {
        panic!("the stand-in's words: {start:?}");
    };
    let fixed = [fresh, tool, identity].map(OsString::as_os_str);
    let words = ["--fresh-build", "gameday-judge", "--identity"].map(OsStr::new);
    assert_eq!(fixed, words);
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
    let given = flag("--evidence=", &top.path("evidence"));
    assert_eq!(evidence, &given);
    for (word, option, file) in [
        (record, "--record=", "record.json"),
        (catalog, "--catalog=", "catalog.json"),
        (profiles, "--profiles=", "profiles.json"),
    ] {
        assert_eq!(word, &flag(option, &scratch.join(file)));
    }
    assert_eq!(read(&top.path("scripts/tool.sh.case")), b"held");
    let cmdline = read(&top.path("scripts/tool.sh.cmdline"));
    let shell: Vec<&[u8]> = cmdline.split(|&byte| byte == 0).take(2).collect();
    let launcher = top.path("scripts/tool.sh");
    assert_eq!(shell, [b"bash".as_slice(), launcher.as_os_str().as_bytes()]);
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
    let absent = |path: &Path| {
        format!(
            "the evidence directory {} is absent, so no rerun of the game-day judge confirms the \
             record",
            repr(path)
        )
    };
    assert_eq!(ran.out, printed(None, Some(&absent(&evidence)), None));
    assert_eq!(top.log(), None);
    let odd = top.0.join(OsStr::from_bytes(b"evidence-\xff"));
    let doubted = top.admit_with("odd-absent", &[], &odd, &stated, SEAL, FILES);
    let doubt = absent(&odd);
    assert!(doubt.contains("evidence-\\udcff'"), "{doubt}");
    assert_eq!((doubted.code, doubted.err.as_str()), (Some(0), ""));
    assert_eq!(doubted.out, printed(None, Some(&doubt), None));
    assert_eq!(top.log(), None);
    folder(&evidence);
    let ignored = ["/usr/bin/env", "--ignore-signal=CHLD"];
    let ignoring = top.admit_with("ignored", &ignored, &evidence, &stated, SEAL, FILES);
    assert_eq!((ignoring.code, ignoring.err.as_str()), (Some(0), ""));
    let sentence = "SIGCHLD is ignored, so the game-day judge's exit status cannot be read and no \
                    rerun confirms the record";
    assert_eq!(ignoring.out, printed(None, Some(sentence), None));
    assert_eq!(top.log(), None);
    assert!(fs::symlink_metadata(top.path("target")).is_err());
    let default = ["/usr/bin/env", "--default-signal=CHLD"];
    let control = top.admit_with("present", &default, &evidence, &stated, SEAL, FILES);
    assert_eq!((control.code, control.err.as_str()), (Some(0), ""));
    assert_eq!(control.out, printed(None, None, Some(IMAGE)));
    folder(&odd);
    let reran = top.admit_with("odd-present", &[], &odd, &stated, SEAL, FILES);
    assert_eq!((reran.code, reran.err.as_str()), (Some(0), ""));
    assert_eq!(reran.out, printed(None, None, Some(IMAGE)));
    let log = top.log().expect("the stand-in ran");
    let given: Vec<_> = log.iter().map(|start| start.get(3)).collect();
    let words = [flag("--evidence=", &evidence), flag("--evidence=", &odd)];
    assert_eq!(given, [Some(&words[0]), Some(&words[1])]);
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

const REFUSED: [Refused; 14] = [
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
        plant: |top| {
            removed(top, &[CATALOG, PROFILES]);
            put(&top.path(CATALOG), br#"{"entries": [], "entries": []}"#);
            top.path("stated.json")
        },
        restore: |top| {
            removed(top, &[CATALOG]);
            restored(top, &[CATALOG, PROFILES]);
        },
        line: |_| "readiness-admission: the game-day catalog repeats an object key\n".into(),
        reran: false,
    },
    Refused {
        plant: |top| {
            removed(top, &[PROFILES]);
            put(&top.path(PROFILES), br#"{"profiles": [], "profiles": []}"#);
            top.path("absent.json")
        },
        restore: |top| {
            removed(top, &[PROFILES]);
            restored(top, &[PROFILES]);
        },
        line: |_| {
            "readiness-admission: the fault-injection profiles repeats an object key\n".into()
        },
        reran: false,
    },
    Refused {
        plant: |top| top.path("evidence"),
        restore: |_| {},
        line: |top| {
            let path = repr(&top.path("evidence"));
            format!("readiness-admission: the stated record {path} is unreadable: Is a directory\n")
        },
        reran: false,
    },
    Refused {
        plant: |top| {
            removed(top, &[CATALOG]);
            folder(&top.path(CATALOG));
            top.path("stated.json")
        },
        restore: |top| {
            fs::remove_dir(top.path(CATALOG)).expect("the directory is removed");
            restored(top, &[CATALOG]);
        },
        line: |top| {
            let path = repr(&top.path(CATALOG));
            format!(
                "readiness-admission: the game-day catalog PosixPath({path}) is not a regular file\n"
            )
        },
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
    let evidence = top.path("evidence");
    let sunk = |out, err| Sink { out, err };
    let out_to =
        |run, kind| top.admit_with(run, &[], &evidence, &stated, SEAL, sunk(kind, Kind::File));
    let out = out_to("full-out", Kind::Full);
    let line = "readiness-admission: standard output: No space left on device (os error 28)\n";
    assert_eq!((out.code, out.err.as_str()), (Some(120), line));
    let read_only = out_to("read-only-out", Kind::ReadOnly);
    let line = "readiness-admission: standard output: Bad file descriptor (os error 9)\n";
    assert_eq!((read_only.code, read_only.err.as_str()), (Some(120), line));
    let fsize = format!("--fsize={LIMIT}:");
    let gone = top.path("gone");
    let at_limit = sunk(Kind::AtLimit, Kind::File);
    let under = [
        "/usr/bin/env",
        "--default-signal=XFSZ",
        "/usr/bin/prlimit",
        fsize.as_str(),
    ];
    let limited = top.admit_with("limited-out", &under, &gone, &stated, SEAL, at_limit);
    let line = "readiness-admission: standard output: File too large (os error 27)\n";
    assert_eq!((limited.code, limited.err.as_str()), (Some(120), line));
    assert_eq!(limited.out, "");
    let missing = top.path("missing.json");
    let err_at_limit = sunk(Kind::File, Kind::AtLimit);
    let limited = top.admit_with("limited-err", &under, &gone, &missing, SEAL, err_at_limit);
    assert_eq!((limited.code, limited.out.as_str()), (Some(120), ""));
    assert_eq!(limited.err, "");
    let absent = top.path("absent.json");
    for (run, kind) in [("full-err", Kind::Full), ("read-only-err", Kind::ReadOnly)] {
        let err = top.admit_with(run, &[], &evidence, &absent, SEAL, sunk(Kind::File, kind));
        assert_eq!((err.code, err.out.as_str()), (Some(120), ""), "{run}");
    }
    let control = top.admit("control", &absent, SEAL);
    assert_eq!(control.code, Some(1), "{}", control.err);
    let help = top.ran(
        "full-help",
        &[OsStr::new("-h")],
        sunk(Kind::Full, Kind::File),
    );
    assert_eq!(help.code, Some(120), "{}", help.err);
    let usage = top.ran(
        "full-usage",
        &[OsStr::new("--seal"), OsStr::new(SEAL)],
        sunk(Kind::File, Kind::Full),
    );
    assert_eq!((usage.code, usage.out.as_str()), (Some(120), ""));
}

#[test]
fn a_missing_option_is_the_readers_refusal_and_help_exits_0() {
    let written = record("HELD", SEAL);
    let top = Top::new(&written, 0);
    let stated = top.stated("stated.json", &written);
    let evidence = top.path("evidence");
    let usage = "usage: readiness-admission [-h] --evidence EVIDENCE --record RECORD --seal SEAL\n";
    let text = format!(
        "{usage}\n\
         Admit one stated GD-2 run record on its pinned seal and the game-day judge's rerun.\n\
         \n\
         optional arguments:\n\
         \x20 -h, --help           show this help message and exit\n\
         \x20 --evidence EVIDENCE  the evidence directory the game-day judge reruns over\n\
         \x20 --record RECORD      the stated run record\n\
         \x20 --seal SEAL          the seal_sha256 the record is held to\n"
    );
    let help = top.ran("help", &[OsStr::new("-h")], FILES);
    assert_eq!((help.code, help.err.as_str()), (Some(0), ""));
    assert_eq!(help.out, text);
    assert_eq!(top.log(), None);
    let options = [
        ("--evidence", evidence.as_os_str()),
        ("--record", stated.as_os_str()),
        ("--seal", OsStr::new(SEAL)),
    ];
    let words = |left: Option<usize>| -> Vec<&OsStr> {
        let given = options.iter().enumerate();
        let given = given.filter(|(at, _)| Some(*at) != left);
        given
            .flat_map(|(_, (name, value))| [OsStr::new(name), value])
            .collect()
    };
    for (at, (omitted, _)) in options.iter().enumerate() {
        let missing = top.ran(&format!("missing-{at}"), &words(Some(at)), FILES);
        let refusal = format!(
            "{usage}readiness-admission: error: the following arguments are required: {omitted}\n"
        );
        assert_eq!(
            (missing.code, missing.out.as_str()),
            (Some(2), ""),
            "{omitted}"
        );
        assert_eq!(missing.err, refusal);
        assert_eq!(top.log(), None, "{omitted}");
    }
    let control = top.ran("sealed", &words(None), FILES);
    assert_eq!((control.code, control.err.as_str()), (Some(0), ""));
    assert!(top.log().is_some(), "the stand-in starts on the control");
}

/// `HOLDING` writes `$0.started`, then sleeps for 0.05 seconds up to 1,200 times while `$0.go` is
/// absent, writes `$0.ended`, and exits with status 3, leaving the record path unchanged.
const HOLDING: &str = ": > \"$0.started\"\n\
                       i=0\n\
                       while [ ! -e \"$0.go\" ] && [ \"$i\" -lt 1200 ]; do sleep 0.05; i=$((i + 1)); done\n\
                       : > \"$0.ended\"\n\
                       exit 3\n";

/// `interrupted` starts the tool over `top` with [`HOLDING`] as its launcher, sends `signal` to the
/// tool's process once `$0.started` stands, writes `$0.go`, waits for `$0.ended`, and returns the
/// signal that ended the tool, its standard output and standard error and the names under
/// `<top>/target` that start with `readiness-rerun-`. At a deadline the tool's process group takes
/// SIGKILL while the tool remains unreaped, and `interrupted` calls `child.wait()` before panicking.
fn interrupted(top: &Top, signal: i32) -> (Option<i32>, Vec<u8>, Vec<u8>, Vec<OsString>) {
    use std::os::unix::process::ExitStatusExt;

    let launcher = top.path("scripts/tool.sh");
    fs::remove_file(&launcher).expect("the planted stand-in is removed");
    put(&launcher, HOLDING.as_bytes());
    let stated = top.stated("stated.json", &record("HELD", SEAL));
    let out = top.path("interrupted.out");
    let err = top.path("interrupted.err");
    let mut child = Command::new(BINARY)
        .arg(&top.0)
        .arg("readiness-admission")
        .arg("--evidence")
        .arg(top.path("evidence"))
        .arg("--record")
        .arg(&stated)
        .args(["--seal", SEAL])
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(File::create_new(&out).expect("the output file opens"))
        .stderr(File::create_new(&err).expect("the error file opens"))
        .spawn()
        .expect("the tool starts");
    let pid = libc::pid_t::try_from(child.id()).expect("a process id");
    let stopped = |child: &mut std::process::Child, what: &str| -> ! {
        // SAFETY: `kill` takes the negated id of the group `child` leads, which `try_wait` has not
        // yet reaped.
        unsafe { libc::kill(-pid, libc::SIGKILL) };
        let _ = child.wait();
        panic!("{what} within {WITHIN:?}");
    };
    let started = top.path("scripts/tool.sh.started");
    let deadline = Instant::now() + WITHIN;
    while fs::symlink_metadata(&started).is_err() {
        if Instant::now() >= deadline {
            stopped(&mut child, "the stand-in starts");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    // SAFETY: `kill` takes the id of `child`, which `try_wait` has not yet reaped, and a signal number.
    assert_eq!(unsafe { libc::kill(pid, signal) }, 0, "the signal is sent");
    put(&top.path("scripts/tool.sh.go"), b"");
    let status = loop {
        if let Some(status) = child.try_wait().expect("the tool is waited on") {
            break status;
        }
        if Instant::now() >= deadline {
            stopped(&mut child, "the tool ends");
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let left = fs::read_dir(top.path("target"))
        .expect("the rerun's target is listed")
        .map(|entry| entry.expect("an entry of the target").file_name())
        .filter(|name| name.as_bytes().starts_with(b"readiness-rerun-"))
        .collect();
    let ended = top.path("scripts/tool.sh.ended");
    while fs::symlink_metadata(&ended).is_err() {
        assert!(
            Instant::now() < deadline,
            "the stand-in ends within {WITHIN:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    (status.signal(), read(&out), read(&err), left)
}

/// A SIGTERM sent to the tool while the stand-in launcher runs terminates it after it reports the
/// rerun's interruption on standard error. Standard output stays empty, and the tool removes its
/// `readiness-rerun-` directory from `<top>/target`. The control sends SIGKILL, which ends the tool
/// during the wait, so the control's `readiness-rerun-` directory remains.
#[test]
fn a_signal_during_the_rerun_ends_the_tool_behind_the_removal_of_its_scratch_directory() {
    let written = record("HELD", SEAL);
    let top = Top::new(&written, 0);
    let (signal, out, err, left) = interrupted(&top, libc::SIGTERM);
    assert_eq!(signal, Some(libc::SIGTERM));
    assert_eq!(out, b"");
    let err = String::from_utf8(err).expect("UTF-8");
    assert!(
        err.starts_with("readiness-admission: ")
            && err.ends_with("the rerun of the game-day judge was interrupted by signal 15\n")
            && err.lines().count() == 1,
        "{err}"
    );
    assert_eq!(left, Vec::<OsString>::new());
    let control = Top::new(&written, 0);
    let (signal, out, _, left) = interrupted(&control, libc::SIGKILL);
    assert_eq!(signal, Some(libc::SIGKILL));
    assert_eq!(out, b"");
    assert_eq!(left.len(), 1, "the scratch directory stays: {left:?}");
}
