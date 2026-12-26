//! The built binary started as the tool, under a scratch top with the two files that declare the
//! package's list bounds and a catalog whose GD-2 prerequisites are met, against a stand-in `aws` on
//! a `PATH` that holds its directory alone. Only these cases run the real root, the real clocks and
//! a control plane of processes.
//!
//! The stand-in is a `sh` file named `aws` that starts this test executable for the one test
//! [`stand_in_aws`] by its absolute path, with the call's words in the environment and the reply on
//! descriptor 3, apart from libtest's own output, which goes to `/dev/null`. The test executable
//! cannot stand in under the name `aws` itself: libtest refuses the call's options. In that role the
//! test holds the plane's state in its state directory: the call log, the alarm a case plants in
//! state `ALARM`, the second of the stop, and where a case sets them, the caller's identity and
//! the target's last launch, with which the record reads it running. It answers the five calls,
//! stamps the stop's transition second from its own clock, and refuses and logs a call it has no
//! reply for. The stand-in starts no program by a bare name: it runs the shell's own commands and
//! starts the test executable by its absolute path.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use kestrike_tools::json::{Text, Value};
use kestrike_tools::python::hexdigest;

use super::listing;
use super::plane::calendar;
use crate::case_id;
use crate::host_stop_support::{
    BLOCKS, TARGET, gd2_mut, json, met, object, operator, package, rewrite, scratch, set, snapshot,
    tree, value, write,
};
use crate::paths::tests::Scratch;
use crate::restart::{
    Start, bounded, role_needs_its_token, shell_token, started_again, started_by_shell,
    without_token,
};

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
/// The stand-in reads the environment variable named by `ROLE` to locate the state directory where it
/// claims its start token.
const ROLE: &str = "HOST_STOP_AWS_ROLE";
/// The variable that names this test executable to the stand-in, which starts it by that path.
const EXE: &str = "HOST_STOP_AWS_EXE";
/// The longest run of the binary in a case.
pub(crate) const LIMIT: Duration = Duration::from_secs(120);
/// The two files that declare the package's list bounds, which the scratch top holds.
const BOUNDS: [&str; 2] = [
    "crates/kestrike/src/failover/zone_loop/directory.rs",
    "crates/kestrike/src/failover/standbys.rs",
];

/// Writes a scratch top at `top`: `catalog` as its game-day catalog and a copy of each file of
/// [`BOUNDS`].
fn write_top(top: &Path, catalog: &Value) {
    let path = top.join("verification/readiness/gamedays.json");
    fs::create_dir_all(path.parent().expect("the catalog has a parent"))
        .expect("the catalog's directory is made");
    fs::write(&path, json(catalog)).expect("the catalog is written");
    for bound in BOUNDS {
        let path = top.join(bound);
        fs::create_dir_all(path.parent().expect("a bound file has a parent"))
            .expect("the bound file's directory is made");
        fs::copy(tree().join(bound), &path).expect("the bound file is copied");
    }
}

/// The wall clock's whole second.
fn now() -> i64 {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the wall clock reads after the epoch");
    i64::try_from(since.as_secs()).expect("the second fits")
}

fn number(n: i64) -> Value {
    value(&n.to_string())
}

/// A scratch top, the stand-in's directory and state, and the run's files written at its time.
struct Started {
    scratch: Scratch,
    top: PathBuf,
    bin: PathBuf,
    state: PathBuf,
    operator: PathBuf,
    package: PathBuf,
    evidence: PathBuf,
}

