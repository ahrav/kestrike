//! These cases test two prerequisites of `scripts/rust-lane.sh`: the herdtools check, which only
//! verifies the `herd7` on `PATH`, and the TLC install, which fetches the JDK and the TLA+ tools
//! jar into a cache entry named by their declared digests. Each case starts the lane through a
//! [`Lane`] and reads what the lane and its stand-ins leave in that `Lane`'s scratch directory;
//! the `Lane` lives to the case's last assertion, so its drop ends any process a failing lane
//! leaves under its marker.

#![cfg(target_os = "linux")]

use std::collections::BTreeMap;
use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::fs::{DirBuilderExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;

use kestrike_tools::json::{self, Object, Text, Value};
use kestrike_tools::python::hexdigest;
use kestrike_tools::shell;

use crate::pre_push_checks::push::{Run, top};
use crate::restart::executable;
use crate::rust_lane::{Lane, own_path};
use crate::scratch_support::executable_on;

const SCRIPT: &str = "scripts/rust-lane.sh";

const INSTALLER: &str = "#!/usr/bin/env bash\necho \"${0##*/}\" >> \"$STUB_INSTALLS\"\nexit 91\n";

/// The `herd7` rows of the wrong-version case: each printed version with the stand-in's exit.
const WRONG: [(&str, i32); 6] = [
    ("7.57, Rev: old", 0),
    ("7.59, Rev: new", 0),
    ("7x58, Rev: malformed", 0),
    ("7.580, Rev: wrong", 0),
    ("", 0),
    ("7.58, Rev: broken", 1),
];

/// `made` creates `path` with mode 0700 or keeps the directory there, so a row reuses the
/// `checker-bin` of the row before it.
fn made(path: &Path) {
    match DirBuilder::new().mode(0o700).create(path) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists && path.is_dir() => {}
        Err(error) => panic!("{}: {error}", path.display()),
    }
}

/// `checker` gives `program` the lane's environment with `PATH` set to `checker-bin` alone and
/// `STUB_INSTALLS` naming `installs` in the scratch directory. The command runs in the checkout.
fn checker(lane: &Lane, program: &Path) -> Command {
    let mut command = lane.command(program);
    command
        .current_dir(top())
        .env("PATH", lane.path("checker-bin"))
        .env("STUB_INSTALLS", lane.path("installs"));
    command
}

/// `checker_prerequisite` fills `checker-bin` and starts `<checker-bin>/bash scripts/rust-lane.sh
/// <words>` under [`checker`]. `checker-bin` links `bash`, `mkdir` and `sha256sum` to the programs
/// the test process's `PATH` names, holds stand-ins for `sudo`, `apt-get` and `opam`, and holds a
/// `herd7` that prints `version` and exits with `code` when `version` is `Some`; with `None` the
/// lookup of `herd7` on [`checker`]'s `PATH` fails.
///
/// # Panics
///
/// `checker_prerequisite` panics if it cannot find `bash`, `mkdir` or `sha256sum` on the test
/// process's `PATH`, if it cannot create a file in `checker-bin` or remove an existing `herd7`,
/// and if `installs` exists once the lane has ended.
fn checker_prerequisite(lane: &Lane, version: Option<&str>, code: i32, words: &str) -> Run {
    let stub = checker_bin(lane, version, code);
    let mut command = checker(lane, &stub.join("bash"));
    command.args([SCRIPT, words]);
    let step = lane.run(command);
    assert!(
        !lane.path("installs").exists(),
        "a job tried to provision its checker"
    );
    step
}

fn checker_bin(lane: &Lane, version: Option<&str>, code: i32) -> PathBuf {
    let stub = lane.path("checker-bin");
    made(&stub);
    let tools = ["bash", "mkdir", "sha256sum"].map(|name| (name, executable_on(name, &own_path())));
    for (name, found) in &tools {
        let link = stub.join(name);
        if !link.exists() {
            symlink(found, &link).unwrap_or_else(|error| panic!("{}: {error}", link.display()));
        }
    }
    for name in ["sudo", "apt-get", "opam"] {
        executable(&stub.join(name), INSTALLER);
    }
    let herd = stub.join("herd7");
    match fs::remove_file(&herd) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => panic!("{}: {error}", herd.display()),
    }
    if let Some(version) = version {
        let word = shell::join([&Text::from(version)]);
        let word = word.to_str().expect("the quoted version is UTF-8");
        let text = format!("#!/usr/bin/env bash\nprintf '%s\\n' {word}\nexit {code}\n");
        executable(&herd, &text);
    }
    stub
}

