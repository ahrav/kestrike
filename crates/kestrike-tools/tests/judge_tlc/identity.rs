//! `identity` records the Java runtime, the JDK tree, the TLC jar and the committed models in
//! `identity.json` and `pins.txt`. Each case builds a JDK tree with a `#!/bin/sh` stand-in for `java`
//! and a stored zip for the jar in a scratch directory, and runs the tool on the checkout's top.

use std::fs::{self, DirBuilder, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use kestrike_tools::install_digest::install_digest;
use kestrike_tools::json::{self, Value};
use kestrike_tools::python::{self, hexdigest};
use kestrike_tools::tla_check::member;

use super::fixture::{Fixture, Ran, checkout, int, object, ran, text};
use crate::restart::executable;

const MANIFEST: &str = "META-INF/MANIFEST.MF";
/// The first line the healthy stand-in writes on standard error.
const REPORTED: &str = "openjdk version \"21.0.12\" 2026-07-15 LTS";
/// The argument guard ties [`REPORTED`] to a probe whose one argument is `-version`, so a probe with
/// other arguments records an empty version and the identity cases fail.
const HEALTHY_JAVA: &str = "[ \"$#\" -eq 1 ] && [ \"$1\" = -version ] || exit 64\n\
     printf '%s\\n' 'openjdk version \"21.0.12\" 2026-07-15 LTS' \
     'OpenJDK Runtime Environment Temurin-21.0.12+7' >&2";
const HEALTHY_MANIFEST: &str =
    "Manifest-Version: 1.0\nImplementation-Version: 2.19\nMain-Class: tlc2.TLC\n";

/// `crc32` is the CRC-32 of the zip format: the reflected polynomial 0xEDB88320, the register
/// started at all ones and inverted at the end.
fn crc32(bytes: &[u8]) -> u32 {
    let mut register = u32::MAX;
    for byte in bytes {
        register ^= u32::from(*byte);
        for _ in 0..8 {
            let low = register & 1;
            register >>= 1;
            if low == 1 {
                register ^= 0xEDB8_8320;
            }
        }
    }
    !register
}

/// `stored` is a zip archive of `members`, each stored with method 0: the local headers with their
/// data from offset 0, then the central directory, then the end record.
pub(crate) fn stored(members: &[(&str, &[u8])]) -> Vec<u8> {
    let mut archive = Vec::new();
    let mut central = Vec::new();
    for (name, data) in members {
        let offset = u32::try_from(archive.len()).expect("the archive fits 32-bit offsets");
        let size = u32::try_from(data.len()).expect("the member fits 32-bit sizes");
        let length = u16::try_from(name.len()).expect("the name fits 16 bits");
        let crc = crc32(data);
        archive.extend_from_slice(&0x0403_4b50_u32.to_le_bytes());
        for half in [20_u16, 0, 0, 0, 0] {
            archive.extend_from_slice(&half.to_le_bytes());
        }
        for word in [crc, size, size] {
            archive.extend_from_slice(&word.to_le_bytes());
        }
        archive.extend_from_slice(&length.to_le_bytes());
        archive.extend_from_slice(&0_u16.to_le_bytes());
        archive.extend_from_slice(name.as_bytes());
        archive.extend_from_slice(data);
        central.extend_from_slice(&0x0201_4b50_u32.to_le_bytes());
        for half in [20_u16, 20, 0, 0, 0, 0] {
            central.extend_from_slice(&half.to_le_bytes());
        }
        for word in [crc, size, size] {
            central.extend_from_slice(&word.to_le_bytes());
        }
        for half in [length, 0, 0, 0, 0] {
            central.extend_from_slice(&half.to_le_bytes());
        }
        for word in [0_u32, offset] {
            central.extend_from_slice(&word.to_le_bytes());
        }
        central.extend_from_slice(name.as_bytes());
    }
    let start = u32::try_from(archive.len()).expect("the directory's start fits 32 bits");
    let directory = u32::try_from(central.len()).expect("the directory fits 32 bits");
    let count = u16::try_from(members.len()).expect("the count fits 16 bits");
    archive.extend_from_slice(&central);
    archive.extend_from_slice(&0x0605_4b50_u32.to_le_bytes());
    for half in [0_u16, 0, count, count] {
        archive.extend_from_slice(&half.to_le_bytes());
    }
    for word in [directory, start] {
        archive.extend_from_slice(&word.to_le_bytes());
    }
    archive.extend_from_slice(&0_u16.to_le_bytes());
    archive
}

fn made(path: &Path) {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

/// `placed` sets `mode` after the write, so the file's mode is `mode` under any umask.
fn placed(path: &Path, bytes: &[u8], mode: u32) {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    file.write_all(bytes).expect("the file is written");
    drop(file);
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("the mode is set");
}

fn shown(path: &Path) -> &str {
    path.to_str().expect("the scratch path is UTF-8")
}

/// One row's inputs under `<root>/<label>`: the JDK tree `jdk/` with the stand-in `bin/java` and the
/// regular file `release`, and the jar `tla2tools.jar`.
struct Lane {
    dir: PathBuf,
    java: PathBuf,
    jar: PathBuf,
    /// The bytes of `bin/java` and of `release`, in that order.
    tree: [Vec<u8>; 2],
    archive: Vec<u8>,
}

impl Lane {
    /// `body` is the stand-in's script below its `#!/bin/sh` line, and `members` are the jar's.
    fn new(fixture: &Fixture, label: &str, body: &str, members: &[(&str, &[u8])]) -> Self {
        let dir = fixture.scratch(label);
        let bin = dir.join("jdk/bin");
        made(&bin);
        let script = format!("#!/bin/sh\n{body}\n");
        let java = bin.join("java");
        executable(&java, &script);
        let release = b"JAVA_VERSION=\"21.0.12\"\n".to_vec();
        placed(&dir.join("jdk/release"), &release, 0o644);
        let archive = stored(members);
        let jar = dir.join("tla2tools.jar");
        placed(&jar, &archive, 0o644);
        Self {
            dir,
            java,
            jar,
            tree: [script.into_bytes(), release],
            archive,
        }
    }

    fn evidence(&self) -> PathBuf {
        self.dir.join("evidence")
    }

    fn run(&self, fixture: &Fixture, java: &Path, jar: &Path, evidence: &Path) -> Ran {
        let words = ["identity", "--java", shown(java), "--jar", shown(jar)];
        let mut words: Vec<_> = words.into_iter().map(Into::into).collect();
        words.extend(["--evidence".into(), evidence.as_os_str().to_owned()]);
        ran(&mut fixture.command(&words))
    }

    fn ran(&self, fixture: &Fixture) -> Ran {
        self.run(fixture, &self.java, &self.jar, &self.evidence())
    }

    /// `tree_sha` is the digest of the manifest of `jdk/`: `bin/java` has a bit of 0o111 set and
    /// `release` has none, and `bin/java` sorts first.
    fn tree_sha(&self) -> String {
        let manifest = format!(
            "x {} bin/java\n- {} release\n",
            hexdigest(&self.tree[0]),
            hexdigest(&self.tree[1])
        );
        hexdigest(manifest.as_bytes())
    }
}

/// `expected` is the text of `identity.json` and of `pins.txt` for `lane` run with `java` named on the
/// command line, `reported` the first line the stand-in writes and `version` the manifest's.
fn expected(lane: &Lane, java: &Path, reported: &str, version: Option<&str>) -> [String; 2] {
    let tree = lane.tree_sha();
    let jar_sha = hexdigest(&lane.archive);
    let models = checkout().models.clone();
    let install = object(vec![("sha256", text(&tree)), ("files", int(2))]);
    let record = object(vec![
        (
            "java",
            object(vec![
                ("path", text(shown(java))),
                ("version", text(reported)),
                ("install", install),
            ]),
        ),
        (
            "jar",
            object(vec![
                ("path", text(shown(&lane.jar))),
                ("sha256", text(&jar_sha)),
                ("version", version.map_or(Value::Null, text)),
            ]),
        ),
        ("models", models.clone()),
    ]);
    let document = json::indented_by(&record, 2).expect("the record holds no float") + "\n";
    let mut lines = vec![
        format!("- {reported} at {}; install sha256 {tree}", shown(java)),
        format!(
            "- tla2tools.jar {}; sha256 {jar_sha}",
            version.unwrap_or("None")
        ),
    ];
    let Value::Object(models) = &models else {
        panic!("the models are an object");
    };
    for (name, digest) in models.iter() {
        let path = if *name == "tla_check" {
            "crates/kestrike-tools/src/tla_check".to_owned()
        } else {
            format!("tla/{name}")
        };
        lines.push(format!("- {path} sha256 {}", python::str_of(digest)));
    }
    [document, lines.join("\n") + "\n"]
}

fn held(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn assert_written(ran: &Ran, evidence: &Path, expected: &[String; 2]) {
    let streams = (ran.code, ran.out(), ran.err());
    assert_eq!(streams, (Some(0), String::new(), String::new()), "{ran}");
    let identity = held(&evidence.join("identity.json"));
    let pins = held(&evidence.join("pins.txt"));
    assert_eq!(identity, expected[0]);
    assert_eq!(pins, expected[1]);
    let written = json::parse(&identity).expect("the identity is JSON");
    let runner = kestrike_tools::judges::digest("tla_check").expect("the runner is enrolled");
    assert_eq!(
        super::fixture::member(super::fixture::member(&written, "models"), "tla_check"),
        &text(runner)
    );
    let pin = format!("- crates/kestrike-tools/src/tla_check sha256 {runner}");
    assert!(pins.lines().any(|line| line == pin));
}

fn assert_refused(ran: &Ran, line: &str) {
    let streams = (ran.code, ran.out(), ran.err());
    let refusal = format!("judge-tlc: {line}\n");
    assert_eq!(streams, (Some(2), String::new(), refusal), "{ran}");
}

fn assert_absent(path: &Path) {
    let found = fs::symlink_metadata(path);
    assert!(found.is_err(), "{} is absent: {found:?}", path.display());
}

fn healthy(fixture: &Fixture, label: &str) -> Lane {
    let manifest = [(MANIFEST, HEALTHY_MANIFEST.as_bytes())];
    Lane::new(fixture, label, HEALTHY_JAVA, &manifest)
}

/// The record names `java` as the command line gives it and digests the tree two levels above its
/// resolved target; it names the jar by its resolved path.
#[test]
fn identity_records_the_named_java_the_tree_above_its_target_and_the_resolved_jar() {
    let fixture = Fixture::new();
    let lane = healthy(&fixture, "healthy");
    let read = member(&lane.archive, MANIFEST).ok();
    assert_eq!(read.as_deref(), Some(HEALTHY_MANIFEST.as_bytes()));
    let digest = install_digest(&lane.dir.join("jdk")).expect("the tree digests");
    assert_eq!((digest.sha256(), digest.files()), (&*lane.tree_sha(), 2));
    let named = lane.dir.join("named/bin");
    made(&named);
    let java = named.join("java");
    symlink(&lane.java, &java).expect("the link to java is made");
    let jar = lane.dir.join("linked.jar");
    symlink(&lane.jar, &jar).expect("the link to the jar is made");
    let ran = lane.run(&fixture, &java, &jar, &lane.evidence());
    let wanted = expected(&lane, &java, REPORTED, Some("2.19"));
    assert_written(&ran, &lane.evidence(), &wanted);
}

/// `jar.version` is the value of the manifest's first line that opens with `Implementation-Version: `,
/// without the blanks and the carriage return behind it, or null, which `pins.txt` writes as `None`.
#[test]
fn identity_reads_the_first_implementation_version_line_of_the_manifest() {
    let fixture = Fixture::new();
    let rows: [(&str, &str, Option<&str>); 5] = [
        ("lf", HEALTHY_MANIFEST, Some("2.19")),
        (
            "no-version",
            "Manifest-Version: 1.0\nMain-Class: tlc2.TLC\n",
            None,
        ),
        (
            "crlf",
            "Manifest-Version: 1.0\r\nImplementation-Version: 2.19\r\n",
            Some("2.19"),
        ),
        (
            "two-lines",
            "Implementation-Version: 2.18 \t\nImplementation-Version: 2.19\n",
            Some("2.18"),
        ),
        ("inside-a-line", "X-Implementation-Version: 9\n", None),
    ];
    for (label, manifest, version) in rows {
        eprintln!("row: {label}");
        let members = [(MANIFEST, manifest.as_bytes())];
        let lane = Lane::new(&fixture, label, HEALTHY_JAVA, &members);
        let wanted = expected(&lane, &lane.java, REPORTED, version);
        assert_written(&lane.ran(&fixture), &lane.evidence(), &wanted);
    }
}

/// `java.version` is the first line of Java's standard error, or of its standard output where
/// standard error is empty, or the empty text; Java's exit status leaves the record as it is.
#[test]
fn identity_records_the_first_line_java_writes_whatever_its_exit() {
    let fixture = Fixture::new();
    let rows: [(&str, &str, &str); 6] = [
        ("stderr", HEALTHY_JAVA, REPORTED),
        (
            "stdout",
            "printf '%s\\n' 'openjdk 21' 'second'",
            "openjdk 21",
        ),
        ("both", "printf 'out\\n'; printf 'err\\n' >&2", "err"),
        ("blank-stderr", "printf '\\n' >&2; printf 'out\\n'", ""),
        ("nothing", ":", ""),
        ("exit-7", "printf 'openjdk 21\\n' >&2; exit 7", "openjdk 21"),
    ];
    for (label, body, reported) in rows {
        eprintln!("row: {label}");
        let members = [(MANIFEST, HEALTHY_MANIFEST.as_bytes())];
        let lane = Lane::new(&fixture, label, body, &members);
        let wanted = expected(&lane, &lane.java, reported, Some("2.19"));
        assert_written(&lane.ran(&fixture), &lane.evidence(), &wanted);
    }
}

/// A missing Java, a missing jar, a jar that is no zip and a jar without a manifest end the run with
/// exit 2 ahead of the first write into the evidence directory.
#[test]
fn identity_refuses_a_missing_java_a_missing_jar_and_a_jar_without_a_manifest() {
    let fixture = Fixture::new();
    let lane = healthy(&fixture, "inputs");
    let other = [("tlc2/TLC.class", &b"\xca\xfe\xba\xbe"[..])];
    let bare = Lane::new(&fixture, "bare", HEALTHY_JAVA, &other);
    let java = lane.dir.join("jdk/bin/absent");
    let jar = lane.dir.join("absent.jar");
    let unzipped = lane.dir.join("unzipped.jar");
    placed(&unzipped, b"not a zip\n", 0o644);
    let evidence = lane.evidence();
    let missing = |path: &Path| format!("[Errno 2] No such file or directory: '{}'", shown(path));
    let no_member = "\"There is no item named 'META-INF/MANIFEST.MF' in the archive\"";
    let rows = [
        (
            "java",
            lane.run(&fixture, &java, &lane.jar, &evidence),
            missing(&java),
        ),
        (
            "jar",
            lane.run(&fixture, &lane.java, &jar, &evidence),
            missing(&jar),
        ),
        (
            "zip",
            lane.run(&fixture, &lane.java, &unzipped, &evidence),
            "File is not a zip file".to_owned(),
        ),
        ("manifest", bare.ran(&fixture), no_member.to_owned()),
    ];
    for (label, ran, line) in rows {
        eprintln!("row: {label}");
        assert_refused(&ran, &line);
    }
    for evidence in [lane.evidence(), bare.evidence()] {
        assert_absent(&evidence);
    }
}

/// `identity` refuses a symbolic link at `identity.json` or `pins.txt` with exit 2 and leaves the
/// link's target unchanged. The control run writes both files in a separate evidence directory.
#[test]
fn identity_refuses_a_link_planted_at_an_output_and_leaves_its_target() {
    let fixture = Fixture::new();
    let lane = healthy(&fixture, "links");
    let wanted = expected(&lane, &lane.java, REPORTED, Some("2.19"));
    let target = lane.dir.join("target");
    placed(&target, b"held\n", 0o644);
    let control = lane.dir.join("control");
    made(&control);
    let ran = lane.run(&fixture, &lane.java, &lane.jar, &control);
    assert_written(&ran, &control, &wanted);
    for name in ["identity.json", "pins.txt"] {
        eprintln!("row: {name}");
        let evidence = lane.dir.join(format!("planted-{name}"));
        made(&evidence);
        let planted = evidence.join(name);
        symlink(&target, &planted).expect("the link is planted");
        let ran = lane.run(&fixture, &lane.java, &lane.jar, &evidence);
        let line = format!(
            "--output '{}' names an existing entry that is not a regular file",
            shown(&planted)
        );
        assert_refused(&ran, &line);
        assert_eq!(held(&target), "held\n");
        assert_eq!(fs::read_link(&planted).ok(), Some(target.clone()));
        if name == "pins.txt" {
            assert_eq!(held(&evidence.join("identity.json")), wanted[0]);
        } else {
            assert_absent(&evidence.join("pins.txt"));
        }
    }
}

/// `identity` makes a missing evidence directory with its parents, and refuses with exit 2 an
/// evidence path that names a regular file, whose bytes it leaves as they were.
#[test]
fn identity_makes_a_missing_evidence_directory_and_refuses_a_file() {
    let fixture = Fixture::new();
    let lane = healthy(&fixture, "evidence");
    let wanted = expected(&lane, &lane.java, REPORTED, Some("2.19"));
    let deep = lane.dir.join("a/b/evidence");
    let ran = lane.run(&fixture, &lane.java, &lane.jar, &deep);
    assert_written(&ran, &deep, &wanted);
    let file = lane.dir.join("file");
    placed(&file, b"held\n", 0o644);
    let ran = lane.run(&fixture, &lane.java, &lane.jar, &file);
    assert_refused(&ran, &format!("[Errno 17] File exists: '{}'", shown(&file)));
    assert_eq!(held(&file), "held\n");
}