impl Started {
    /// The run's files for a start at the wall clock's present: the held package with a baseline
    /// window of 600 s that ends 30 s ago and a run window of 600 s from there, the fixture snapshot
    /// cut and reported 2 s ago, and the fixture operator file approving the package's bytes until
    /// an hour from now, with an observation of 1 s, an effect timeout of 20 s and a deadline of
    /// 60 s.
    fn new(label: &str) -> Self {
        let scratch = scratch(label);
        let top = scratch.0.join("top");
        write_top(&top, &met());
        let (bin, state) = (scratch.0.join("bin"), scratch.0.join("state"));
        for dir in [&bin, &state] {
            fs::create_dir(dir).expect("the directory is made");
        }
        let start = now();
        let mut held = value(&String::from_utf8(package()).expect("the package is UTF-8"));
        let opens = start - 30;
        set(&mut held, &["baseline", "start"], number(opens - 600));
        set(&mut held, &["baseline", "end"], number(opens));
        set(&mut held, &["run", "start"], number(opens));
        set(&mut held, &["run", "end"], number(opens + 600));
        let bytes = json(&held).into_bytes();
        let package = write(&scratch, "package.json", &bytes);
        let evidence = scratch.0.join("evidence");
        fs::create_dir(&evidence).expect("the evidence directory is made");
        fs::write(evidence.join("package.json"), &bytes).expect("the copy is written");
        let snapshot = snapshot(&scratch);
        let cut = start - 2;
        rewrite(&snapshot.join("shards.jsonl"), |rows| {
            for row in rows {
                set(row, &["time"], number(cut));
            }
        });
        rewrite(&snapshot.join("hosts.jsonl"), |rows| {
            for row in rows {
                set(row, &["report", "time"], number(cut));
            }
        });
        let mut o = operator();
        set(
            &mut o,
            &["approval", "package_sha256"],
            Value::String(Text::from(hexdigest(&bytes))),
        );
        let lapse = format!("{}Z", calendar(start + 3600, 'T'));
        set(
            &mut o,
            &["approval", "not_after"],
            Value::String(Text::from(lapse)),
        );
        for (key, seconds) in [
            ("observe_seconds", 1),
            ("effect_timeout_seconds", 20),
            ("deadline_seconds", 60),
        ] {
            set(&mut o, &[key], number(seconds));
        }
        let operator = write(&scratch, "operator.json", json(&o).as_bytes());
        let started = Self {
            scratch,
            top,
            bin,
            state,
            operator,
            package,
            evidence,
        };
        started.stand_in();
        started
    }

    /// Writes the stand-in `aws`: a `sh` file that exports the call's words, keeps an inherited
    /// descriptor 3 or 4 as 5 or 6, and starts this test executable, which [`EXE`] names, for
    /// [`stand_in_aws`] alone. The file creates its start token in the state directory before the
    /// exec.
    fn stand_in(&self) {
        let text = format!(
            "#!/bin/sh\ni=0\nfor arg; do\n  i=$((i + 1))\n  export \"HOST_STOP_AWS_ARG_$i=$arg\"\ndone\n\
             export HOST_STOP_AWS_ARGC=$i\n\
             if [ -e /proc/self/fd/3 ]; then exec 5<&3; fi\n\
             if [ -e /proc/self/fd/4 ]; then exec 6<&4; fi\n\
             {}exec \"${EXE}\" --exact {} --nocapture --quiet \
             --test-threads=1 3>&1 4>&2 >/dev/null 2>/dev/null\n",
            shell_token(ROLE),
            case_id(module_path!(), "stand_in_aws")
        );
        crate::restart::executable(&self.bin.join("aws"), &text);
    }

    /// Plants the alarm `name` in state `ALARM`.
    fn alarm(&self, name: &str) {
        fs::write(self.state.join("alarm"), name).expect("the planted alarm is written");
    }

    /// The calls the stand-in answered or refused, each as its first two words.
    fn calls(&self) -> Vec<String> {
        self.logged()
            .into_iter()
            .map(|(words, _, _)| words.split(' ').take(2).collect::<Vec<_>>().join(" "))
            .collect()
    }