/// `last_red` asserts that `summary.md` holds `reds` lines and that its last is `- red: ` and
/// `failure.trim_end_matches('\n')`. Each failing start appends one such line, so a row's
/// `failure.txt` is tied to that row's own start where the rows of a case share the scratch
/// directory.
fn last_red(lane: &Lane, reds: usize, failure: &str) {
    let summary = lane.read("summary.md");
    let lines: Vec<&str> = summary.lines().collect();
    assert_eq!(lines.len(), reds, "{summary}");
    let red = format!("- red: {}", failure.trim_end_matches('\n'));
    assert_eq!(lines.last().copied(), Some(red.as_str()), "{summary}");
}

#[test]
fn provisioned_herdtools_is_verified_without_installing_anything() {
    let lane = Lane::new();
    let step = checker_prerequisite(&lane, Some("7.58, Rev: provisioned"), 0, "herdtools");
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    assert!(!lane.path("evidence/failure.txt").exists());

    let control = Lane::new();
    let step = checker_prerequisite(&control, None, 0, "herdtools");
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    assert!(control.path("evidence/failure.txt").exists());
    let lane_script = read(&top().join(SCRIPT));
    let opening = "herdtools() {\n  local herd version\n";
    assert_eq!(lane_script.matches(opening).count(), 1, "{opening:?}");
    let provisioning = lane_script.replace(opening, &format!("{opening}  sudo true || true\n"));
    let copy = control.path("provisioning.sh");
    fs::write(&copy, provisioning).unwrap_or_else(|error| panic!("{}: {error}", copy.display()));
    let stub = checker_bin(&control, Some("7.58, Rev: provisioned"), 0);
    let mut command = checker(&control, &stub.join("bash"));
    command.arg(&copy).arg("herdtools");
    let step = control.run(command);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    assert_eq!(control.read("installs"), "sudo\n");
}

#[test]
fn missing_herdtools_fails_both_prerequisite_and_lane_without_installing() {
    let lane = Lane::new();
    let mut reds = 0;
    for words in ["herdtools", "rc11"] {
        let step = checker_prerequisite(&lane, None, 0, words);
        assert_eq!(step.code, Some(1), "{words}: {}", step.stderr);
        let failure = lane.read("evidence/failure.txt");
        let reason = "herd7 is missing from PATH; provision herdtools7 7.58 on the runner";
        assert!(failure.contains(reason), "{words}: {failure}");
        reds += 1;
        last_red(&lane, reds, &failure);
    }
}

#[test]
fn wrong_or_unusable_herdtools_fails_without_installing() {
    let lane = Lane::new();
    let mut reds = 0;
    for (version, code) in WRONG {
        for words in ["herdtools", "rc11"] {
            let row = format!("{version:?} exit {code} in {words}");
            let step = checker_prerequisite(&lane, Some(version), code, words);
            assert_eq!(step.code, Some(1), "{row}: {}", step.stderr);
            let failure = lane.read("evidence/failure.txt");
            assert!(failure.contains("herdtools7 7.58"), "{row}: {failure}");
            let reason = if code != 0 {
                "herd7 -version failed"
            } else {
                "herd7 reports"
            };
            assert!(failure.contains(reason), "{row}: {failure}");
            reds += 1;
            last_red(&lane, reds, &failure);
        }
    }
}

const DECLARATION: &str = "verification/tlc/expected.json";

const TOKEN: &str = "lane-token";

const TAR: &str = "#!/usr/bin/env bash\nexit 0\n";

const CURL: &str = r#"#!/usr/bin/env bash
mkdir -p "$STUB_FETCHES" || exit 1
n=1
until mkdir "$STUB_FETCHES/$n" 2>/dev/null; do
  [ -e "$STUB_FETCHES/$n" ] || exit 1
  n=$((n + 1))
done
record=$STUB_FETCHES/$n
for arg; do printf '%s\n' "$arg"; done > "$record/argv" || exit 1
headers=0 previous= out= named=
for arg; do
  case $arg in
    @*) headers=$((headers + 1)); cat -- "${arg#@}" > "$record/header.$headers" || exit 1 ;;
  esac
  if [ "$previous" = -o ] && [ -z "$named" ]; then out=$arg named=1; fi
  previous=$arg
