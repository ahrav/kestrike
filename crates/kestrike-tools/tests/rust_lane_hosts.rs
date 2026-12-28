//! Cases of three host checks of `scripts/rust-lane.sh`: the litmus step's loop selection and
//! line judgment, the ISA lanes' architecture and feature refusals, and the ASan step's refusal of
//! a host other than x86-64. Each litmus or ISA run has a [`Lane`] of its own, whose `evidence`
//! and `summary.md` the support names, and starts a copy of the script in `root` of that `Lane`'s
//! scratch directory; the ASan lane starts the checkout's script in the checkout and writes its
//! evidence into the scratch directory.

#![cfg(target_os = "linux")]

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, symlink};
use std::path::Path;
use std::time::{Duration, Instant};

use kestrike_tools::json::{self, Value};
use kestrike_tools::shell;
use kestrike_tools::text::{self, Text};
use regex::Regex;

use crate::host_stop_controller::listing_top;
use crate::pre_push_checks::push::{Run, top, which};
use crate::readiness_access::scans::text_at as read_text;
use crate::restart::{executable, shell_word};
use crate::rust_lane::tool::supervising;
use crate::rust_lane::{Lane, led_by};

/// The limit of a litmus lane and of the ASan lane, on the monotonic clock from a reading taken
/// before the lane's start.
const LITMUS_LIMIT: Duration = Duration::from_secs(120);

/// The limit of an architecture qualification lane, on the monotonic clock from before the start.
const ISA_LIMIT: Duration = Duration::from_secs(60);

const SCRIPT: &str = "scripts/rust-lane.sh";

/// Two processor records; the first carries the `CPU implementer` and `CPU part` lines that the
/// lane's target cache key reads.
pub(crate) const AARCH64_CPUINFO: &str = concat!(
    "processor\t: 0\nBogoMIPS\t: 2100.00\nCPU implementer\t: 0x41\nCPU architecture: 8\n",
    "CPU variant\t: 0x1\nCPU part\t: 0xd40\nCPU revision\t: 1\n\n",
    "processor\t: 1\nCPU implementer\t: 0x41\nCPU part\t: 0xd40\n",
);

/// Each litmus loop's test id and the name its line reports.
const LITMUS: [(&str, &str); 3] = [
    (
        "storage::litmus_tests::a_parked_credit_keeps_its_record_flagged_against_a_scan",
        "credit",
    ),
    (
        "storage::litmus_tests::a_pinned_reader_is_seen_by_a_pass_that_starts_past_the_bump",
        "grace",
    ),
    (
        "storage::litmus_tests::a_departed_failure_is_seen_with_its_terminal",
        "fill",
    ),
];

const CREDITS_NOTHING: &str = "- this step credits no obligation record; zero forbidden outcomes is a finite sample for one build on one CPU\n";