    /// The binary as the tool `host-stop-controller` with `args` under `top`, with `PATH` holding
    /// `path` alone, the stand-in's state and this test executable named, and `SIGXFSZ` at its
    /// default action at the exec, so an ignored `SIGXFSZ` in a child of the tool is the root's.
    fn tool(&self, top: &Path, path: &Path, args: &[&Path]) -> Command {
        let mut command = Command::new(BINARY);
        command
            .arg(top)
            .arg("host-stop-controller")
            .args(args)
            .env_clear()
            .env("PATH", path)
            .env(ROLE, &self.state)
            .env(
                EXE,
                std::env::current_exe().expect("the test executable is named"),
            );
        // SAFETY: the closure runs in the child between fork and exec and calls only `sigaction`,
        // which is async-signal-safe, on a zeroed action it owns.
        unsafe {
            command.pre_exec(|| {
                let mut action: libc::sigaction = std::mem::zeroed();
                action.sa_sigaction = libc::SIG_DFL;
                if libc::sigaction(libc::SIGXFSZ, &action, std::ptr::null_mut()) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        command
    }

    /// A copy of the held fixture under the case's scratch directory, without its seal.
    fn unsealed(&self) -> PathBuf {
        let copy = self.scratch.0.join("held");
        super::sealing::copy_tree(&tree().join("scripts/gameday-fixtures/held"), &copy, &[]);
        fs::remove_file(copy.join("injection/collected.json")).expect("the seal is removed");
        copy
    }

    /// Runs [`Started::tool`] within [`LIMIT`].
    fn run(&self, top: &Path, path: &Path, args: &[&Path]) -> Output {
        bounded(self.tool(top, path, args), LIMIT)
    }

    /// Each logged call: its words, the `SigIgn` mask the stand-in started with, and its
    /// `AWS_MAX_ATTEMPTS`, `unset` where it had none.
    fn logged(&self) -> Vec<(String, u64, String)> {
        fs::read_to_string(self.state.join("calls"))
            .unwrap_or_default()
            .lines()
            .map(|line| {
                let mut fields = line.split('\t');
                let mut field = || {
                    fields
                        .next()
                        .expect("a logged call has three fields")
                        .to_owned()
                };
                let (words, mask, attempts) = (field(), field(), field());
                let mask = u64::from_str_radix(&mask, 16).expect("the mask is hexadecimal");
                (words, mask, attempts)
            })
            .collect()
    }

    fn command(&self, name: &'static str) -> Vec<&Path> {
        let mut args = vec![Path::new(name), Path::new("--operator"), &self.operator];
        if name == "run" {
            args.extend([Path::new("--package"), &self.package]);
        }
        args.extend([Path::new("--evidence"), &self.evidence]);
        args
    }

    fn marks(&self) -> Vec<String> {
        listing(&self.evidence.join("injection"))
    }
}

/// [`APART`] names the environment variable that points the child to its start-token directory.
const APART: &str = "HOST_STOP_STARTED_APART";
const RAN_APART: &str = "the case ran in a child of its own: ";

/// Runs `body` in a child process of the test executable that runs the case `name` of this module
/// alone, and passes where the child passes. The cases that start processes start them from that
/// child, so the shared test process forks one child per case in place of one per process the body
/// starts. The window between that fork and its exec, in which the child holds a copy of each
/// descriptor another case of this process holds, such as the lock of an evidence directory, opens
/// once per case; the lock cases' bounded retries absorb it. The child claims its start token
/// before running `body`.
pub(crate) fn apart(module: &str, name: &str, body: impl FnOnce()) {
    if started_again(APART).is_some() {
        body();
        return;
    }
    let id = case_id(module, name);
    let mut command = Command::new(std::env::current_exe().expect("the test executable is named"));
    command.args(["--exact", &id, "--nocapture", "--test-threads", "1"]);
    let start = Start::of(&mut command, APART);
    let ran = bounded(command, 2 * LIMIT);
    assert!(
        start.taken() && ran.status.success() && text(&ran.stdout).contains("1 passed"),
        "{id}: {}\n{}{}",
        ran.status,
        text(&ran.stdout),
        text(&ran.stderr)
    );
    println!("{RAN_APART}{id}");
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).expect("the output is UTF-8")
}

/// One call's words as the stand-in received them.
fn words() -> Vec<String> {
    let count: usize = std::env::var("HOST_STOP_AWS_ARGC")
        .expect("the stand-in counts the words")
        .parse()
        .expect("the count is a number");
    (1..=count)
        .map(|at| std::env::var(format!("HOST_STOP_AWS_ARG_{at}")).expect("each word is UTF-8"))
        .collect()
}

/// The words after `option` up to the next word that starts with `--`.
fn after<'a>(words: &'a [String], option: &str) -> Vec<&'a str> {
    let at = words
        .iter()
        .position(|word| word == option)
        .map_or(words.len(), |at| at + 1);
    words[at..]
        .iter()
        .take_while(|word| !word.starts_with("--"))
        .map(String::as_str)
        .collect()
}

