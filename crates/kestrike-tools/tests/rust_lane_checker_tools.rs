//! These cases test two prerequisites of `scripts/rust-lane.sh`: the herdtools check, which only
//! verifies the `herd7` on `PATH`, and the TLC install, which fetches the JDK and the TLA+ tools
//! jar into a cache entry named by their declared digests. Each case starts the lane through a
//! [`Lane`] and reads what the lane and its stand-ins leave in that `Lane`'s scratch directory;
//! the `Lane` lives to the case's last assertion, so its drop runs behind every read and sends
//! `SIGKILL` to each process its scans find carrying its marker.

#![cfg(target_os = "linux")]

use std::collections::BTreeMap;
use std::fs::{self, DirBuilder, File, FileType};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;

use kestrike_tools::json::{self, Object, Text, Value};
use kestrike_tools::python::hexdigest;
use kestrike_tools::shell;

use crate::fis_support::absent;
use crate::judge_tlc::identity::stored;
use crate::pre_push_checks::push::{Run, directory, top, which};
use crate::restart::{executable, shell_word};
use crate::rust_lane::tool::homes;
use crate::rust_lane::{Lane, PRIVATE, namespaced};

const SCRIPT: &str = "scripts/rust-lane.sh";
const LAUNCHER: &str = "scripts/tool.sh";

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