done
[ -n "$named" ] || exit 1
printf '%s\n' "${out##*/}" > "$out"
"#;

struct Fetch {
    argv: Vec<String>,
    headers: Vec<String>,
}

struct Install {
    step: Run,
    entry: PathBuf,
    calls: Vec<Fetch>,
}

fn tool_of<'a>(declared: &'a mut Object, tool: &str) -> &'a mut Object {
    match declared.get_mut(tool) {
        Some(Value::Object(object)) => object,
        _ => panic!("the declaration's {tool} is an object"),
    }
}

fn digest_of(declared: &Object, tool: &str) -> String {
    let digest = match declared.get(tool) {
        Some(Value::Object(object)) => object.get("sha256"),
        _ => None,
    };
    match digest {
        Some(Value::String(text)) => text.to_str().expect("the digest is UTF-8").to_owned(),
        _ => panic!("the declaration's {tool}.sha256 is a string"),
    }
}

fn untouched(_: &mut Object) {}

fn truncate(declared: &mut Object) {
    let java: String = digest_of(declared, "java").chars().take(63).collect();
    tool_of(declared, "java").insert("sha256", Value::String(java.into()));
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn listed(directory: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(directory)
        .unwrap_or_else(|error| panic!("{}: {error}", directory.display()))
        .map(|entry| {
            let entry = entry.unwrap_or_else(|error| panic!("{}: {error}", directory.display()));
            entry.file_name().into_string().expect("the name is UTF-8")
        })
        .collect();
    names.sort();
    names
}

/// `numbered` counts the entries `<prefix>1` to `<prefix>n` of `directory` beside the names of
/// `beside`, and panics on any other entry, so a record lost between two numbers fails the case.
fn numbered(directory: &Path, prefix: &str, beside: &[&str]) -> usize {
    let names: Vec<String> = listed(directory)
        .into_iter()
        .filter(|name| !beside.contains(&name.as_str()))
        .collect();
    let mut expected: Vec<String> = (1..=names.len()).map(|n| format!("{prefix}{n}")).collect();
    expected.sort();
    assert_eq!(names, expected, "{}", directory.display());
    names.len()
}

/// `fetches` reads the record of each start of the `curl` stand-in in start order: the arguments,
/// one a line, and the bytes of each file an argument names behind `@`, copied during that start.
/// `fetches` returns an empty vector when `directory` is absent.
fn fetches(directory: &Path) -> Vec<Fetch> {
    if !directory.exists() {
        return Vec::new();
    }
    (1..=numbered(directory, "", &[]))
        .map(|n| {
            let record = directory.join(n.to_string());
            let text = read(&record.join("argv"));
            let argv = match text.strip_suffix('\n') {
                Some(lines) => lines.split('\n').map(String::from).collect(),
                None => {
                    assert!(text.is_empty(), "{}: {text:?}", record.display());
                    Vec::new()
                }
            };
            let headers = (1..=numbered(&record, "header.", &["argv"]))
                .map(|k| read(&record.join(format!("header.{k}"))))
                .collect();
            Fetch { argv, headers }
        })
        .collect()
}

fn tlc_install(lane: &Lane, edit: impl FnOnce(&mut Object), token: Option<&str>) -> Install {
    let root = lane.path("root");
    DirBuilder::new()
        .mode(0o700)
        .create(&root)
        .unwrap_or_else(|error| panic!("{}: {error}", root.display()));
    for directory in ["scripts", "verification/tlc"] {
        let path = root.join(directory);
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&path)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    }
    fs::copy(top().join(SCRIPT), root.join(SCRIPT)).expect("the lane script is copied");
    let mut declared =
        json::parse(&read(&top().join(DECLARATION))).expect("the declaration is JSON");
    let Value::Object(object) = &mut declared else {
        panic!("the declaration is an object");
    };
    for (tool, name) in [("java", "jdk.tar.gz"), ("jar", "tla2tools.jar")] {
        let digest = hexdigest(format!("{name}\n").as_bytes());
        tool_of(object, tool).insert("sha256", Value::String(digest.into()));
    }
    edit(object);
    let prefix = |tool| digest_of(object, tool).chars().take(16).collect::<String>();
    let name = format!("{}-{}", prefix("java"), prefix("jar"));
    let entry = lane.path("home/.cache/kestrike-tlc").join(name);
    fs::write(root.join(DECLARATION), json::line(&declared)).expect("the declaration is written");
    executable(&lane.bin().join("curl"), CURL);
    executable(&lane.bin().join("tar"), TAR);
    let mut command = lane.lane(&root, Path::new(SCRIPT), &["tlctools"]);
    command
        .env("HOME", lane.path("home"))
        .env("STUB_FETCHES", lane.path("fetches"));
    match token {
        Some(token) => command.env("GH_TOKEN", token),
        None => command.env_remove("GH_TOKEN"),
    };
    let step = lane.run(command);
    let calls = fetches(&lane.path("fetches"));
    Install { step, entry, calls }
}