/// The reply of the call `words` on the plane in `state`, or `None` for a call the stand-in has no
/// reply for.
fn reply(state: &Path, words: &[String]) -> Option<String> {
    let stopped = fs::read_to_string(state.join("stopped")).ok();
    let op = words.iter().take(2).cloned().collect::<Vec<_>>().join(" ");
    let identity = |o: &Value| {
        let Some(Value::String(identity)) = object(o.clone()).get("identity").cloned() else {
            panic!("the operator file names an identity")
        };
        identity.to_string()
    };
    Some(match op.as_str() {
        "sts get-caller-identity" => {
            let caller = fs::read_to_string(state.join("identity"))
                .unwrap_or_else(|_| identity(&operator()));
            format!(r#"{{"Arn": {}}}"#, json(&Value::String(Text::from(caller))))
        }
        "ec2 describe-instance-status" => {
            let rows: Vec<String> = after(words, "--instance-ids")
                .iter()
                .map(|id| {
                    let (name, check) = if *id == TARGET && stopped.is_some() {
                        ("stopped", "not-applicable")
                    } else {
                        ("running", "ok")
                    };
                    format!(
                        r#"{{"InstanceId": "{id}", "InstanceState": {{"Code": 16, "Name": "{name}"}}, "InstanceStatus": {{"Status": "{check}"}}, "SystemStatus": {{"Status": "{check}"}}}}"#
                    )
                })
                .collect();
            format!(r#"{{"InstanceStatuses": [{}]}}"#, rows.join(", "))
        }
        "ec2 describe-instances" if state.join("launched").exists() => {
            let launched = fs::read_to_string(state.join("launched")).expect("the launch reads");
            format!(
                r#"{{"Reservations": [{{"Instances": [{{"InstanceId": "{TARGET}", "State": {{"Code": 16, "Name": "running"}}, "StateTransitionReason": "", "LaunchTime": "{}"}}]}}]}}"#,
                launched.trim()
            )
        }
        "ec2 describe-instances" => {
            let second: i64 = stopped?
                .trim()
                .parse()
                .expect("the stop's second is a number");
            format!(
                r#"{{"Reservations": [{{"Instances": [{{"InstanceId": "{TARGET}", "State": {{"Code": 80, "Name": "stopped"}}, "StateReason": {{"Code": "Client.UserInitiatedShutdown"}}, "StateTransitionReason": "User initiated ({} GMT)", "LaunchTime": "2026-11-24T00:00:00+00:00"}}]}}]}}"#,
                calendar(second, ' ')
            )
        }
        "ec2 stop-instances" => {
            fs::write(state.join("stopped"), now().to_string()).expect("the stop is recorded");
            format!(
                r#"{{"StoppingInstances": [{{"InstanceId": "{TARGET}", "CurrentState": {{"Code": 64, "Name": "stopping"}}}}]}}"#
            )
        }
        "cloudwatch describe-alarms" => {
            let planted = fs::read_to_string(state.join("alarm")).ok();
            let rows: Vec<String> = after(words, "--alarm-names")
                .iter()
                .map(|name| {
                    let value = if planted.as_deref() == Some(*name) { "ALARM" } else { "OK" };
                    format!(
                        r#"{{"AlarmName": "{name}", "StateValue": "{value}", "TreatMissingData": "missing", "StateTransitionedTimestamp": "2026-11-24T00:00:00.000Z"}}"#
                    )
                })
                .collect();
            format!(r#"{{"MetricAlarms": [{}]}}"#, rows.join(", "))
        }
        _ => return None,
    })
}

/// The stand-in `aws` claims the start token its `sh` file created in the state directory and
/// returns immediately if the token is absent. It logs the call, records in state `inherited` each
/// descriptor it holds
/// that names a path under the evidence directory, writes its reply to descriptor 3, or refuses a
/// call it has no reply for on descriptor 4 with exit 254, and exits.
#[test]
fn stand_in_aws() {
    let Some(state) = started_by_shell(ROLE) else {
        return;
    };
    let words = words();
    let mut log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(state.join("calls"))
        .expect("the call log opens");
    let status = fs::read_to_string("/proc/self/status").expect("the process status reads");
    let ignored = status
        .lines()
        .find_map(|line| line.strip_prefix("SigIgn:"))
        .expect("the status names the ignored signals")
        .trim()
        .to_owned();
    let attempts = std::env::var("AWS_MAX_ATTEMPTS").unwrap_or_else(|_| "unset".to_owned());
    let evidence = state
        .parent()
        .expect("the state directory has a parent")
        .join("evidence");
    for entry in fs::read_dir("/proc/self/fd").expect("the descriptors list") {
        let entry = entry.expect("the descriptors list");
        if let Ok(target) = fs::read_link(entry.path())
            && target.starts_with(&evidence)
        {
            let mut inherited = OpenOptions::new()
                .create(true)
                .append(true)
                .open(state.join("inherited"))
                .expect("the record of inherited descriptors opens");
            writeln!(inherited, "{}", target.display()).expect("the descriptor is recorded");
        }
    }
    writeln!(log, "{}\t{ignored}\t{attempts}", words.join(" ")).expect("the call is logged");
    let (code, stream, line) = match reply(&state, &words) {
        Some(reply) => (0, "/dev/fd/3", reply),
        None => (
            254,
            "/dev/fd/4",
            format!("no reply for {}", words.join(" ")),
        ),
    };
    let mut out = OpenOptions::new()
        .write(true)
        .open(stream)
        .expect("the stream opens");
    writeln!(out, "{line}").expect("the reply is written");
    std::process::exit(code);
}

/// A run started at the wall clock's present goes through its seven steps against the stand-in and
/// exits 0 with the restoration pending: the caller's read comes first, the stop request leaves
/// once, after the second alarm read, and the run writes `roles.json`, `stop.json` and
/// `stopped.json`, whose request is `stop.json`'s value. The stop request alone runs with the CLI's
/// retries off and names the target, where each read keeps the caller's `AWS_MAX_ATTEMPTS` of 7;
/// each call names the operator file's region; every call's child starts with `SIGXFSZ` ignored,
/// as the root left it, and holds no descriptor of the evidence directory.
#[test]
fn a_started_run_goes_clean_through_step_seven_with_exit_0() {
    apart(
        module_path!(),
        "a_started_run_goes_clean_through_step_seven_with_exit_0",
        || {
            let started = Started::new("started-clean");
            let mut command = started.tool(&started.top, &started.bin, &started.command("run"));
            command.env("AWS_MAX_ATTEMPTS", "7");
            let ran = bounded(command, LIMIT);
            let (stdout, stderr) = (text(&ran.stdout), text(&ran.stderr));
            assert_eq!(ran.status.code(), Some(0), "{stdout}{stderr}");
            assert_eq!(stderr, "");
            assert_eq!(started.marks(), ["roles.json", "stop.json", "stopped.json"]);
            let calls = started.calls();
            assert_eq!(
                calls.first().map(String::as_str),
                Some("sts get-caller-identity")
            );
            let stop = calls
                .iter()
                .position(|call| call == "ec2 stop-instances")
                .expect("the stop request left");
            assert_eq!(
                calls
                    .iter()
                    .filter(|call| *call == "ec2 stop-instances")
                    .count(),
                1
            );
            let alarms_before = calls[..stop]
                .iter()
                .filter(|call| *call == "cloudwatch describe-alarms")
                .count();
            assert_eq!(alarms_before, 2, "{calls:?}");
            assert!(
                calls[stop..]
                    .iter()
                    .any(|call| call == "ec2 describe-instances"),
                "{calls:?}"
            );
            let read = |name: &str| {
                value(
                    &fs::read_to_string(started.evidence.join("injection").join(name))
                        .expect("the mark reads"),
                )
            };
            let stopped = object(read("stopped.json"));
            assert_eq!(stopped.get("request"), Some(&read("stop.json")));
            assert_eq!(
                stopped.get("state"),
                Some(&Value::String(Text::from("stopped")))
            );
            assert!(stdout.contains("restoration"), "{stdout}");
            let xfsz = 1u64 << (libc::SIGXFSZ - 1);
            assert!(
                !started.state.join("inherited").exists(),
                "a call's child held a descriptor of the evidence directory: {:?}",
                fs::read_to_string(started.state.join("inherited"))
            );
            for (words, ignored, attempts) in started.logged() {
                assert_ne!(
                    ignored & xfsz,
                    0,
                    "{words}: the child inherits SIGXFSZ ignored"
                );
                let stop = words.starts_with("ec2 stop-instances ");
                let expected = if stop { "1" } else { "7" };
                assert_eq!(attempts, expected, "{words}");
                let split: Vec<String> = words.split(' ').map(str::to_owned).collect();
                assert_eq!(after(&split, "--region"), ["us-west-2"], "{words}");
                if stop {
                    assert!(
                        words.starts_with("ec2 stop-instances --instance-ids i-h1 --region "),
                        "{words}"
                    );
                }
            }
        },
    );
}

/// A run started against a plane whose third guardrail alarm reads `ALARM` aborts at the first
/// alarm read, ahead of the stop: exit 1, `abort.json` beside `roles.json` with cause `guardrail`
/// and the alarm's text, GD-2's restoration steps printed, and no `ec2 stop-instances` in the call
/// log.
#[test]
fn a_started_run_aborts_on_a_guardrail_alarm_ahead_of_the_stop() {
    apart(
        module_path!(),
        "a_started_run_aborts_on_a_guardrail_alarm_ahead_of_the_stop",
        || {
            let started = Started::new("started-abort");
            started.alarm("gd2-guardrail-3");
            let ran = started.run(&started.top, &started.bin, &started.command("run"));
            let (stdout, stderr) = (text(&ran.stdout), text(&ran.stderr));
            assert_eq!(ran.status.code(), Some(1), "{stdout}{stderr}");
            assert_eq!(started.marks(), ["abort.json", "roles.json"]);
            let calls = started.calls();
            assert!(
                !calls.iter().any(|call| call == "ec2 stop-instances"),
                "{calls:?}"
            );
            assert_eq!(
                calls.last().map(String::as_str),
                Some("cloudwatch describe-alarms")
            );
            let abort = object(value(
                &fs::read_to_string(started.evidence.join("injection/abort.json"))
                    .expect("the mark reads"),
            ));
            assert_eq!(
                abort.get("cause"),
                Some(&Value::String(Text::from("guardrail")))
            );
            assert_eq!(
                abort.get("guardrail"),
                Some(&Value::String(Text::from(
                    "any replacement receipt written by the reconciler principal"
                )))
            );
            assert!(
                format!("{stdout}{stderr}").contains(&super::steps()),
                "{stdout}{stderr}"
            );
            let control = Started::new("started-abort-control");
            let ran = control.run(&control.top, &control.bin, &control.command("run"));
            assert_eq!(ran.status.code(), Some(0), "{ran:?}");
            assert!(
                control
                    .calls()
                    .iter()
                    .any(|call| call == "ec2 stop-instances"),
                "with no alarm planted the same run sends the stop: {:?}",
                control.calls()
            );
        },
    );
}

/// A SIGTERM that stands pending and blocked when the binary starts is delivered at the root's
/// first statement, where the handlers' registration unblocks it, and the record holds it: the run
/// raises it at its first read and ends with exit 2, nothing written and no call made. The same
/// start with no signal pending, the control, makes its calls and writes its marks.
#[test]
fn a_signal_delivered_at_the_roots_first_statement_is_recorded() {
    apart(
        module_path!(),
        "a_signal_delivered_at_the_roots_first_statement_is_recorded",
        || {
            let started = Started::new("started-signal");
            let mut command = started.tool(&started.top, &started.bin, &started.command("run"));
            // SAFETY: the closure runs in the child between fork and exec and calls only `sigemptyset`,
            // `sigaddset`, `pthread_sigmask` and `raise`, which are async-signal-safe, on a set it owns.
            unsafe {
                command.pre_exec(|| {
                    let mut set: libc::sigset_t = std::mem::zeroed();
                    libc::sigemptyset(&mut set);
                    libc::sigaddset(&mut set, libc::SIGTERM);
                    let masked = libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
                    if masked != 0 {
                        return Err(std::io::Error::from_raw_os_error(masked));
                    }
                    if libc::raise(libc::SIGTERM) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
            let ran = bounded(command, LIMIT);
            assert_eq!(ran.status.code(), Some(2), "{ran:?}");
            assert_eq!(
                text(&ran.stderr),
                "host-stop-controller: signal SIGTERM before any mark; nothing written\n"
            );
            assert_eq!(text(&ran.stdout), "");
            assert_eq!(started.calls(), Vec::<String>::new());
            assert_eq!(listing(&started.evidence), ["package.json"]);
            let control = Started::new("started-signal-control");
            let ran = control.run(&control.top, &control.bin, &control.command("run"));
            assert_eq!(ran.status.code(), Some(0), "{ran:?}");
            assert_ne!(control.calls(), Vec::<String>::new());
            assert_ne!(listing(&control.evidence), ["package.json"]);
        },
    );
}

/// With no `aws` on its `PATH`, the tool refuses `run` at its first step under a scratch top whose
/// catalog marks one GD-2 prerequisite blocked, and `restore` of a copy of the held fixture at the
/// caller check on the committed tree, each with exit 2 and nothing written. The control of the restore is the same
/// start with the stand-in on `PATH`, which writes the restoration; that of the run is the clean
/// started run, whose met catalog lets it write its marks.
#[test]
fn the_tool_without_aws_refuses_run_at_step_one_and_restore_at_the_caller_check() {
    apart(
        module_path!(),
        "the_tool_without_aws_refuses_run_at_step_one_and_restore_at_the_caller_check",
        || {
            let started = Started::new("started-no-aws");
            let empty = started.scratch.0.join("empty");
            fs::create_dir(&empty).expect("the empty directory is made");
            let held = tree().join("scripts/gameday-fixtures/held");
            fs::write(started.evidence.join("package.json"), package())
                .expect("the copy is written");
            let fixture = tree().join("scripts/host-stop-fixtures/operator.json");
            let args: [&Path; 7] = [
                Path::new("run"),
                Path::new("--operator"),
                &fixture,
                Path::new("--package"),
                &held.join("package.json"),
                Path::new("--evidence"),
                &started.evidence,
            ];
            let mut catalog = met();
            if let Some(Value::Array(prerequisites)) =
                gd2_mut(&mut catalog).get_mut("prerequisites")
                && let Some(Value::String(first)) = prerequisites.first_mut()
            {
                *first = Text::from(format!("{first}: {BLOCKS}"));
            } else {
                panic!("GD-2 lists a prerequisite");
            }
            let blocked = started.scratch.0.join("blocked");
            write_top(&blocked, &catalog);
            let ran = started.run(&blocked, &empty, &args);
            assert_eq!(ran.status.code(), Some(2), "{ran:?}");
            let stderr = text(&ran.stderr);
            assert!(
                stderr.starts_with(
                    "host-stop-controller: refused: GD-2's prerequisites are not all met"
                ) && stderr.ends_with("; nothing written\n"),
                "{stderr}"
            );
            assert_eq!(listing(&started.evidence), ["package.json"]);
            let copy = started.scratch.0.join("held");
            super::sealing::copy_tree(&held, &copy, &[]);
            for name in ["restoration.json", "collected.json"] {
                fs::remove_file(copy.join("injection").join(name)).expect("the mark is removed");
            }
            let mut o = value(&fs::read_to_string(&fixture).expect("the operator file reads"));
            set(
                &mut o,
                &["identity"],
                Value::String(Text::from("operator-role")),
            );
            let operator = write(&started.scratch, "held-operator.json", json(&o).as_bytes());
            let args: [&Path; 5] = [
                Path::new("restore"),
                Path::new("--operator"),
                &operator,
                Path::new("--evidence"),
                &copy,
            ];
            let ran = started.run(&tree(), &empty, &args);
            assert_eq!(ran.status.code(), Some(2), "{ran:?}");
            assert_eq!(
                text(&ran.stderr),
                "host-stop-controller: refused: the caller is unknown: sts get-caller-identity gave no \
         answer: no directory of PATH holds an executable aws; nothing written\n"
            );
            assert_eq!(
                listing(&copy.join("injection")),
                ["roles.json", "stop.json", "stopped.json", "watch.json"]
            );
            assert_eq!(started.calls(), Vec::<String>::new());
            fs::write(started.state.join("identity"), "operator-role").expect("the caller is set");
            fs::write(started.state.join("launched"), "1970-01-01T00:02:00Z")
                .expect("the launch is set");
            let ran = started.run(&tree(), &started.bin, &args);
            assert_eq!(ran.status.code(), Some(0), "{ran:?}");
            assert_eq!(
                listing(&copy.join("injection")),
                [
                    "restoration.json",
                    "roles.json",
                    "stop.json",
                    "stopped.json",
                    "watch.json"
                ],
                "with the stand-in on PATH the same restore writes its mark"
            );
            assert_eq!(
                started.calls(),
                [
                    "sts get-caller-identity",
                    "ec2 describe-instance-status",
                    "ec2 describe-instances"
                ]
            );
        },
    );
}

/// `seal` of a copy of the held fixture without `injection/collected.json`, started with the
/// stand-in on its `PATH`, writes the seal and prints its SHA-256, with exit 0 and no call logged;
/// the restore of the case above, the control, logs each call it makes through the same stand-in.
#[test]
fn a_started_seal_writes_the_mark_and_prints_its_digest() {
    apart(
        module_path!(),
        "a_started_seal_writes_the_mark_and_prints_its_digest",
        || {
            let started = Started::new("started-seal");
            let copy = started.unsealed();
            let fixture = tree().join("scripts/host-stop-fixtures/operator.json");
            let args: [&Path; 5] = [
                Path::new("seal"),
                Path::new("--operator"),
                &fixture,
                Path::new("--evidence"),
                &copy,
            ];
            let ran = started.run(&tree(), &started.bin, &args);
            let (stdout, stderr) = (text(&ran.stdout), text(&ran.stderr));
            assert_eq!(ran.status.code(), Some(0), "{stdout}{stderr}");
            assert_eq!(stderr, "");
            let seal = fs::read(copy.join("injection/collected.json")).expect("the seal stands");
            assert!(
                stdout.ends_with(&format!(
                    "; injection/collected.json sha256 {}\n",
                    hexdigest(&seal)
                )),
                "{stdout}"
            );
            assert!(
                stdout.starts_with("host-stop-controller: sealed 17 files at "),
                "{stdout}"
            );
            assert_eq!(started.calls(), Vec::<String>::new());
        },
    );
}

/// `seal` of a copy of the held fixture, started with `SIGXFSZ` unblocked at its default action
/// and a soft file size limit of 0, each set in the child between its fork and its exec, ends by
/// its own exit with the write's `EFBIG` on standard error and no seal: the root ignores
/// `SIGXFSZ`, so the write past the limit returns its error to the command, where the default
/// action would end the process by the signal. The control is the same seal of the same copy
/// without the limit, which writes the mark and exits 0.
#[test]
fn a_started_seal_past_the_file_size_limit_ends_with_the_write_s_error() {
    apart(
        module_path!(),
        "a_started_seal_past_the_file_size_limit_ends_with_the_write_s_error",
        || {
            let started = Started::new("started-seal-limit");
            let copy = started.unsealed();
            let seal = copy.join("injection/collected.json");
            let fixture = tree().join("scripts/host-stop-fixtures/operator.json");
            let args: [&Path; 5] = [
                Path::new("seal"),
                Path::new("--operator"),
                &fixture,
                Path::new("--evidence"),
                &copy,
            ];
            let mut limited = started.tool(&tree(), &started.bin, &args);
            // SAFETY: the closure runs in the child between fork and exec. `sigemptyset`,
            // `sigaddset` and `sigprocmask` are async-signal-safe, and `getrlimit` and `setrlimit`
            // are each a single system call in the C library that takes no lock and allocates
            // nothing. The closure writes its own locals, which all-zero bytes initialize validly,
            // and its error paths read `errno` alone.
            unsafe {
                limited.pre_exec(|| {
                    let mut set: libc::sigset_t = std::mem::zeroed();
                    let mut limit: libc::rlimit = std::mem::zeroed();
                    if libc::sigemptyset(&mut set) != 0
                        || libc::sigaddset(&mut set, libc::SIGXFSZ) != 0
                        || libc::sigprocmask(libc::SIG_UNBLOCK, &set, std::ptr::null_mut()) != 0
                        || libc::getrlimit(libc::RLIMIT_FSIZE, &mut limit) != 0
                    {
                        return Err(std::io::Error::last_os_error());
                    }
                    limit.rlim_cur = 0;
                    if libc::setrlimit(libc::RLIMIT_FSIZE, &limit) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
            let ran = bounded(limited, LIMIT);
            let (stdout, stderr) = (text(&ran.stdout), text(&ran.stderr));
            assert_eq!(
                ran.status.code(),
                Some(1),
                "{:?}: {stdout}{stderr}",
                ran.status
            );
            assert_eq!(stdout, "");
            let named = format!(
                "host-stop-controller: collected.json is unwritten: [Errno {}] ",
                libc::EFBIG
            );
            assert!(
                stderr.starts_with(&named) && stderr.ends_with('\n') && stderr.lines().count() == 1,
                "{stderr}"
            );
            assert!(!seal.exists(), "the limited seal wrote no mark");
            let ran = started.run(&tree(), &started.bin, &args);
            assert_eq!(ran.status.code(), Some(0), "{ran:?}");
            assert!(
                seal.is_file(),
                "without the limit the same seal writes its mark"
            );
        },
    );
}

#[test]
fn the_apart_variable_over_an_empty_directory_still_starts_the_child() {
    let id = case_id(
        module_path!(),
        "the_tool_without_aws_refuses_run_at_step_one_and_restore_at_the_caller_check",
    );
    let ran = without_token(&id, &[APART]);
    let stdout = ran.passed();
    assert!(
        stdout.contains(&format!("{RAN_APART}{id}\n")),
        "{}",
        ran.shown
    );
}

#[test]
fn the_role_variable_starts_a_stand_in_only_with_the_token_of_its_start() {
    role_needs_its_token(
        &case_id(module_path!(), "stand_in_aws"),
        &[ROLE],
        ROLE,
        "the stand-in counts the words",
    );
}