/// `new_file` creates the file `path` exclusively, with the mode the umask leaves of 0666, and
/// writes `bytes` into it; it panics where `path` exists or the write fails.
pub(crate) fn new_file(path: &Path, bytes: &[u8]) {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .and_then(|mut file| file.write_all(bytes))
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

/// `new_dir` creates the directory `path`, requesting mode 0700; it panics where `path` exists.
pub(crate) fn new_dir(path: &Path) {
    DirBuilder::new()
        .mode(0o700)
        .create(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

/// `utf8` panics where `path` is not UTF-8.
fn utf8(path: &Path) -> &str {
    path.to_str()
        .unwrap_or_else(|| panic!("{} is not UTF-8", path.display()))
}

/// `word` returns `path` quoted as one shell word for a stand-in's source and panics if `path` is
/// not UTF-8.
fn word(path: &Path) -> String {
    shell_word(Path::new(utf8(path)))
}

/// `lane_copy` makes `root` and `root/scripts` and writes `root/scripts/rust-lane.sh`: the
/// checkout's lane script with every occurrence of each pair's first text replaced by its second,
/// pair by pair. Each replacement must be valid in every context where it appears, a comment and a
/// quoted message included. It panics where a pair's first text occurs nowhere in the script as
/// the earlier pairs left it, before it makes `root`, and where `root` exists.
pub(crate) fn lane_copy(root: &Path, swaps: &[(&str, &str)]) {
    let source = top().join(SCRIPT);
    let mut script =
        fs::read_to_string(&source).unwrap_or_else(|error| panic!("{}: {error}", source.display()));
    for (text, by) in swaps {
        assert!(
            script.contains(text),
            "{} holds no {text:?}",
            source.display()
        );
        script = script.replace(text, by);
    }
    new_dir(root);
    new_dir(&root.join("scripts"));
    new_file(&root.join(SCRIPT), script.as_bytes());
}

/// `uname` writes `bin/uname`, which prints `machine` where its arguments are `-m` alone and
/// otherwise runs the `uname` that the test process's `PATH` names with its arguments. A second
/// call on one `bin` writes the file again over the first. It panics where that `uname`'s path is
/// not UTF-8, and where `machine` is empty or holds other than ASCII letters, digits and `_`.
pub(crate) fn uname(bin: &Path, machine: &str) {
    uname_from(bin, machine, &which("uname"));
}

fn uname_from(bin: &Path, machine: &str, host: &Path) {
    assert!(
        !machine.is_empty()
            && machine
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_'),
        "{machine:?} is one plain word"
    );
    let host = word(host);
    let body = format!(
        "#!/usr/bin/env bash\n[ \"$*\" != -m ] || {{ echo {machine}; exit 0; }}\nexec {host} \"$@\"\n"
    );
    executable(&bin.join("uname"), &body);
}

/// `native_pins` makes `run/include/spdk/version.h`, which defines SPDK version 25.5.1, and
/// writes `bin/pkg-config`. That stand-in prints `run/include` where its arguments hold
/// `--variable=includedir libdpdk`, and `25.03.0` where they do not. It panics where `run/include`
/// exists.
pub(crate) fn native_pins(run: &Path, bin: &Path) {
    let include = run.join("include");
    new_dir(&include);
    new_dir(&include.join("spdk"));
    new_file(
        &include.join("spdk/version.h"),
        b"#define SPDK_VERSION_MAJOR 25\n#define SPDK_VERSION_MINOR 5\n#define SPDK_VERSION_PATCH 1\n",
    );
    let body = format!(
        "#!/usr/bin/env bash\ncase \" $* \" in\n  *' --variable=includedir libdpdk '*) echo {} ;;\n  *) echo 25.03.0 ;;\nesac\n",
        word(&include)
    );
    executable(&bin.join("pkg-config"), &body);
}

fn clean(name: &str) -> String {
    format!("litmus: {name} ran 10000000 rounds; aarch64 forbidden=0 control=1500")
}

/// `litmus_output` gives one passing test per loop of [`LITMUS`], in that order. A loop that
/// `lines` names prints the line paired with it there, and every other loop its [`clean`] line.
fn litmus_output(lines: &[(&str, &str)]) -> String {
    let body: String = LITMUS
        .iter()
        .map(|(test, name)| {
            let line = lines
                .iter()
                .find(|(named, _)| named == name)
                .map_or_else(|| clean(name), |(_, line)| (*line).to_owned());
            format!("test {test} ... {line}\nok\n")
        })
        .collect();
    format!(
        "\nrunning 3 tests\n{body}\ntest result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 6168 filtered out\n"
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Cut {
    Build,
    Run,
}

/// The inputs of one litmus run. `run` is what the stand-in Cargo's run prints, and `None`
/// selects [`litmus_output`] of no lines. Under `cut`, the copy of the script gives that phase
/// `deadline 1` and the stand-in sleeps 5 seconds in it. `locale` replaces every inherited `LANG`
/// and `LC_` variable.
struct Litmus<'a> {
    machine: &'a str,
    run: Option<&'a [u8]>,
    run_exit: i32,
    build_exit: i32,
    cut: Option<Cut>,
    locale: &'a [(&'a str, &'a str)],
}

const CLEAN: Litmus<'static> = Litmus {
    machine: "aarch64",
    run: None,
    run_exit: 0,
    build_exit: 0,
    cut: None,
    locale: &[("LC_ALL", "C.UTF-8")],
};

fn fed(run: &[u8]) -> Litmus<'_> {
    Litmus {
        run: Some(run),
        ..CLEAN
    }
}

/// `litmus_lane` starts `bash scripts/rust-lane.sh litmus` in `root` of `lane`'s scratch
/// directory, which serves one run. It returns the step and the text of the run's `cargo-calls`,
/// empty where the stand-in Cargo made no call. The stand-in Cargo, its records and the run's
/// `bin/` stand in `stand "in"`, a name that needs shell quoting, and that `bin/` stands ahead of
/// the support's `PATH`; the lane's `HOME` holds a space, and its flag
/// and profile variables hold values the lane clears or sets over. The lane starts through
/// [`Lane::start`] because its wait decodes both streams with replacement, and a run whose output
/// holds an invalid byte puts that byte on the lane's standard output.
fn litmus_lane(lane: &Lane, options: &Litmus<'_>) -> (Run, String) {
    let run_dir = lane.dir();
    let own = run_dir.join("stand \"in\"");
    new_dir(&own);
    let (root, bin) = (run_dir.join("root"), own.join("bin"));
    new_dir(&bin);
    native_pins(run_dir, &bin);
    new_file(&run_dir.join("cpuinfo"), AARCH64_CPUINFO.as_bytes());
    let mut swaps = vec![("/proc/cpuinfo", "../cpuinfo")];
    match options.cut {
        Some(Cut::Build) => swaps.push(("deadline \"${LITMUS_BUILD_MINUTES}m\"", "deadline 1")),
        Some(Cut::Run) => swaps.push(("deadline \"${LITMUS_RUN_MINUTES}m\"", "deadline 1")),
        None => {}
    }
    lane_copy(&root, &swaps);
    new_file(
        &root.join("scripts/tool.sh"),
        supervising("exit 97\n").as_bytes(),
    );
    let output = options
        .run
        .map_or_else(|| litmus_output(&[]).into_bytes(), <[u8]>::to_vec);
    let run_txt = own.join("run.txt");
    new_file(&run_txt, &output);
    let calls = own.join("cargo-calls");
    let cut = |phase| u8::from(options.cut == Some(phase));
    let cargo = format!(
        concat!(
            "#!/usr/bin/env bash\n",
            "echo \"$* | RUSTFLAGS=${{RUSTFLAGS-unset}} | encoded=${{CARGO_ENCODED_RUSTFLAGS-unset}} | opt=$CARGO_PROFILE_DEV_OPT_LEVEL | debug=$CARGO_PROFILE_DEV_DEBUG | target=$CARGO_TARGET_DIR\" >> {calls}\n",
            "case \" $* \" in\n",
            "  *\" fuzz --version \"*) echo \"cargo-fuzz $CARGO_FUZZ\"; exit 0 ;;\n",
            "  *\" --no-run \"*)\n",
            "    [ {build_cut} = 0 ] || sleep 5\n",
            "    echo \"built\"; exit {build_exit} ;;\n",
            "  *\" --nocapture \"*)\n",
            "    [ {run_cut} = 0 ] || sleep 5\n",
            "    cat {run}; exit {run_exit} ;;\n",
            "esac\n",
            "echo \"unexpected cargo $*\" >&2; exit 97\n",
        ),
        calls = word(&calls),
        build_cut = cut(Cut::Build),
        build_exit = options.build_exit,
        run_cut = cut(Cut::Run),
        run = word(&run_txt),
        run_exit = options.run_exit,
    );
    executable(&bin.join("cargo"), &cargo);
    uname(&bin, options.machine);
    let mut command = lane.lane(&root, Path::new(SCRIPT), &["litmus"]);
    for (name, _) in std::env::vars_os() {
        let bytes = name.as_encoded_bytes();
        if bytes == b"LANG" || bytes.starts_with(b"LC_") {
            command.env_remove(&name);
        }
    }
    let mut path = OsString::from(&bin);
    path.push(":");
    path.push(led_by(&lane.bin()));
    command
        .envs(options.locale.iter().copied())
        .env("PATH", path)
        .env("HOME", run_dir.join("home dir"))
        .env("RUSTFLAGS", "--cfg ambient")
        .env("CARGO_ENCODED_RUSTFLAGS", "--cfg ambient")
        .env("CARGO_PROFILE_DEV_OPT_LEVEL", "3")
        .env("CARGO_PROFILE_DEV_DEBUG", "full");
    let begun = Instant::now();
    let running = lane.start(command);
    let (status, stdout, stderr) = running.wait(LITMUS_LIMIT.saturating_sub(begun.elapsed()));
    let step = Run {
        code: status.code(),
        stdout,
        stderr,
    };
    let calls = match fs::read_to_string(&calls) {
        Ok(text) => text::newlines(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => panic!("{}: {error}", calls.display()),
    };
    (step, calls)
}

fn holds(bytes: &[u8], part: &[u8]) -> bool {
    bytes.windows(part.len()).any(|window| window == part)
}

fn read_bytes(path: &Path) -> Vec<u8> {
    fs::read(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// Under a UTF-8 locale, grep's match of the grace line ends at the byte `0xff` behind its valid
/// control and leaves a clean-looking line; the lane judges bytes, so the line keeps the byte and
/// fails. `LC_ALL` selects the locale in one row and `LANG` alone in the other.
#[test]
fn the_litmus_step_judges_each_line_by_bytes_in_any_locale() {
    let output = litmus_output(&[("grace", "GRACE")]);
    let (head, tail) = output.split_once("GRACE").expect("the output holds GRACE");
    let run = [
        head.as_bytes(),
        clean("grace").as_bytes(),
        b"\xff0",
        tail.as_bytes(),
    ]
    .concat();
    let message = b"the grace loop did not report aarch64, 10000000 rounds, forbidden=0 and a positive control";
    for locale in [[("LC_ALL", "C.UTF-8")], [("LANG", "C.UTF-8")]] {
        let options = Litmus {
            run: Some(&run),
            locale: &locale,
            ..CLEAN
        };
        let lane = Lane::new();
        let (step, _) = litmus_lane(&lane, &options);
        assert_eq!(
            step.code,
            Some(1),
            "{locale:?}: {}{}",
            step.stdout,
            step.stderr
        );
        let failure = read_bytes(&lane.path("evidence/failure.txt"));
        assert!(holds(&failure, message), "{locale:?}: {failure:?}");
    }
}

/// `found` panics where `pattern` matches nothing, naming `text` whole up to 4,096 bytes and its
/// length past that.
fn found<'t>(pattern: &str, text: &'t str) -> regex::Captures<'t> {
    Regex::new(pattern)
        .expect("the pattern compiles")
        .captures(text)
        .unwrap_or_else(|| {
            if text.len() <= 4096 {
                panic!("{pattern} finds nothing in {text}")
            }
            panic!("{pattern} finds nothing in {} bytes", text.len())
        })
}

fn words(line: &Text) -> Vec<String> {
    shell::split(line)
        .unwrap_or_else(|error| panic!("{line}: {error:?}"))
        .iter()
        .map(|word| word.to_str().expect("a replay word is UTF-8").to_owned())
        .collect()
}

#[test]
fn the_litmus_step_runs_each_loop_by_exact_id_and_reports_its_line() {
    let lane = Lane::new();
    let kept = lane.path("kept.txt");
    new_file(&kept, b"kept\n");
    fs::create_dir_all(lane.path("evidence")).expect("the evidence directory is made");
    symlink(&kept, lane.path("evidence/run.txt")).expect("the link is made");
    let (step, calls) = litmus_lane(&lane, &CLEAN);
    assert_eq!(step.code, Some(0), "{}{}", step.stdout, step.stderr);
    assert_eq!(read_text(&kept), "kept\n", "the run wrote through the link");
    let flags =
        r"RUSTFLAGS=unset \| encoded=unset \| opt=1 \| debug=line-tables-only \| target=([^\n]+)";
    let build = found(
        &format!(r"(?m)^\+1\.99\.0 test --locked -p kestrike --lib --no-run \| {flags}$"),
        &calls,
    );
    let mut arguments: Vec<String> = [
        "+1.99.0",
        "test",
        "--locked",
        "-p",
        "kestrike",
        "--lib",
        "--",
        "--ignored",
        "--nocapture",
        "--test-threads=1",
        "--exact",
    ]
    .map(String::from)
    .into();
    arguments.extend(LITMUS.map(|(test, _)| test.to_owned()));
    let joined = regex::escape(&arguments.join(" "));
    let run = found(&format!(r"(?m)^{joined} \| {flags}$"), &calls);
    let whole = |captures: &regex::Captures<'_>| captures.get(0).expect("a match").start();
    assert!(whole(&build) < whole(&run), "{calls}");
    let target = &run[1];
    assert_eq!(&build[1], target);
    assert!(
        target.contains(' '),
        "HOME holds a space, so the replay must quote the target directory"
    );
    let replay = Text::from(read_text(&lane.path("evidence/replay.txt")));
    let replay: Vec<Vec<String>> = replay.splitlines().iter().map(words).collect();
    let mut expected: Vec<String> = [
        "env",
        "-u",
        "RUSTFLAGS",
        "-u",
        "CARGO_ENCODED_RUSTFLAGS",
        "CARGO_PROFILE_DEV_OPT_LEVEL=1",
        "CARGO_PROFILE_DEV_DEBUG=line-tables-only",
    ]
    .map(String::from)
    .into();
    expected.push(format!("CARGO_TARGET_DIR={target}"));
    let pkgconfig = lane.path("pkgconfig");
    let pkgconfig = utf8(&pkgconfig);
    expected.push(format!("SPDK_PKG_CONFIG_PATH={pkgconfig}"));
    expected.push("cargo".to_owned());
    expected.extend(arguments);
    assert_eq!(replay, [expected]);
    let pins = read_text(&lane.path("evidence/pins.txt"));
    assert!(pins.contains("- rustc 1.99.0 (stub)"), "{pins}");
    let summary = read_text(&lane.path("summary.md"));
    assert!(summary.contains(CREDITS_NOTHING), "{summary}");
    for (_, name) in LITMUS {
        let line = format!("- {}\n", clean(name));
        assert!(summary.contains(&line), "{name}: {summary}");
    }
    assert_eq!(read_text(&lane.path("evidence/exit.txt")), "0\n");
}

/// The `aarch64` control shows that the stand-in Cargo records its calls, so an empty call log of
/// a refused row comes from the refusal.
#[test]
fn the_litmus_step_refuses_another_host_before_building() {
    for machine in ["x86_64", "arm64"] {
        let options = Litmus { machine, ..CLEAN };
        let lane = Lane::new();
        let (step, calls) = litmus_lane(&lane, &options);
        assert_eq!(step.code, Some(1), "{machine}: {}", step.stderr);
        let reason = format!("the litmus loops need a native AArch64 host, not {machine}");
        let failure = read_text(&lane.path("evidence/failure.txt"));
        assert!(failure.contains(&reason), "{machine}: {failure}");
        assert_eq!(calls, "", "{machine}");
        let summary = read_text(&lane.path("summary.md"));
        assert_eq!(summary, format!("{CREDITS_NOTHING}- red: {reason}\n"));
    }
    let control = Lane::new();
    let (step, calls) = litmus_lane(&control, &CLEAN);
    assert_eq!(step.code, Some(0), "{}{}", step.stdout, step.stderr);
    assert_ne!(calls, "");
}

#[test]
fn the_litmus_step_fails_each_line_it_does_not_accept() {
    let clean = clean("grace");
    let output = |line: &str| litmus_output(&[("grace", line)]).into_bytes();
    let missing = output("");
    let repeated = output(&format!("{clean}\n{clean}"));
    let rounds = output(&clean.replace("10000000", "1000000"));
    let machine = output(&clean.replace("aarch64", "x86_64"));
    let forbidden = output(&clean.replace("forbidden=0", "forbidden=1"));
    let control = output(&clean.replace("control=1500", "control=0"));
    let behind = output(&format!("{clean}x"));
    let rows = [
        (
            "a missing line",
            fed(&missing),
            "the grace loop printed 0 lines",
        ),
        (
            "a repeated line",
            fed(&repeated),
            "the grace loop printed 2 lines",
        ),
        (
            "another round count",
            fed(&rounds),
            "the grace loop did not report aarch64, 10000000 rounds",
        ),
        (
            "a line without aarch64",
            fed(&machine),
            "the grace loop did not report aarch64",
        ),
        (
            "forbidden=1",
            Litmus {
                run_exit: 101,
                ..fed(&forbidden)
            },
            "the grace loop did not report aarch64, 10000000 rounds, forbidden=0",
        ),
        ("control=0", fed(&control), "and a positive control"),
        (
            "text after the control",
            fed(&behind),
            "and a positive control",
        ),
        (
            "a failed run with clean lines",
            Litmus {
                run_exit: 101,
                ..CLEAN
            },
            "the litmus loops exited 101",
        ),
        (
            "a cut run",
            Litmus {
                cut: Some(Cut::Run),
                ..CLEAN
            },
            "reached their 5-minute deadline",
        ),
        (
            "a failed build",
            Litmus {
                build_exit: 101,
                ..CLEAN
            },
            "build failed",
        ),
        (
            "a cut build",
            Litmus {
                cut: Some(Cut::Build),
                ..CLEAN
            },
            "build failed",
        ),
    ];
    for (name, options, message) in rows {
        let lane = Lane::new();
        let (step, _) = litmus_lane(&lane, &options);
        assert_eq!(step.code, Some(1), "{name}: {}{}", step.stdout, step.stderr);
        let failure = read_text(&lane.path("evidence/failure.txt"));
        assert!(failure.contains(message), "{name}: {failure}");
        if options.cut.is_some() {
            assert_eq!(
                read_text(&lane.path("evidence/exit.txt")),
                "124\n",
                "{name}"
            );
        }
    }
}

/// GNU grep can read output that holds a NUL byte as binary and suppress its matching lines, which
/// would hide the fill loop's second line behind the NUL; the lane fails such a run whatever its
/// lines say. The filler puts the NUL past grep's first read, behind the first fill line.
#[test]
fn the_litmus_step_fails_a_run_that_holds_a_nul_byte() {
    let lane = Lane::new();
    let second = "litmus: fill ran 10000000 rounds; aarch64 forbidden=0 control=0";
    let filler = format!("{}\n", "p".repeat(63)).repeat(4096);
    let mut run = (litmus_output(&[]) + &filler).into_bytes();
    run.extend_from_slice(b"\0\n");
    run.extend_from_slice(second.as_bytes());
    run.push(b'\n');
    let (step, _) = litmus_lane(&lane, &fed(&run));
    assert_eq!(step.code, Some(1), "{}{}", step.stdout, step.stderr);
    let failure = read_text(&lane.path("evidence/failure.txt"));
    assert!(
        failure.contains("the litmus run wrote a NUL byte"),
        "{failure}"
    );
}

/// `litmus_entries` maps each test id of the lane script's `LITMUS_TESTS` block to the loop name
/// beside it. It panics where a line of the block holds other than two words.
fn litmus_entries(lane: &str) -> BTreeMap<String, String> {
    let block = found(r"(?ms)^LITMUS_TESTS=\(\n(.*?)\n\)$", lane);
    Text::from(&block[1])
        .splitlines()
        .iter()
        .map(|line| {
            let line = line.to_str().expect("the lane script is UTF-8");
            let words: Vec<&str> = text::words(text::strip_str(line).trim_matches('"')).collect();
            let [id, name] = words[..] else {
                panic!("{line:?} holds two words");
            };
            (id.to_owned(), name.to_owned())
        })
        .collect()
}

fn member(row: &Value, key: &str) -> String {
    let Value::Object(members) = row else {
        panic!("a registry row is an object: {row:?}");
    };
    match members.get(key) {
        Some(Value::String(text)) => text.to_str().expect("a registry text is UTF-8").to_owned(),
        other => panic!("{key} of {row:?}: {other:?}"),
    }
}

#[test]
fn the_litmus_entries_refuse_a_line_of_other_than_two_words() {
    let block = |line: &str| format!("LITMUS_TESTS=(\n  {line}\n)\n");
    for line in ["\"a::b one two\"", "\"a::b\""] {
        let refused = std::panic::catch_unwind(|| litmus_entries(&block(line)));
        let payload = refused.expect_err("the block is refused");
        let said = payload
            .downcast_ref::<String>()
            .expect("the panic carries a message");
        assert!(said.ends_with("holds two words"), "{line}: {said}");
    }
    let entries = litmus_entries(&block("\"a::b one\""));
    let one = BTreeMap::from([("a::b".to_owned(), "one".to_owned())]);
    assert_eq!(entries, one);
}

#[test]
fn the_litmus_ids_are_exactly_the_registered_native_loops() {
    let entries = litmus_entries(&read_text(&top().join(SCRIPT)));
    let ids: BTreeSet<String> = entries.keys().cloned().collect();
    let registry = read_text(&top().join("scripts/test-registry.json"));
    let registry = json::parse(&registry).expect("the registry parses");
    let Value::Object(registry) = registry else {
        panic!("the registry is an object");
    };
    let Some(Value::Array(rows)) = registry.get("rows") else {
        panic!("the registry holds an array of rows");
    };
    let cause = "native litmus loop; the litmus lane runs it on aarch64";
    let litmus: Vec<&Value> = rows
        .iter()
        // A row joins by its id or by its cause, so a loop registered under another id prefix and
        // a litmus id registered under another cause both reach the comparisons below.
        .filter(|row| {
            member(row, "id").starts_with("storage::litmus_tests::")
                || member(row, "cause") == cause
        })
        .collect();
    for cfg in ["ordinary", "miri"] {
        let registered: BTreeSet<String> = litmus
            .iter()
            .filter(|row| member(row, "cfg") == cfg && member(row, "target") == "kestrike")
            .map(|row| member(row, "id"))
            .collect();
        assert_eq!(registered, ids, "{cfg}");
    }
    let kinds: BTreeSet<(String, String, String)> = litmus
        .iter()
        .map(|row| {
            (
                member(row, "target"),
                member(row, "class"),
                member(row, "cause"),
            )
        })
        .collect();
    let only = (
        "kestrike".to_owned(),
        "search-bound".to_owned(),
        cause.to_owned(),
    );
    assert_eq!(kinds, BTreeSet::from([only]));
    let expected: BTreeMap<String, String> = LITMUS
        .iter()
        .map(|(test, name)| ((*test).to_owned(), (*name).to_owned()))
        .collect();
    assert_eq!(entries, expected);
}

/// `rendered` fills the source's line template: its first `{}` with `aarch64`, and the fields
/// `name`, `ROUNDS`, `forbidden` and `control`. It panics where a brace remains, so a template
/// with another field fails the case.
fn rendered(template: &str, name: &str, rounds: u64) -> String {
    let mut line = template.replacen("{}", "aarch64", 1);
    let fields = [
        ("{name}", name.to_owned()),
        ("{ROUNDS}", rounds.to_string()),
        ("{forbidden}", "0".to_owned()),
        ("{control}", "1500".to_owned()),
    ];
    for (field, value) in fields {
        line = line.replace(field, &value);
    }
    assert!(!line.contains(['{', '}']), "{template} holds another field");
    line
}

/// The clean line that [`litmus_output`] feeds the lane equals the source's template rendered for
/// each loop, and each `report` call of the source names the loop that the lane's block pairs with
/// that test's id.
#[test]
fn the_loops_print_the_line_the_lane_parses() {
    let lane = read_text(&top().join(SCRIPT));
    let entries = litmus_entries(&lane);
    let source = read_text(&top().join("crates/kestrike/src/storage/litmus_tests.rs"));
    let rounds = found(r"(?m)^const ROUNDS: u64 = ([\d_]+);$", &source)[1].replace('_', "");
    let rounds: u64 = rounds.parse().expect("ROUNDS is a count");
    let lane_rounds = found(r"(?m)^LITMUS_ROUNDS=(\d+)$", &lane)[1].parse::<u64>();
    assert_eq!(Ok(rounds), lane_rounds);
    let template = r#"println!\(\s*"(litmus: [^"]*)",\s*std::env::consts::ARCH\s*\)"#;
    let template = found(template, &source)[1].to_owned();
    for (test, name) in LITMUS {
        let line = rendered(&template, name, rounds);
        let printed = format!("test {test} ... {line}\n");
        assert!(litmus_output(&[]).contains(&printed), "{name}: {printed}");
    }
    let heads = Regex::new(r#"(?m)^fn ([\pL\pN_]+)\(\) \{\s*report\(\s*"([\pL\pN_]+)","#)
        .expect("the pattern compiles");
    let reports: BTreeMap<String, String> = heads
        .captures_iter(&source)
        .map(|head| {
            (
                format!("storage::litmus_tests::{}", &head[1]),
                head[2].to_owned(),
            )
        })
        .collect();
    assert_eq!(reports, entries);
}

/// The delegate's directory name needs shell quoting.
#[test]
fn the_uname_stand_in_prints_its_machine_for_dash_m_and_runs_its_host_otherwise() {
    let lane = Lane::new();
    let host = lane.path("host \"bin\"");
    new_dir(&host);
    executable(
        &host.join("uname"),
        "#!/usr/bin/env bash\necho \"host $*\"\n",
    );
    uname_from(&lane.bin(), "aarch64", &host.join("uname"));
    for (argument, printed) in [("-m", "aarch64\n"), ("-srm", "host -srm\n")] {
        let mut command = lane.command(lane.bin().join("uname"));
        command.arg(argument);
        let run = lane.run(command);
        assert_eq!(run.code, Some(0), "{argument}: {}", run.stderr);
        assert_eq!(run.stdout, printed, "{argument}");
    }
}

/// `isa_lane` starts `bash scripts/rust-lane.sh <name>` in `root` of `lane`'s scratch directory,
/// which serves one run, under a `uname -m` of `machine` in the support's `bin/`. The copy
/// of the script reads the run's `cpuinfo`, and its `qualified` writes `qualified <name>` to the
/// evidence's `qualified.txt`, so the step's verdict rests on the host check alone. `root` links
/// the checkout's inventory and its launcher, through which the lane reads the declared
/// architecture and features with the tool `lane-read`.
fn isa_lane(lane: &Lane, name: &str, cpuinfo: &str, machine: &str) -> Run {
    let root = lane.path("root");
    new_file(&lane.path("cpuinfo"), cpuinfo.as_bytes());
    let dispatch = "\ncase \"${1:-}\" in\n";
    let stood_in = format!(
        "\nqualified() {{ echo \"qualified $1\" > \"$EVIDENCE/qualified.txt\"; }}{dispatch}"
    );
    lane_copy(
        &root,
        &[("/proc/cpuinfo", "../cpuinfo"), (dispatch, &stood_in)],
    );
    for linked in ["scripts/test-inventory.json", "scripts/tool.sh"] {
        symlink(top().join(linked), root.join(linked)).expect("the link is made");
    }
    uname(&lane.bin(), machine);
    let command = lane.lane(&root, Path::new(SCRIPT), &[name]);
    lane.run_within(command, ISA_LIMIT)
}

/// The last two rows are control arms: the third and fourth rows differ from the first control in
/// the machine and in one feature, and the eighth row from the second control in one feature of
/// its second record.
#[test]
fn an_isa_lane_refuses_another_architecture_or_a_missing_feature_before_building() {
    let x86 = "flags\t\t: fpu sse4_2 pclmulqdq avx512f avx512bw vpclmulqdq\n";
    let arm = "Features\t: fp asimd aes pmull sha1 sha2 sha3 crc32 atomics\n";
    let one = |record: &str| format!("processor\t: 0\n{record}");
    let two =
        |first: &str, second: &str| format!("processor\t: 0\n{first}\nprocessor\t: 1\n{second}");
    let rows = [
        ("isa-x86-64", two(x86, x86), "x86_64", None),
        ("isa-aarch64", one(arm), "aarch64", None),
        (
            "isa-x86-64",
            one(x86),
            "aarch64",
            Some("isa-x86-64 qualifies x86_64 kernels; this host is aarch64"),
        ),
        (
            "isa-x86-64",
            one(&x86.replace(" avx512bw", "")),
            "x86_64",
            Some("lacks the isa-x86-64 features avx512bw;"),
        ),
        (
            "isa-x86-64",
            two(x86, &x86.replace(" vpclmulqdq", "")),
            "x86_64",
            Some("lacks the isa-x86-64 features vpclmulqdq;"),
        ),
        (
            "isa-aarch64",
            one(&arm.replace(" sha1 sha2", "")),
            "aarch64",
            Some("lacks the isa-aarch64 features sha1 sha2;"),
        ),
        (
            "isa-aarch64",
            one(&arm.replace(" sha3", "")),
            "aarch64",
            Some("lacks the isa-aarch64 features sha3;"),
        ),
        (
            "isa-aarch64",
            two(arm, &arm.replace(" atomics", "")),
            "aarch64",
            Some("lacks the isa-aarch64 features atomics;"),
        ),
        (
            "isa-aarch64",
            "processor\t: 0\n".to_owned(),
            "aarch64",
            Some("cpuinfo states the features of 0 of 1 processors;"),
        ),
        (
            "isa-aarch64",
            two(arm, ""),
            "aarch64",
            Some("cpuinfo states the features of 1 of 2 processors;"),
        ),
        ("isa-x86-64", one(x86), "x86_64", None),
        ("isa-aarch64", two(arm, arm), "aarch64", None),
    ];
    for (name, cpuinfo, machine, refusal) in rows {
        let row = format!("{name} on {machine}, refusal {refusal:?}");
        let lane = Lane::new();
        let step = isa_lane(&lane, name, &cpuinfo, machine);
        let qualified = lane.path("evidence/qualified.txt");
        if let Some(refusal) = refusal {
            assert_eq!(step.code, Some(1), "{row}: {}{}", step.stdout, step.stderr);
            let failure = read_text(&lane.path("evidence/failure.txt"));
            assert!(failure.contains(refusal), "{row}: {failure}");
            assert!(!qualified.exists(), "{row}");
        } else {
            assert_eq!(step.code, Some(0), "{row}: {}{}", step.stdout, step.stderr);
            assert_eq!(
                read_text(&qualified),
                format!("qualified {name}\n"),
                "{row}"
            );
        }
    }
}

/// `asan_lane` starts `bash scripts/rust-lane.sh asan` in the checkout under a `uname -m` of
/// `machine`, with `STUB_ENV` naming `cargo-calls.txt` of `lane`'s scratch directory. Where
/// `pinned` is true, `native_pins` creates `include/spdk/version.h` and `bin/pkg-config` under
/// `lane`'s scratch directory, so a second such call on one `lane` panics, and the lane's `HOME`
/// is `home` there.
fn asan_lane(lane: &Lane, machine: &str, pinned: bool) -> Run {
    uname(&lane.bin(), machine);
    let mut command = lane.lane(top(), Path::new(SCRIPT), &["asan"]);
    if pinned {
        native_pins(lane.dir(), &lane.bin());
        command.env("HOME", lane.path("home"));
    }
    command.env("STUB_ENV", lane.path("cargo-calls.txt"));
    lane.run_within(command, LITMUS_LIMIT)
}

/// The unpinned arm detects a native check ahead of the host check where the missing pins change
/// the refusal's evidence. The `x86_64` control differs from the pinned refusal in the machine
/// alone.
#[test]
fn the_asan_step_refuses_a_host_other_than_x86_64_and_aarch64_before_any_work() {
    let message = "the ASan lane needs a native x86-64 or aarch64 host, not riscv64";
    for pinned in [false, true] {
        let lane = Lane::new();
        let step = asan_lane(&lane, "riscv64", pinned);
        assert_eq!(step.code, Some(1), "pins {pinned}: {}", step.stderr);
        let failure = read_text(&lane.path("evidence/failure.txt"));
        assert_eq!(failure, format!("{message}\n"), "pins {pinned}");
        let listing = listing_top(&lane.path("evidence"));
        assert_eq!(listing, ["failure.txt"], "pins {pinned}");
        assert!(
            !lane.path("cargo-calls.txt").exists(),
            "pins {pinned}: the refusal came before any cargo call"
        );
        let summary = read_text(&lane.path("summary.md"));
        let red = format!("- red: {message}");
        assert!(summary.contains(&red), "pins {pinned}: {summary}");
    }

    let control = Lane::new();
    let step = asan_lane(&control, "x86_64", true);
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    assert!(control.path("cargo-calls.txt").exists(), "{}", step.stderr);
    let listing = listing_top(&control.path("evidence"));
    assert!(
        listing.len() > 1 && listing.iter().any(|name| name == "failure.txt"),
        "{listing:?}"
    );
}

/// The control replaces `/proc/cpuinfo` by itself, so its copy equals the checkout's script. The
/// second refusal asks for a text that the first pair removed from every place it held.
#[test]
fn the_script_copy_refuses_a_text_the_script_does_not_hold() {
    let lane = Lane::new();
    let root = lane.path("root");
    let absent = "a text no lane script holds";
    let removed = [("/proc/cpuinfo", "../cpuinfo"), ("/proc/cpuinfo", "x")];
    for (swaps, text) in [
        (&[(absent, "x")][..], absent),
        (&removed[..], "/proc/cpuinfo"),
    ] {
        let refused = std::panic::catch_unwind(|| lane_copy(&root, swaps));
        let payload = refused.expect_err("the copy refuses a missing text");
        let said = payload
            .downcast_ref::<String>()
            .expect("the panic carries a message");
        assert!(said.ends_with(&format!("holds no {text:?}")), "{said}");
        assert!(
            !root.exists(),
            "{text}: the refusal comes before root is made"
        );
    }
    lane_copy(&root, &[("/proc/cpuinfo", "/proc/cpuinfo")]);
    let (copy, script) = (
        read_bytes(&root.join(SCRIPT)),
        read_bytes(&top().join(SCRIPT)),
    );
    let first = copy.iter().zip(&script).position(|(a, b)| a != b);
    assert!(
        copy.len() == script.len() && first.is_none(),
        "the copy of {} bytes differs from the script of {} bytes, first at {first:?}",
        copy.len(),
        script.len()
    );
}