/// `kind` reads a link at `path` as a link.
///
/// # Panics
///
/// `kind` panics where no entry stands at `path` or its metadata cannot be read.
fn kind(path: &Path) -> FileType {
    fs::symlink_metadata(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
        .file_type()
}

/// `shown` is the message of a failed exit assertion: both streams of `step` and the last
/// `failure.txt` in `lane`'s evidence directory, where the lane's `fail` writes its reason.
fn shown(lane: &Lane, step: &Run) -> String {
    let failure = fs::read_to_string(lane.path("evidence/failure.txt"))
        .unwrap_or_else(|error| format!("({error})"));
    format!(
        "stdout:\n{}\nstderr:\n{}\nlast failure.txt:\n{failure}",
        step.stdout, step.stderr
    )
}

/// # Panics
///
/// `created` panics where an entry already stands at `path`, a link included, or where the write
/// fails, so `text` lands in a file `created` made.
fn created(path: &Path, text: &str) {
    File::create_new(path)
        .and_then(|mut file| file.write_all(text.as_bytes()))
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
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

/// `checker_prerequisite` fills `checker-bin` through [`checker_bin`] and starts
/// `<checker-bin>/bash scripts/rust-lane.sh <words>` under [`checker`].
///
/// # Panics
///
/// `checker_prerequisite` panics where [`checker_bin`] or [`Lane::run`] panics, and if
/// `installs` exists once the lane has ended.
fn checker_prerequisite(lane: &Lane, version: Option<&str>, code: i32, words: &str) -> Run {
    let stub = checker_bin(lane, version, code);
    let mut command = checker(lane, &stub.join("bash"));
    command.args([SCRIPT, words]);
    let step = lane.run(command);
    assert!(
        absent(&lane.path("installs")),
        "a job tried to provision its checker"
    );
    step
}

/// `checker_bin` ensures `checker-bin` exists in `lane`'s scratch directory, links each of
/// `bash`, `mkdir` and `sha256sum` it lacks to that program on the test process's `PATH`, writes
/// the stand-ins `sudo`, `apt-get` and `opam`, and removes `herd7`. With `version` as `Some`, it
/// writes a `herd7` that prints `version` and exits with `code`.
///
/// # Panics
///
/// `checker_bin` panics if the test process's `PATH` lacks `bash`, `mkdir` or `sha256sum`, or if
/// it cannot make `checker-bin`, create a file in it or remove an existing `herd7`.
fn checker_bin(lane: &Lane, version: Option<&str>, code: i32) -> PathBuf {
    let stub = lane.path("checker-bin");
    directory(&stub, 0o700);
    let tools = ["bash", "mkdir", "sha256sum"].map(|name| (name, which(name)));
    for (name, found) in &tools {
        let link = stub.join(name);
        if absent(&link) {
            symlink(found, &link).unwrap_or_else(|error| panic!("{}: {error}", link.display()));
        }
    }
    for name in ["sudo", "apt-get", "opam"] {
        executable(&stub.join(name), INSTALLER);
    }
    launcher_programs(&stub);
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

fn launcher_programs(stub: &Path) {
    for name in ["git", "rustup"] {
        let link = stub.join(name);
        if absent(&link) {
            symlink(which(name), &link)
                .unwrap_or_else(|error| panic!("{}: {error}", link.display()));
        }
    }
}

/// `stale` replaces an existing `failure.txt` with the sentinel `stale`, distinct from every
/// expected reason, so an expected reason found behind the next start comes from that start.
fn stale(lane: &Lane) {
    let failure = lane.path("evidence/failure.txt");
    if !absent(&failure) {
        fs::remove_file(&failure).unwrap_or_else(|error| panic!("{}: {error}", failure.display()));
        created(&failure, "stale\n");
    }
}

fn last_red(lane: &Lane, reds: usize, failure: &str) {
    let summary = lane.read("summary.md");
    let lines: Vec<&str> = summary.lines().collect();
    assert_eq!(lines.len(), reds, "{summary}");
    let red = format!("- red: {}", failure.trim_end_matches('\n'));
    assert_eq!(lines.last().copied(), Some(red.as_str()), "{summary}");
}

/// The control arm runs under a second [`Lane`]: a start with no `herd7` writes `failure.txt`, and
/// a scratch copy of the lane script whose `herdtools` first calls `sudo`, `apt-get` and `opam`
/// leaves all three names in `installs`.
#[test]
fn provisioned_herdtools_is_verified_without_installing_anything() {
    let lane = Lane::new();
    let step = checker_prerequisite(&lane, Some("7.58, Rev: provisioned"), 0, "herdtools");
    assert_eq!(step.code, Some(0), "{}", shown(&lane, &step));
    assert!(absent(&lane.path("evidence/failure.txt")));

    let control = Lane::new();
    let step = checker_prerequisite(&control, None, 0, "herdtools");
    assert_eq!(step.code, Some(1), "{}", shown(&control, &step));
    assert!(kind(&control.path("evidence/failure.txt")).is_file());
    let lane_script = read(&top().join(SCRIPT));
    let opening = "\nherdtools() {\n";
    assert_eq!(
        lane_script.matches(opening).count(),
        1,
        "the installer calls go behind {opening:?}, which the lane script holds once"
    );
    let calls = "  sudo true || true\n  apt-get install herdtools7 || true\n  opam install herdtools7 || true\n";
    let provisioning = lane_script.replace(opening, &format!("{opening}{calls}"));
    let copy = control.path("provisioning.sh");
    created(&copy, &provisioning);
    let stub = checker_bin(&control, Some("7.58, Rev: provisioned"), 0);
    let mut command = checker(&control, &stub.join("bash"));
    command.arg(&copy).arg("herdtools");
    let step = control.run(command);
    assert_eq!(step.code, Some(0), "{}", shown(&control, &step));
    assert_eq!(control.read("installs"), "sudo\napt-get\nopam\n");
}

#[test]
fn missing_herdtools_fails_both_prerequisite_and_lane_without_installing() {
    let lane = Lane::new();
    let mut reds = 0;
    for words in ["herdtools", "rc11"] {
        stale(&lane);
        let step = checker_prerequisite(&lane, None, 0, words);
        assert_eq!(step.code, Some(1), "{words}: {}", shown(&lane, &step));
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
            stale(&lane);
            let step = checker_prerequisite(&lane, Some(version), code, words);
            assert_eq!(step.code, Some(1), "{row}: {}", shown(&lane, &step));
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

/// `TAR` writes each start's argument count ahead of its arguments, one a line, so two starts
/// remain distinguishable from one. `TAR` returns the write's exit status.
const TAR: &str = "#!/usr/bin/env bash\nprintf '%s\\n' \"$#\" \"$@\" >> \"$STUB_UNPACKS\"\n";

/// The TLC lane's `HOME`, named from `root`, where the lane starts. Its bytes are the same in
/// every scratch directory, so the lane receives the same relative path in each.
const HOME: &str = "../home";

/// `unpack` returns the expected [`TAR`] record for extracting the JDK archive from `entry`'s
/// staging directory, each path named from `root` through [`HOME`].
fn unpack(entry: &Path) -> String {
    let name = entry.file_name().expect("the entry has a name");
    let staging = format!("{HOME}/.cache/kestrike-tlc/{}.partial", name.display());
    format!("5\n-xzf\n{staging}/jdk.tar.gz\n-C\n{staging}/jdk\n--strip-components=1\n")
}

/// `CURL` records each start in `$STUB_FETCHES/<n>`, `n` the first number whose exclusive `mkdir`
/// succeeds: `argv` holds the arguments one a line, and `header.<k>` the bytes of the `k`th file an
/// argument names behind `@`, copied while the start runs, since the lane removes its header file
/// once the fetch returns. It writes the base name of the path behind the first `-o` and a line
/// feed to that path; [`tlc_install`] declares the digests of those bytes.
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

/// `Install` holds the lane's run, the cache entry the written declaration names, each start of
/// [`CURL`] in start order, the declared URL by output name, and the lines [`TAR`] wrote, `None`
/// where it never started.
struct Install {
    step: Run,
    entry: PathBuf,
    calls: Vec<Fetch>,
    urls: BTreeMap<String, String>,
    unpacks: Option<String>,
}

/// The `java.sha256` [`tlc_install`] declares: the JDK archive's digest whole, or its first 63
/// digits.
enum JavaDigest {
    Whole,
    Cut,
    Leaving(&'static str, &'static str),
    Elsewhere(&'static str),
}

fn tool_of<'a>(declared: &'a mut Object, tool: &str) -> &'a mut Object {
    match declared.get_mut(tool) {
        Some(Value::Object(object)) => object,
        _ => panic!("the declaration's {tool} is an object"),
    }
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

/// `fetches` reads the records `1` to `n` of `directory`, `n` its entry count, each with `argv`
/// and `header.1` to `header.m`, `m` one less than the record's entry count, so a gap or an entry
/// of another name fails a read, and the count of `header.<k>` must equal the count of arguments
/// in `argv` that start with `@`. `fetches` returns an empty vector if `directory` is absent.
///
/// # Panics
///
/// `fetches` panics where a record lacks `argv` or a `header.<k>`, where a nonempty `argv` lacks
/// its last line feed, and where the two counts differ.
fn fetches(directory: &Path) -> Vec<Fetch> {
    if absent(directory) {
        return Vec::new();
    }
    (1..=listed(directory).len())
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
            let headers: Vec<String> = (1..listed(&record).len())
                .map(|k| read(&record.join(format!("header.{k}"))))
                .collect();
            let named = argv.iter().filter(|arg| arg.starts_with('@')).count();
            assert_eq!(headers.len(), named, "{}: {argv:?}", record.display());
            Fetch { argv, headers }
        })
        .collect()
}

/// `tlc_install` makes `root` in `lane`'s scratch directory with a copy of the lane script and of
/// the committed declaration, and sets each `sha256` there to the digest of [`CURL`]'s output for
/// that tool; [`JavaDigest::Cut`] truncates `java.sha256` to 63 digits. It runs
/// `bash scripts/rust-lane.sh tlctools` in `root` with `HOME` set to [`HOME`].
///
/// # Panics
///
/// `tlc_install` panics if `root` already exists, if the checkout's lane script or declaration
/// cannot be copied, read or parsed, if the declaration lacks `java` or `jar` objects with UTF-8
/// string `url` fields, if a file under `root` or the stand-ins cannot be written, and where
/// [`Lane::run`] or [`fetches`] panics, or where the record of [`TAR`] cannot be read.
fn tlc_install(
    lane: &Lane,
    java: JavaDigest,
    token: Option<&str>,
    inherited: &[(&str, &str)],
) -> Install {
    tlc_lane(lane, java, None, "tlctools", token, inherited)
}

struct Planted<'a> {
    jar: &'a [u8],
    sha256: String,
    install: String,
}

fn tlc_lane(
    lane: &Lane,
    java: JavaDigest,
    planted: Option<&Planted<'_>>,
    words: &str,
    token: Option<&str>,
    inherited: &[(&str, &str)],
) -> Install {
    let root = lane.path("root");
    DirBuilder::new()
        .mode(0o700)
        .create(&root)
        .unwrap_or_else(|error| panic!("{}: {error}", root.display()));
    for name in ["scripts", "verification/tlc"] {
        directory(&root.join(name), 0o700);
    }
    fs::copy(top().join(SCRIPT), root.join(SCRIPT)).expect("the lane script is copied");
    executable(
        &root.join(LAUNCHER),
        &format!(
            "#!/usr/bin/env bash\nexec {} . \"$@\"\n",
            shell_word(Path::new(env!("CARGO_BIN_EXE_kestrike-tools")))
        ),
    );
    let mut declared =
        json::parse(&read(&top().join(DECLARATION))).expect("the declaration is JSON");
    let Value::Object(object) = &mut declared else {
        panic!("the declaration is an object");
    };
    let mut prefixes = Vec::new();
    let mut urls = BTreeMap::new();
    for (tool, name) in [("java", "jdk.tar.gz"), ("jar", "tla2tools.jar")] {
        let mut digest = hexdigest(format!("{name}\n").as_bytes());
        if tool == "java" && matches!(java, JavaDigest::Cut) {
            digest.truncate(63);
        }
        if let JavaDigest::Leaving(leaves, name) = java
            && leaves == tool
        {
            digest.replace_range(..16, name);
        }
        if let Some(planted) = planted.filter(|_| tool == "jar") {
            digest.clone_from(&planted.sha256);
        }
        prefixes.push(digest[..16].to_owned());
        let declared_tool = tool_of(object, tool);
        declared_tool.insert("sha256", Value::String(digest.into()));
        if let JavaDigest::Elsewhere(url) = java
            && tool == "jar"
        {
            declared_tool.insert("url", Value::String(url.into()));
        }
        let url = match declared_tool.get("url") {
            Some(Value::String(text)) => text.to_str().expect("the url is UTF-8").to_owned(),
            _ => panic!("the declaration's {tool}.url is a string"),
        };
        urls.insert(name.to_owned(), url);
    }
    let install = planted.map_or_else(|| hexdigest(b""), |planted| planted.install.clone());
    tool_of(object, "java").insert("install", Value::String(install.into()));
    let entry = lane
        .path("home/.cache/kestrike-tlc")
        .join(prefixes.join("-"));
    if let Some(planted) = planted {
        fs::create_dir_all(entry.join("jdk/bin")).expect("the cached entry is made");
        executable(&entry.join("jdk/bin/java"), JAVA);
        fs::write(entry.join("tla2tools.jar"), planted.jar).expect("the cached jar is written");
    }
    if let JavaDigest::Leaving(tool, _) = java {
        let cache = lane.path("home/.cache/kestrike-tlc");
        let ahead = match tool {
            "jar" => cache.join(format!("{}-", prefixes[0])),
            _ => cache,
        };
        for made in [ahead, entry.clone()] {
            fs::create_dir_all(&made).expect("a directory of the case is made");
        }
        fs::write(entry.join("kept"), "outside the cache\n").expect("the outside file");
    }
    fs::write(root.join(DECLARATION), json::line(&declared)).expect("the declaration is written");
    executable(&lane.bin().join("curl"), CURL);
    executable(&lane.bin().join("tar"), TAR);
    let mut command = lane.lane(
        &root,
        Path::new(SCRIPT),
        &words.split(' ').collect::<Vec<_>>(),
    );
    command
        .env("HOME", HOME)
        .envs(homes())
        .envs(inherited.iter().copied())
        .env("STUB_FETCHES", lane.path("fetches"))
        .env("STUB_UNPACKS", lane.path("unpacks"))
        .env("STUB_STARTS", lane.path("starts"));
    match token {
        Some(token) => command.env("GH_TOKEN", token),
        None => command.env_remove("GH_TOKEN"),
    };
    let step = lane.run(command);
    let calls = fetches(&lane.path("fetches"));
    let unpacks = lane.path("unpacks");
    let unpacks = (!absent(&unpacks)).then(|| read(&unpacks));
    Install {
        step,
        entry,
        calls,
        urls,
        unpacks,
    }
}

#[test]
fn a_tlc_install_matching_its_declared_digests_is_cached() {
    let lane = Lane::new();
    let Install {
        step,
        entry,
        unpacks,
        ..
    } = tlc_install(&lane, JavaDigest::Whole, Some(TOKEN), &[]);
    assert_eq!(step.code, Some(0), "{}", shown(&lane, &step));
    assert!(kind(&entry).is_dir());
    assert!(kind(&entry.join("tla2tools.jar")).is_file());
    assert_eq!(read(&entry.join("tla2tools.jar")), "tla2tools.jar\n");
    assert_eq!(listed(&entry), ["jdk", "tla2tools.jar"]);
    assert!(kind(&entry.join("jdk")).is_dir());
    assert_eq!(unpacks, Some(unpack(&entry)));
}

/// Bash turns on each option that an exported `SHELLOPTS` names and runs the file that `BASH_ENV`
/// names ahead of the script, and under `xtrace` it writes expanded command arguments to standard
/// error. The trace line on the lane's own standard error shows that the lane started with tracing
/// on, and the header [`CURL`] received shows that the install expanded the token.
#[test]
fn a_tlc_install_under_an_inherited_xtrace_writes_its_token_to_no_evidence_file() {
    for name in ["SHELLOPTS", "BASH_ENV"] {
        let lane = Lane::new();
        let startup = lane.path("startup.sh");
        created(&startup, "set -x\n");
        let startup = startup.to_str().expect("a scratch path is UTF-8");
        let value = if name == "SHELLOPTS" {
            "xtrace"
        } else {
            startup
        };
        let Install { step, calls, .. } =
            tlc_install(&lane, JavaDigest::Whole, Some(TOKEN), &[(name, value)]);
        assert_eq!(step.code, Some(0), "{name}: {}", shown(&lane, &step));
        assert!(
            step.stderr
                .lines()
                .any(|line| line.starts_with("+ ") && line.contains(":xtrace:")),
            "{name}: the lane started with tracing off: {}",
            step.stderr
        );
        let header = format!("Authorization: Bearer {TOKEN}\n");
        assert!(
            calls.iter().any(|call| call.headers == [header.clone()]),
            "{name}: the install sent no token"
        );
        assert!(
            !step.stdout.contains(TOKEN) && !step.stderr.contains(TOKEN),
            "{name}: {}",
            shown(&lane, &step)
        );
        let evidence = lane.path("evidence");
        let logs = listed(&evidence);
        for log in ["tlctools.txt", "fetch.txt"] {
            assert!(logs.iter().any(|found| found == log), "{name}: {logs:?}");
        }
        for log in logs {
            let text = lane.bytes(&evidence.join(&log));
            let text = String::from_utf8_lossy(&text);
            assert!(
                !text.contains(TOKEN),
                "{name}: {log} in the evidence holds the token: {text}"
            );
        }
    }
}

/// The control arm passes `Authorization: Bearer {TOKEN}` to [`CURL`] as the argument after `-H`,
/// so [`CURL`]'s recorded arguments hold the token.
#[test]
fn the_tlc_jar_fetch_reads_its_token_from_a_header_file_and_the_jdk_fetch_sends_none() {
    let lane = Lane::new();
    let Install {
        step, calls, urls, ..
    } = tlc_install(&lane, JavaDigest::Whole, Some(TOKEN), &[]);
    assert_eq!(step.code, Some(0), "{}", shown(&lane, &step));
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
    for (name, call) in &by_output {
        let argv = &call.argv;
        if name == "tla2tools.jar" {
            assert_eq!(
                argv[0], "-q",
                "curl reads its startup file ahead of a later -q"
            );
            let options = argv.join(" ");
            for held in ["--proto =https ", "--proto-redir =https "] {
                assert!(options.contains(held), "{held}: {argv:?}");
            }
        }
        assert_eq!(
            argv.iter().filter(|arg| *arg == "-o").count(),
            1,
            "{name}: {argv:?}"
        );
        assert!(argv.len() >= 3, "{name}: {argv:?}");
        assert_eq!(argv[argv.len() - 3], "-o", "{name}: {argv:?}");
        assert_eq!(argv[argv.len() - 1], urls[name], "{name}: {argv:?}");
        let mut previous = None;
        for arg in argv {
            assert!(arg == "-H" || !arg.starts_with("-H"), "{name}: {argv:?}");
            assert!(!arg.starts_with("--header="), "{name}: {argv:?}");
            if arg.starts_with('@') {
                assert!(
                    matches!(previous, Some("-H" | "--header")),
                    "{name}: {argv:?}"
                );
            }
            previous = Some(arg.as_str());
        }
    }

    let mut command = lane.command(lane.bin().join("curl"));
    let bearer = format!("Authorization: Bearer {TOKEN}");
    let out = lane.path("control-out");
    command
        .args(["-H", &bearer, "-o"])
        .arg(&out)
        .env("STUB_FETCHES", lane.path("control-fetches"));
    let step = lane.run(command);
    assert_eq!(step.code, Some(0), "{}", shown(&lane, &step));
    let control = fetches(&lane.path("control-fetches"));
    assert_eq!(control.len(), 1);
    let out = out.to_str().expect("the output path is UTF-8");
    assert_eq!(control[0].argv, ["-H", bearer.as_str(), "-o", out]);
    let argv = control[0].argv.join(" ");
    assert!(argv.contains(TOKEN), "{argv}");
}

/// The control arm runs the same install under a second [`Lane`] with `GH_TOKEN` set, which
/// fetches both archives and publishes the entry.
#[test]
fn a_tlc_install_without_a_token_refuses_the_jar_fetch() {
    let lane = Lane::new();
    let Install {
        step, entry, calls, ..
    } = tlc_install(&lane, JavaDigest::Whole, None, &[]);
    assert_eq!(step.code, Some(1), "{}", shown(&lane, &step));
    let failure = lane.read("evidence/failure.txt");
    assert!(failure.contains("GH_TOKEN"), "{failure}");
    assert!(calls.is_empty(), "{} fetches", calls.len());
    assert!(absent(&entry));

    let control = Lane::new();
    let Install {
        step, entry, calls, ..
    } = tlc_install(&control, JavaDigest::Whole, Some(TOKEN), &[]);
    assert_eq!(step.code, Some(0), "{}", shown(&control, &step));
    assert_eq!(calls.len(), 2);
    assert!(kind(&entry).is_dir());
}

/// The install stops before extraction and leaves `<entry>.partial` in place. The control arm runs
/// the install under a second [`Lane`] with the declared digest whole, which reaches `tar` and
/// publishes the entry.
#[test]
fn a_malformed_tlc_digest_refuses_the_install() {
    let lane = Lane::new();
    let Install {
        step,
        entry,
        calls,
        unpacks,
        ..
    } = tlc_install(&lane, JavaDigest::Cut, Some(TOKEN), &[]);
    assert_eq!(step.code, Some(1), "{}", shown(&lane, &step));
    let failure = lane.read("evidence/failure.txt");
    let reason = "a TLC tool archive differs from its declared digest";
    assert!(failure.contains(reason), "{failure}");
    assert!(
        absent(&entry),
        "an unverified JDK was published as the cached install"
    );
    let mut partial = entry.clone().into_os_string();
    partial.push(".partial");
    assert!(
        kind(Path::new(&partial)).is_dir(),
        "{}",
        shown(&lane, &step)
    );
    assert_eq!(calls.len(), 2);
    assert_eq!(unpacks, None);

    let control = Lane::new();
    let Install {
        step,
        entry,
        unpacks,
        ..
    } = tlc_install(&control, JavaDigest::Whole, Some(TOKEN), &[]);
    assert_eq!(step.code, Some(0), "{}", shown(&control, &step));
    assert!(kind(&entry).is_dir());
    assert_eq!(unpacks, Some(unpack(&entry)));
}

#[test]
fn a_declared_digest_that_names_a_path_outside_the_cache_removes_nothing_and_fetches_nothing() {
    for (tool, planted, outside) in [
        ("java", "../../../victim/", "victim"),
        ("jar", "/../../../victim", "home/victim"),
    ] {
        let lane = Lane::new();
        let Install {
            step, entry, calls, ..
        } = tlc_install(&lane, JavaDigest::Leaving(tool, planted), Some(TOKEN), &[]);
        let resolved = fs::canonicalize(&entry)
            .expect("the entry that the declared name leads to stands behind the lane");
        let outside = fs::canonicalize(lane.path(outside)).expect("the outside directory stands");
        assert!(resolved.starts_with(&outside), "{tool}: {resolved:?}");
        assert_eq!(step.code, Some(1), "{tool}: {}", shown(&lane, &step));
        let failure = lane.read("evidence/failure.txt");
        let reason = "the TLC tool cache entry is not 16 lowercase hexadecimal digits of each declared digest under ../home/.cache/kestrike-tlc: ../home/.cache/kestrike-tlc/";
        assert!(failure.starts_with(reason), "{tool}: {failure}");
        assert!(failure.contains(planted), "{tool}: {failure}");
        assert_eq!(read(&entry.join("kept")), "outside the cache\n", "{tool}");
        assert_eq!(listed(&outside).len(), 1, "{tool}: {}", shown(&lane, &step));
        assert_eq!(calls.len(), 0, "{tool}");
    }
}

const JAVA: &str = "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$STUB_STARTS\"\nprintf 'openjdk version \"21\"\\n' >&2\n";

#[test]
fn a_jar_declared_at_another_host_is_sent_no_token_and_fetches_nothing() {
    for url in [
        "https://example.invalid/tla2tools.jar",
        "http://api.github.com/tla2tools.jar",
        "https://api.github.com.example.invalid/tla2tools.jar",
        "https://api.github.com@example.invalid/tla2tools.jar",
    ] {
        let lane = Lane::new();
        let fetched = hexdigest(b"tla2tools.jar\n");
        let planted = Planted {
            jar: b"another jar\n",
            sha256: fetched.clone(),
            install: hexdigest(b""),
        };
        let staged = lane.path(&format!(
            "home/.cache/kestrike-tlc/{}-{}.partial/kept",
            &hexdigest(b"jdk.tar.gz\n")[..16],
            &fetched[..16]
        ));
        fs::create_dir_all(staged.parent().expect("a parent")).expect("a stage is made");
        fs::write(&staged, "staged\n").expect("a staged file");
        let Install {
            step, entry, calls, ..
        } = tlc_lane(
            &lane,
            JavaDigest::Elsewhere(url),
            Some(&planted),
            "tlctools",
            Some(TOKEN),
            &[],
        );
        assert_eq!(step.code, Some(1), "{url}: {}", shown(&lane, &step));
        let failure = lane.read("evidence/failure.txt");
        let reason = format!(
            "the declared TLA+ tools jar stands at {url}, and the lane sends GH_TOKEN to https://api.github.com/ alone; the lane starts nothing of the cached TLC install, "
        );
        assert!(failure.starts_with(&reason), "{url}: {failure}");
        assert_eq!(calls.len(), 0, "{url}");
        assert_eq!(read(&entry.join("tla2tools.jar")), "another jar\n", "{url}");
        assert_eq!(read(&staged), "staged\n", "{url}");
    }
}

fn archive(class: &[u8]) -> Vec<u8> {
    let manifest = b"Manifest-Version: 1.0\nImplementation-Version: 2.19\n";
    stored(&[
        ("META-INF/MANIFEST.MF", &manifest[..]),
        ("tlc2/TLC.class", class),
    ])
}

fn java_tree() -> String {
    hexdigest(format!("x {} bin/java\n", hexdigest(JAVA.as_bytes())).as_bytes())
}

#[test]
fn a_cached_tlc_install_that_differs_from_its_declaration_is_refused_with_nothing_of_it_started() {
    let (declared, other) = (archive(b"declared\n"), archive(b"other\n"));
    let empty = hexdigest(b"");
    for (row, jar, install, differs) in [
        ("as declared", &declared, java_tree(), None),
        ("the jar differs", &other, java_tree(), Some("the jar ")),
        ("the tree differs", &declared, empty, Some("the JDK tree ")),
    ] {
        let lane = Lane::new();
        let sha256 = hexdigest(&declared);
        let planted = Planted {
            jar,
            sha256: sha256.clone(),
            install: install.clone(),
        };
        let ran = tlc_lane(
            &lane,
            JavaDigest::Whole,
            Some(&planted),
            "tlc pr",
            None,
            &[],
        );
        let starts = lane.path("starts");
        let started = (!absent(&starts)).then(|| read(&starts));
        assert_eq!(ran.step.code, Some(1), "{row}: {}", shown(&lane, &ran.step));
        assert!(ran.calls.is_empty(), "{row}: {} fetches", ran.calls.len());
        assert_eq!(
            fs::read(ran.entry.join("tla2tools.jar")).ok().as_ref(),
            Some(jar),
            "{row}: the cached entry stands"
        );
        let Some(differs) = differs else {
            assert_eq!(started.as_deref(), Some("-version\n"), "{row}");
            continue;
        };
        assert_eq!(started, None, "{row}: {}", shown(&lane, &ran.step));
        let failure = lane.read("evidence/failure.txt");
        let entry = format!(
            "{HOME}/.cache/kestrike-tlc/{}",
            ran.entry.file_name().expect("a name").display()
        );
        let (file, found, declared) = match differs {
            "the jar " => ("tla2tools.jar", hexdigest(jar), sha256),
            _ => ("jdk", java_tree(), install),
        };
        let reason = format!(
            "the lane starts nothing of the cached TLC install, which did not pass the comparison with its declaration: judge-tlc: {differs}{entry}/{file} digests to {found}, declared {declared}; with GH_TOKEN the lane installs it anew\n"
        );
        assert_eq!(failure, reason, "{row}");
    }
}

#[test]
fn a_cached_tlc_install_that_differs_from_its_declaration_is_installed_anew_under_a_token() {
    let fetched = hexdigest(b"tla2tools.jar\n");
    for (row, jar, install, code) in [
        ("the jar differs", &b"another jar\n"[..], hexdigest(b""), 0),
        (
            "the tree differs",
            &b"tla2tools.jar\n"[..],
            hexdigest(b""),
            0,
        ),
        (
            "the install differs too",
            &b"another jar\n"[..],
            java_tree(),
            1,
        ),
    ] {
        let lane = Lane::new();
        let planted = Planted {
            jar,
            sha256: fetched.clone(),
            install,
        };
        let ran = tlc_lane(
            &lane,
            JavaDigest::Whole,
            Some(&planted),
            "tlctools",
            Some(TOKEN),
            &[],
        );
        assert_eq!(
            ran.step.code,
            Some(code),
            "{row}: {}",
            shown(&lane, &ran.step)
        );
        assert_eq!(ran.calls.len(), 2, "{row}");
        assert_eq!(ran.unpacks, Some(unpack(&ran.entry)), "{row}");
        assert_eq!(read(&ran.entry.join("tla2tools.jar")), "tla2tools.jar\n");
        assert!(absent(&ran.entry.join("jdk/bin")), "{row}: the old tree");
        assert!(absent(&lane.path("starts")), "{row}: a start");
        if code != 0 {
            let failure = lane.read("evidence/failure.txt");
            let reason = "the TLC tools differ from their declaration behind their install: judge-tlc: the JDK tree ";
            assert!(failure.starts_with(reason), "{row}: {failure}");
        }
    }
}

const MOUNTING: &str = r#"[ -z "${STUB_KEPT-}" ] || return 0
export STUB_KEPT=$PWD/kept
exec unshare --user --map-root-user --mount /bin/bash -c '
  entry=$(echo "$HOME"/.cache/kestrike-*/*) at=$entry$MOUNTED
  mkdir -p "$at" && cp -a "$entry" "$HOME/copied" && mount -t tmpfs none "$at" && echo mounted > "$at/kept" || exit 97
  [ -n "$MOUNTED" ] || cp -a "$HOME/copied/." "$at" || exit 97
  /bin/bash "$@"
  code=$?
  cat "$at/kept" > "$STUB_KEPT"
  exit "$code"' bash "$0" "$@"
"#;

/// `mounting` gives the startup file under which a lane runs in a user and mount namespace of its
/// own, with a tmpfs at its one tool cache entry, or at `below` behind that entry's name. Where
/// the host makes no such namespace it returns `None` and says so through [`namespaced`], under
/// which a row without its body fails where `KESTRIKE_REQUIRE_BODY` requires the body.
pub(crate) fn mounting(lane: &Lane, below: &str) -> Option<String> {
    if !namespaced(&lane.unshared(&PRIVATE)) {
        return None;
    }
    let startup = lane.path("mounting.sh");
    created(&startup, &format!("export MOUNTED={below}\n{MOUNTING}"));
    let startup = startup.to_str().expect("a scratch path is UTF-8");
    Some(startup.to_owned())
}

#[test]
fn a_tlc_install_that_cannot_clear_or_replace_its_cache_entry_ends_at_that_command() {
    let removal = "the lane could not remove the tool cache entry ";
    let mounted = " is a mount point, and the lane removes ";
    let fails = |on: &str, program: &str| {
        let real = shell_word(&which(program));
        format!(
            "#!/bin/bash\nprintf '%s\\n' \"$*\" >> \"$STUB_WORDS\"\n\
             case \"$*\" in {on}) exit 1 ;; esac\nexec {real} \"$@\"\n"
        )
    };
    for (program, on, fetched, reason) in [
        ("mount", "/mounted", 0, mounted),
        ("mount", "", 0, mounted),
        ("mount", ".partial/mounted", 0, mounted),
        ("rm", "-rf*", 0, removal),
        ("mkdir", "*.partial/jdk", 0, "the lane could not make "),
        (
            "rm",
            "*/jar.auth",
            2,
            "the lane could not remove the header file ",
        ),
        (
            "mv",
            "*",
            2,
            "the lane could not put the TLC install in place at ",
        ),
    ] {
        let lane = Lane::new();
        let words = lane.path("words");
        let mut inherited = vec![(
            "STUB_WORDS",
            words.to_str().expect("a scratch path is UTF-8"),
        )];
        let startup = match program {
            "mount" => match mounting(&lane, on) {
                Some(startup) => startup,
                None => continue,
            },
            _ => {
                executable(&lane.bin().join(program), &fails(on, program));
                String::new()
            }
        };
        if !startup.is_empty() {
            inherited.push(("BASH_ENV", startup.as_str()));
        }
        let planted = Planted {
            jar: b"another jar\n",
            sha256: hexdigest(b"tla2tools.jar\n"),
            install: hexdigest(b""),
        };
        let ran = tlc_lane(
            &lane,
            JavaDigest::Whole,
            Some(&planted),
            "tlctools",
            Some(TOKEN),
            &inherited,
        );
        let row = format!("{program} {on}: {}", shown(&lane, &ran.step));
        assert_eq!(ran.step.code, Some(1), "{row}");
        let failure = lane.read("evidence/failure.txt");
        let name = ran.entry.file_name().expect("the entry has a name");
        let tree = format!("{HOME}/.cache/kestrike-tlc/{}", name.display());
        if program == "mount" {
            let resolved = fs::canonicalize(&ran.entry).expect("the cached entry resolves");
            let staging = if on.starts_with(".partial") {
                ".partial"
            } else {
                ""
            };
            let first = format!(
                "{}{on}{reason}{tree}{staging}; the lane starts nothing of the cached TLC install, ",
                resolved.display()
            );
            assert!(failure.starts_with(&first), "{row}");
        } else {
            assert!(failure.starts_with(reason), "{row}");
        }
        assert_eq!(ran.calls.len(), fetched, "{row}");
        if program == "mount" {
            assert_eq!(lane.read("root/kept"), "mounted\n", "{row}");
            assert_eq!(
                read(&ran.entry.join("tla2tools.jar")),
                "another jar\n",
                "{row}"
            );
        }
        if on == "-rf*" {
            let removed =
                format!("-rf --one-file-system --preserve-root=all -- {tree} {tree}.partial");
            let called = read(&words);
            assert!(
                called.lines().any(|line| line == removed),
                "{row}: {called}"
            );
        }
    }
}