#[test]
fn a_tlc_install_matching_its_declared_digests_is_cached() {
    let lane = Lane::new();
    let Install { step, entry, .. } = tlc_install(&lane, untouched, Some(TOKEN));
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    assert_eq!(read(&entry.join("tla2tools.jar")), "tla2tools.jar\n");
    assert_eq!(listed(&entry), ["jdk", "tla2tools.jar"]);
}

#[test]
fn the_tlc_jar_fetch_reads_its_token_from_a_header_file_and_the_jdk_fetch_sends_none() {
    let lane = Lane::new();
    let Install { step, calls, .. } = tlc_install(&lane, untouched, Some(TOKEN));
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    assert_eq!(calls.len(), 2);
    let by_output: BTreeMap<String, &Fetch> = calls
        .iter()
        .map(|call| {
            let at = call.argv.iter().position(|arg| arg == "-o");
            let out = &call.argv[at.expect("the fetch names its output") + 1];
            let name = Path::new(out).file_name().expect("the output has a name");
            (name.to_str().expect("the name is UTF-8").to_owned(), call)
        })
        .collect();
    let outputs: Vec<&str> = by_output.keys().map(String::as_str).collect();
    assert_eq!(outputs, ["jdk.tar.gz", "tla2tools.jar"]);
    let header = format!("Authorization: Bearer {TOKEN}\n");
    assert_eq!(by_output["tla2tools.jar"].headers, [header]);
    assert_eq!(by_output["jdk.tar.gz"].headers, Vec::<String>::new());
    for call in &calls {
        let argv = call.argv.join(" ");
        assert!(!argv.contains(TOKEN), "{argv}");
    }

    let mut command = lane.command(lane.bin().join("curl"));
    let bearer = format!("Authorization: Bearer {TOKEN}");
    command
        .args(["-H", &bearer, "-o"])
        .arg(lane.path("control-out"))
        .env("STUB_FETCHES", lane.path("control-fetches"));
    let step = lane.run(command);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    let control = fetches(&lane.path("control-fetches"));
    assert_eq!(control.len(), 1);
    let argv = control[0].argv.join(" ");
    assert!(argv.contains(TOKEN), "{argv}");
}

/// The control arm runs the same install under a second [`Lane`] with `GH_TOKEN` set, which
/// fetches both archives and publishes the entry.
#[test]
fn a_tlc_install_without_a_token_refuses_the_jar_fetch() {
    let lane = Lane::new();
    let Install { step, entry, calls } = tlc_install(&lane, untouched, None);
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    let failure = lane.read("evidence/failure.txt");
    assert!(failure.contains("GH_TOKEN"), "{failure}");
    assert!(calls.is_empty(), "{} fetches", calls.len());
    assert!(!entry.exists());

    let control = Lane::new();
    let Install { step, entry, calls } = tlc_install(&control, untouched, Some(TOKEN));
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    assert_eq!(calls.len(), 2);
    assert!(entry.exists());
}

/// The refused install leaves its staging directory `<entry>.partial`. The control arm runs the
/// install under a second [`Lane`] with the declared digest whole, which publishes the entry.
#[test]
fn a_malformed_tlc_digest_refuses_the_install() {
    let lane = Lane::new();
    let Install { step, entry, calls } = tlc_install(&lane, truncate, Some(TOKEN));
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    let failure = lane.read("evidence/failure.txt");
    let reason = "a TLC tool archive differs from its declared digest";
    assert!(failure.contains(reason), "{failure}");
    assert!(
        !entry.exists(),
        "an unverified JDK was published as the cached install"
    );
    let mut partial = entry.clone().into_os_string();
    partial.push(".partial");
    assert!(Path::new(&partial).is_dir(), "{}", step.stderr);
    assert_eq!(calls.len(), 2);

    let control = Lane::new();
    let Install { step, entry, .. } = tlc_install(&control, untouched, Some(TOKEN));
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    assert!(entry.exists());
}
