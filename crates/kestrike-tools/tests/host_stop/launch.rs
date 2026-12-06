//! The launch of the `aws` child: its arguments and environment, the output text, a failed call's
//! sentence, the cut, a signal that ends the wait, and the search of the given `PATH`.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use kestrike_tools::host_stop::{
    AWS, Call, CallFailed, Delivered, Ended, Failure, Interrupted, Record, SLICE, Signal, launch,
    output,
};

use super::{Scratch, first_start, gone, no_marker, passed, start_window, starts, window};

/// The stand-in `aws`: it appends its process id to `$HOST_STOP_PID` and exits 99 where that write
/// fails. A successful write precedes the `case` dispatch on `$HOST_STOP_MODE`; `hang` installs its
/// signal trap before the write. It uses shell builtins and programs named by their absolute paths
/// alone, since its `PATH` holds its own directory alone.
pub(super) const STANDIN: &str = r#"#!/bin/sh
[ "$HOST_STOP_MODE" = hang ] && trap '' TERM INT HUP
echo $$ >> "$HOST_STOP_PID" || exit 99
case "$HOST_STOP_MODE" in
  echo)
    printf '%s|' "$(printf '[%s]' "$@")" "${AWS_MAX_ATTEMPTS-unset}" "${AWS_RETRY_MODE-unset}" "${AWS_PAGER-unset}" \
      "$AWS_CLI_AUTO_PROMPT" "$AWS_IGNORE_CONFIGURED_ENDPOINT_URLS" "${HOME-unset}" "$PATH" \
      "$(/usr/bin/readlink /proc/self/fd/0)"
    printf 'a\r\nb\rc\n' ;;
  fail)
    printf ' \n' >&2
    i=0
    while [ $i -lt 500 ]; do printf x >&2; i=$((i + 1)); done
    printf 'END\n\034 \n' >&2
    echo '{}'
    exit 254 ;;
  killed) printf 'dying\n' >&2; kill -KILL $$ ;;
  hang) exec /bin/sleep 5 ;;
  late) /bin/sleep 0.4; echo '{}' ;;
  gate) while [ ! -e "$HOST_STOP_PID.go" ]; do :; done; echo '{}' ;;
  invalid) printf '\377' ;;
  invalid-error) printf '\377' >&2; echo '{}' ;;
  invalid-failed) printf '\377'; exit 254 ;;
  flood|flood-failed)
    /usr/bin/head -c 262144 /dev/zero | /usr/bin/tr '\0' x >&2
    printf 'END\n' >&2
    echo '{}'
    [ "$HOST_STOP_MODE" = flood ] || exit 254 ;;
  flood-out)
    /usr/bin/head -c 262144 /dev/zero | /usr/bin/tr '\0' y
    printf 'refused\n' >&2
    exit 254 ;;
  wide)
    i=0
    while [ $i -lt 500 ]; do printf '\303\251' >&2; i=$((i + 1)); done
    printf 'a\r\nEND\n' >&2
    exit 254 ;;
  group) read -r stat < /proc/$$/stat; set -- $stat; printf '%s' "$5" ;;
  orphan) /bin/sleep 4 & echo $! > "$HOST_STOP_PID.orphan"; echo '{}' ;;
  status) exec /bin/cat /proc/self/status ;;
  shut) exec >&- 2>&-; /bin/sleep 0.3; exit 3 ;;
  shut-hang) exec >&- 2>&-; exec /bin/sleep 5 ;;
esac
"#;

/// A directory that holds the stand-in as `aws`, and the file it writes its process id to.
pub(super) struct Standin {
    pub(super) scratch: Scratch,
    pub(super) bin: PathBuf,
    pub(super) pid: PathBuf,
}

impl Standin {
    pub(super) fn new(label: &str) -> Self {
        let scratch = Scratch::new(label);
        let bin = scratch.dir("bin");
        assert!(
            !bin.as_os_str().as_encoded_bytes().contains(&b':'),
            "the stand-in's directory is one PATH entry"
        );
        executable(&bin.join(AWS), STANDIN);
        let pid = scratch.0.join("pid");
        Self { scratch, bin, pid }
    }

    /// The environment of a call in `mode`: the stand-in's directory as `PATH`, and the caller's own
    /// settings of the four variables the launch sets.
    pub(super) fn env(&self, mode: &str) -> Vec<(OsString, OsString)> {
        [
            ("PATH", self.bin.as_os_str()),
            ("HOST_STOP_MODE", mode.as_ref()),
            ("HOST_STOP_PID", self.pid.as_os_str()),
            ("AWS_PAGER", "less".as_ref()),
            ("AWS_CLI_AUTO_PROMPT", "on".as_ref()),
            ("AWS_RETRY_MODE", "legacy".as_ref()),
            ("AWS_IGNORE_CONFIGURED_ENDPOINT_URLS", "false".as_ref()),
        ]
        .into_iter()
        .map(|(name, value)| (OsString::from(name), value.to_owned()))
        .collect()
    }

    fn started(&self) -> Vec<u32> {
        starts(&self.pid)
    }
}

/// The child opens `path` for writing so children forked by other test threads cannot inherit its
/// writable descriptor, which would make `execve` of the stand-in fail with `ETXTBSY`.
fn executable(path: &Path, text: &str) {
    let mut writer = Command::new("/bin/sh")
        .args(["-c", r#"/bin/cat > "$1" && /bin/chmod 700 "$1""#, "sh"])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .expect("the writer starts");
    writer
        .stdin
        .take()
        .expect("the writer's input is piped")
        .write_all(text.as_bytes())
        .expect("the text reaches the writer");
    let status = writer.wait().expect("the writer ends");
    assert!(status.success(), "{} is written: {status}", path.display());
}

const IDENTITY: [&str; 2] = ["sts", "get-caller-identity"];

fn call<'a>(
    argv: &'a [&'a str],
    retry: bool,
    cut: Duration,
    env: &'a [(OsString, OsString)],
) -> Call<'a> {
    Call {
        argv,
        retry,
        cut,
        env,
    }
}

fn failed(ended: Result<String, Ended>) -> String {
    match ended {
        Err(Ended::Failed(failed)) => failed.to_string(),
        other => panic!("a failed call: {other:?}"),
    }
}

const ONE_OR_NONE: &str = "a cut call starts one child, whose id stands or was not yet written";

/// `cut_start` returns the id that one cut call added to `pids` behind the `earlier` ids, or `None`
/// where it added none. The stand-in writes its id before the `case` dispatch, so a call whose cut
/// killed the stand-in before that write adds none.
///
/// # Errors
///
/// `cut_start` returns the suffix of `pids` in `Err` when two or more ids follow `earlier`, and all
/// of `pids` when `pids` does not start with `earlier`.
fn cut_start(pids: &[u32], earlier: &[u32]) -> Result<Option<u32>, Vec<u32>> {
    match pids.strip_prefix(earlier) {
        Some([]) => Ok(None),
        Some(&[pid]) => Ok(Some(pid)),
        Some(more) => Err(more.to_vec()),
        None => Err(pids.to_vec()),
    }
}

/// Two ids behind the earlier ones are the record of a second start during one cut call:
/// `cut_start` returns them in `Err`, two equal ids included. It returns all of `pids` in `Err`
/// where `pids` starts with other ids than `earlier` or is shorter than `earlier`.
#[test]
fn the_count_behind_a_cut_admits_one_id_or_none_and_refuses_a_second() {
    assert_eq!(cut_start(&[], &[]), Ok(None));
    assert_eq!(cut_start(&[7], &[]), Ok(Some(7)));
    assert_eq!(cut_start(&[7], &[7]), Ok(None));
    assert_eq!(cut_start(&[7, 8], &[7]), Ok(Some(8)));
    assert_eq!(cut_start(&[7, 8], &[]), Err(vec![7, 8]));
    assert_eq!(cut_start(&[7, 7], &[]), Err(vec![7, 7]));
    assert_eq!(cut_start(&[7, 8, 9], &[7]), Err(vec![8, 9]));
    assert_eq!(cut_start(&[7, 8], &[8]), Err(vec![7, 8]));
    assert_eq!(cut_start(&[7], &[7, 8]), Err(vec![7]));
}

/// A stand-in whose `$HOST_STOP_PID` names a file in a missing directory exits 99 in the mode
/// `hang`, before reaching `exec /bin/sleep 5`. A failed write therefore ends the call with that
/// exit code.
#[test]
fn a_stand_in_that_cannot_record_its_id_exits_99() {
    let standin = Standin::new("launch-unrecorded");
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let mut env = standin.env("hang");
    env.retain(|(name, _)| name != "HOST_STOP_PID");
    let missing = standin.scratch.0.join("missing").join("pid");
    env.push((OsString::from("HOST_STOP_PID"), missing.into_os_string()));
    let message = failed(launch(
        &mut record,
        &call(&IDENTITY, true, Duration::from_secs(20), &env),
    ));
    assert!(
        message.starts_with("sts get-caller-identity exited 99: "),
        "{message}"
    );
    no_marker(&standin.pid);
}

/// The child gets the given arguments, then `--no-paginate --output json` and both CLI timeouts at the
/// cut in whole seconds rounded up and at least 1. It runs under the given environment and no other,
/// with the pager empty, the prompt off and the configured endpoints ignored; a call without retries
/// also sets one attempt in standard mode. Its standard input is `/dev/null`, and its output reads with
/// `\r\n` and `\r` as `\n`.
#[test]
fn the_child_runs_with_the_arguments_and_the_environment_given() {
    let standin = Standin::new("launch-echo");
    assert!(
        std::env::var_os("HOME").is_some(),
        "the test process has a HOME the child lacks"
    );
    let env = standin.env("echo");
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let argv = [
        "ec2",
        "stop-instances",
        "--instance-ids",
        "i-h1",
        "--note",
        "a b",
    ];
    let reply = launch(
        &mut record,
        &call(&argv, false, Duration::from_millis(7500), &env),
    )
    .expect("the stand-in answers");
    let bin = standin.bin.display();
    assert_eq!(
        reply,
        format!(
            "[ec2][stop-instances][--instance-ids][i-h1][--note][a b][--no-paginate][--output][json]\
             [--cli-read-timeout][8][--cli-connect-timeout][8]|1|standard||off|true|unset|{bin}|\
             /dev/null|a\nb\nc\n"
        )
    );
    assert_eq!(standin.started().len(), 1, "one call starts one child");
    let read = launch(
        &mut record,
        &call(&IDENTITY, true, Duration::from_secs(5), &env),
    )
    .expect("the stand-in answers");
    assert_eq!(
        read,
        format!(
            "[sts][get-caller-identity][--no-paginate][--output][json][--cli-read-timeout][5]\
             [--cli-connect-timeout][5]|unset|legacy||off|true|unset|{bin}|/dev/null|a\nb\nc\n"
        ),
        "a call with retries keeps the caller's retry mode"
    );
    assert_eq!(standin.started().len(), 2, "one call starts one child");
}

/// A child that exits other than 0 is a failed call that names the first two arguments, the exit code
/// and the last 400 characters of its standard error with Python's whitespace stripped; a child a
/// signal ended has the signal's number negated as its code.
#[test]
fn a_child_that_exits_other_than_0_is_a_failed_call_with_its_code() {
    let standin = Standin::new("launch-fail");
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let env = standin.env("fail");
    let message = failed(launch(
        &mut record,
        &call(&IDENTITY, true, Duration::from_secs(5), &env),
    ));
    assert_eq!(
        message,
        format!("sts get-caller-identity exited 254: {}END", "x".repeat(397))
    );
    let env = standin.env("killed");
    let argv = ["ec2", "describe-instances", "--instance-ids", "i-h1"];
    let message = failed(launch(
        &mut record,
        &call(&argv, true, Duration::from_secs(5), &env),
    ));
    assert_eq!(message, "ec2 describe-instances exited -9: dying");
    let env = standin.env("fail");
    let stop = ["ec2", "stop-instances", "--instance-ids", "i-h1"];
    let message = failed(launch(
        &mut record,
        &call(&stop, false, Duration::from_secs(5), &env),
    ));
    assert_eq!(
        message,
        format!("ec2 stop-instances exited 254: {}END", "x".repeat(397))
    );
    let pids = standin.started();
    assert_eq!(pids.len(), 3, "one call starts one child");
    assert!(pids.iter().all(|&pid| gone(pid)));
}

/// The test requires `launch` to report a timeout at or after 1.1 s and before 4 s have elapsed
/// since the start; the sleeper runs 5 s. The stand-in records its PID and then replaces itself with
/// the sleeper, so a recorded PID names the process that holds both output pipes, and that process
/// is gone when the call returns. The test accepts zero or one PID because the timeout can kill the
/// stand-in before it records its PID.
#[test]
fn a_child_past_its_cut_is_killed_and_reaped() {
    let standin = Standin::new("launch-cut");
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let env = standin.env("hang");
    let cut = Duration::from_millis(1100);
    let start = Instant::now();
    let message = failed(launch(&mut record, &call(&IDENTITY, true, cut, &env)));
    let elapsed = start.elapsed();
    assert_eq!(
        message,
        "sts get-caller-identity gave no answer: timed out after 1.1s"
    );
    assert!(
        elapsed >= cut && elapsed < Duration::from_secs(4),
        "{elapsed:?}"
    );
    let pid = cut_start(&standin.started(), &[]).expect(ONE_OR_NONE);
    assert!(pid.is_none_or(gone), "{pid:?} is killed and reaped");
}

/// The cut counts until both output pipes close: a child that exits while a process it started holds
/// its standard output is cut there, and the call returns a failed call.
#[test]
fn a_child_whose_output_stays_open_is_cut() {
    let standin = Standin::new("launch-orphan");
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let env = standin.env("orphan");
    let cut = Duration::from_millis(1100);
    let start = Instant::now();
    let message = failed(launch(&mut record, &call(&IDENTITY, true, cut, &env)));
    let elapsed = start.elapsed();
    assert_eq!(
        message,
        "sts get-caller-identity gave no answer: timed out after 1.1s"
    );
    assert!(elapsed >= cut, "the call waits to its cut");
    assert!(
        elapsed < Duration::from_secs(2),
        "the call ends at its cut, not at the output's close: {elapsed:?}"
    );
    assert_eq!(standin.started().len(), 1, "one call starts one child");
    let orphan = fs::read_to_string(standin.pid.with_extension("orphan"))
        .expect("the stand-in names its descendant");
    let status = Command::new("/bin/kill")
        .args(["-KILL", orphan.trim()])
        .status()
        .expect("kill starts");
    assert!(status.success(), "the descendant is ended");
}

/// `launch` reports `sts get-caller-identity gave no answer: timed out after 200ms`, at or after
/// 200 ms, for a stand-in configured to reply after 400 ms. The test accepts zero or one PID because
/// the timeout can kill the stand-in before it records its PID. A recorded PID names a process that
/// is gone when the call returns.
#[test]
fn a_child_that_answers_after_its_cut_gives_no_answer() {
    let standin = Standin::new("launch-late");
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let env = standin.env("late");
    let cut = Duration::from_millis(200);
    let start = Instant::now();
    let message = failed(launch(&mut record, &call(&IDENTITY, true, cut, &env)));
    let elapsed = start.elapsed();
    assert_eq!(
        message,
        "sts get-caller-identity gave no answer: timed out after 200ms"
    );
    assert!(elapsed >= cut, "the call waits to its cut: {elapsed:?}");
    let pid = cut_start(&standin.started(), &[]).expect(ONE_OR_NONE);
    assert!(pid.is_none_or(gone), "{pid:?} is reaped");
}

/// Two closed output pipes are no answer while the child runs. The first stand-in closes both,
/// sleeps 0.3 s and exits 3: the call fails with that code and records one PID, and that process is
/// gone when the call returns. The second stand-in closes both outputs and keeps running if it
/// reaches that step before the timeout: the call reports
/// `sts get-caller-identity gave no answer: timed out after 300ms` after at least 300 ms, and the
/// test fails if elapsed time reaches 4 s; the sleeper runs 5 s. The test permits at most one new
/// PID: the timeout can kill the stand-in before it writes its PID or closes its outputs. A second
/// recorded PID names a process that is gone when the call returns.
#[test]
fn a_child_that_closes_both_outputs_answers_at_its_exit_or_is_cut() {
    let standin = Standin::new("launch-shut");
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let env = standin.env("shut");
    let message = failed(launch(
        &mut record,
        &call(&IDENTITY, true, Duration::from_secs(20), &env),
    ));
    assert_eq!(message, "sts get-caller-identity exited 3: ");
    let first = standin.started();
    assert_eq!(first.len(), 1, "one call starts one child");
    assert!(first.iter().all(|&pid| gone(pid)), "{first:?} is reaped");
    let env = standin.env("shut-hang");
    let cut = Duration::from_millis(300);
    let start = Instant::now();
    let message = failed(launch(&mut record, &call(&IDENTITY, true, cut, &env)));
    let elapsed = start.elapsed();
    assert_eq!(
        message,
        "sts get-caller-identity gave no answer: timed out after 300ms"
    );
    assert!(
        elapsed >= cut && elapsed < Duration::from_secs(4),
        "{elapsed:?}"
    );
    let second = cut_start(&standin.started(), &first).expect(ONE_OR_NONE);
    assert!(second.is_none_or(gone), "{second:?} is killed and reaped");
}

/// A signal delivered to an armed record ends the wait at the next slice: the child gets SIGKILL and is
/// reaped, the call returns the signal, and the record is disarmed.
#[test]
fn a_signal_that_may_raise_ends_the_wait() {
    let standin = Standin::new("launch-signal");
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    record.arm();
    let env = standin.env("hang");
    let (ended, after, pid) = thread::scope(|scope| {
        let signaled = scope.spawn(|| {
            let pid = first_start(&standin.pid);
            let at = Instant::now();
            delivered.deliver(Signal::Terminate);
            (at, pid)
        });
        let ended = launch(
            &mut record,
            &call(&IDENTITY, true, Duration::from_secs(60), &env),
        );
        let returned = Instant::now();
        let (at, pid) = signaled.join().expect("the thread ends");
        (ended, returned - at, pid)
    });
    assert_eq!(
        ended,
        Err(Ended::Interrupted(Interrupted(Signal::Terminate)))
    );
    assert!(after < SLICE + Duration::from_secs(1), "{after:?}");
    assert!(gone(pid), "the child {pid} is killed and reaped");
    assert_eq!(standin.started(), [pid], "one call starts one child");
    assert!(!record.is_armed());
    assert_eq!(record.pending(), None);
    assert_eq!(standin.started().len(), 1, "one call starts one child");
}

/// A signal that may raise before the call raises at once and starts no process; a signal the record
/// keeps waiting, unarmed, leaves the call to its answer.
#[test]
fn a_signal_before_the_call_starts_no_process_and_an_unarmed_one_waits() {
    let standin = Standin::new("launch-before");
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    delivered.deliver(Signal::Hangup);
    let env = standin.env("echo");
    let reply = launch(
        &mut record,
        &call(&IDENTITY, true, Duration::from_secs(5), &env),
    );
    assert!(reply.is_ok(), "{reply:?}");
    assert_eq!(record.pending(), Some(Signal::Hangup));
    assert_eq!(standin.started().len(), 1, "one call starts one child");
    fs::remove_file(&standin.pid).expect("the stand-in ran");
    record.arm();
    let ended = launch(
        &mut record,
        &call(&IDENTITY, true, Duration::from_secs(5), &env),
    );
    assert_eq!(ended, Err(Ended::Interrupted(Interrupted(Signal::Hangup))));
    no_marker(&standin.pid);
}

/// `aws` is found on the given `PATH` alone, in order, as an executable regular file. With none there,
/// or with no `PATH`, the call fails and starts no process, though another `aws` stands elsewhere.
#[test]
fn no_aws_on_the_path_starts_no_process() {
    let standin = Standin::new("launch-path");
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let empty = standin.scratch.dir("empty");
    let plain = standin.scratch.dir("plain");
    fs::write(plain.join(AWS), STANDIN).expect("written");
    fs::set_permissions(plain.join(AWS), fs::Permissions::from_mode(0o600))
        .expect("the mode is set");
    let named = standin.scratch.dir("named");
    fs::create_dir(named.join(AWS)).expect("a directory named aws");
    let linked = standin.scratch.dir("linked");
    symlink(standin.bin.join(AWS), linked.join(AWS)).expect("the link is made");
    let joined = |dirs: &[&Path]| {
        OsString::from(
            dirs.iter()
                .map(|dir| dir.display().to_string())
                .collect::<Vec<_>>()
                .join(":"),
        )
    };
    let with_path = |paths: &[OsString]| {
        let mut env = standin.env("echo");
        env.retain(|(name, _)| name != "PATH");
        env.extend(
            paths
                .iter()
                .map(|path| (OsString::from("PATH"), path.clone())),
        );
        env
    };
    for paths in [
        vec![joined(&[&empty])],
        vec![joined(&[&plain, &named])],
        vec![],
        vec![joined(&[&empty]), joined(&[&standin.bin])],
    ] {
        let env = with_path(&paths);
        let message = failed(launch(
            &mut record,
            &call(&IDENTITY, true, Duration::from_secs(5), &env),
        ));
        assert_eq!(
            message,
            "sts get-caller-identity gave no answer: no directory of PATH holds an executable aws",
            "{paths:?}"
        );
        no_marker(&standin.pid);
    }
    for paths in [
        vec![joined(&[&standin.bin]), joined(&[&empty])],
        vec![joined(&[&empty, &plain, &named, &standin.bin])],
        vec![joined(&[&linked])],
    ] {
        let env = with_path(&paths);
        let reply = launch(
            &mut record,
            &call(&IDENTITY, true, Duration::from_secs(5), &env),
        )
        .unwrap_or_else(|ended| panic!("{paths:?}: {ended:?}"));
        let first = paths[0].to_str().expect("a UTF-8 PATH");
        assert!(
            reply.contains(&format!("|{first}|/dev/null|")),
            "the child gets the first PATH: {reply}"
        );
    }
    assert_eq!(standin.started().len(), 3, "one call starts one child");
}

#[test]
fn an_aws_the_kernel_refuses_is_a_failed_start() {
    let standin = Standin::new("launch-exec");
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    for (dir, text, reason) in [
        (
            "format",
            "echo $$ >> \"$HOST_STOP_PID\"\n",
            "Exec format error (os error 8)",
        ),
        (
            "interpreter",
            "#!/nonexistent/sh\necho $$ >> \"$HOST_STOP_PID\"\n",
            "No such file or directory (os error 2)",
        ),
    ] {
        let bin = standin.scratch.dir(dir);
        executable(&bin.join(AWS), text);
        let mut env = standin.env("echo");
        env.retain(|(name, _)| name != "PATH");
        env.push((OsString::from("PATH"), bin.into_os_string()));
        let message = failed(launch(
            &mut record,
            &call(&IDENTITY, true, Duration::from_secs(5), &env),
        ));
        assert_eq!(
            message,
            format!("sts get-caller-identity gave no answer: {reason}"),
            "{dir}"
        );
    }
    no_marker(&standin.pid);
}

#[test]
fn the_first_entry_of_a_name_counts_and_a_name_with_equals_is_refused() {
    let standin = Standin::new("launch-names");
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let mut env = standin.env("echo");
    env.push((OsString::from("HOME"), OsString::from("/first")));
    env.push((OsString::from("HOME"), OsString::from("/second")));
    env.push((OsString::from("HOST_STOP_MODE"), OsString::from("fail")));
    let reply = launch(
        &mut record,
        &call(&IDENTITY, true, Duration::from_secs(5), &env),
    )
    .expect("the stand-in answers in the first mode given");
    assert!(reply.contains("|/first|"), "{reply}");
    let mut env = standin.env("echo");
    env.push((OsString::from("A=B"), OsString::from("c")));
    let message = failed(launch(
        &mut record,
        &call(&IDENTITY, true, Duration::from_secs(5), &env),
    ));
    assert_eq!(
        message,
        "sts get-caller-identity gave no answer: illegal environment variable name"
    );
    assert_eq!(
        standin.started().len(),
        1,
        "the refused call starts nothing"
    );
}

/// Both outputs are read at once: a child that writes 256 KiB to standard error before its reply
/// answers, and when it fails, its call keeps the last 400 characters of that text; a child that
/// writes 256 KiB to standard output before its error text fails with that text.
#[test]
fn a_child_that_floods_standard_error_still_answers() {
    let standin = Standin::new("launch-flood");
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let env = standin.env("flood");
    let reply = launch(
        &mut record,
        &call(&IDENTITY, true, Duration::from_secs(20), &env),
    );
    assert_eq!(reply, Ok("{}\n".to_owned()));
    let env = standin.env("flood-failed");
    let message = failed(launch(
        &mut record,
        &call(&IDENTITY, true, Duration::from_secs(20), &env),
    ));
    assert_eq!(
        message,
        format!("sts get-caller-identity exited 254: {}END", "x".repeat(397))
    );
    let env = standin.env("flood-out");
    let message = failed(launch(
        &mut record,
        &call(&IDENTITY, true, Duration::from_secs(20), &env),
    ));
    assert_eq!(message, "sts get-caller-identity exited 254: refused");
    assert_eq!(standin.started().len(), 3, "one call starts one child");
}

/// Both outputs decode as UTF-8 before the exit code is read: standard error other than UTF-8 fails
/// a call that exited 0, and standard output other than UTF-8 makes a call that exited 254 give no
/// answer.
#[test]
fn either_output_other_than_utf8_gives_no_answer_whatever_the_code() {
    let standin = Standin::new("launch-utf8");
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    for mode in ["invalid", "invalid-error", "invalid-failed"] {
        let env = standin.env(mode);
        let message = failed(launch(
            &mut record,
            &call(&IDENTITY, true, Duration::from_secs(5), &env),
        ));
        assert!(
            message.starts_with("sts get-caller-identity gave no answer: "),
            "{mode}: {message}"
        );
    }
    assert_eq!(standin.started().len(), 3, "one call starts one child");
}

/// The tail of a failed call counts characters of the decoded text, whose `\r\n` reads as `\n`.
#[test]
fn the_tail_of_a_failed_call_counts_characters_after_newline_translation() {
    let standin = Standin::new("launch-wide");
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let env = standin.env("wide");
    let message = failed(launch(
        &mut record,
        &call(&IDENTITY, true, Duration::from_secs(5), &env),
    ));
    let text = format!("{}a\nEND", "\u{e9}".repeat(500));
    let tail: String = text.chars().skip(text.chars().count() - 400).collect();
    assert_eq!(
        message,
        format!("sts get-caller-identity exited 254: {tail}")
    );
    assert_eq!(standin.started().len(), 1, "one call starts one child");
}

/// The child stays in the tool's process group.
#[test]
fn the_child_stays_in_the_process_group_of_the_tool() {
    let standin = Standin::new("launch-group");
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let env = standin.env("group");
    let group = launch(
        &mut record,
        &call(&IDENTITY, true, Duration::from_secs(5), &env),
    )
    .expect("the stand-in answers");
    let own = fs::read_to_string("/proc/self/stat").expect("the status reads");
    let after = own.rsplit_once(") ").expect("a stat line").1;
    let own_group = after.split(' ').nth(2).expect("the process group");
    assert_eq!(group, own_group);
    assert_eq!(standin.started().len(), 1, "one call starts one child");
}

/// A test's seam builds a failed call through the public constructors: the two words are the first two
/// arguments, or the one there is, and an exited call keeps the last 400 characters of its stripped
/// standard error.
#[test]
fn a_failed_call_builds_from_its_parts() {
    let cut = CallFailed::no_answer(&IDENTITY, "timed out after 5 seconds");
    assert_eq!(
        cut.to_string(),
        "sts get-caller-identity gave no answer: timed out after 5 seconds"
    );
    assert_eq!(cut.what(), "sts get-caller-identity");
    let stderr = format!(" \n{}\t", "y".repeat(450));
    let exited = CallFailed::exited(
        &["ec2", "stop-instances", "--instance-ids", "i-1"],
        254,
        &stderr,
    );
    assert_eq!(exited.what(), "ec2 stop-instances");
    assert_eq!(
        exited.failure(),
        &Failure::Exited {
            code: 254,
            tail: "y".repeat(400)
        }
    );
    assert_eq!(CallFailed::no_answer(&["sts"], "x").what(), "sts");
}

/// A signal delivered while the child still runs raises even when the child has exited by the wait's
/// next turn: the wait reads the record after it sees the child's end.
#[test]
fn a_signal_before_the_child_ends_raises_in_place_of_its_answer() {
    let standin = Standin::new("launch-gate");
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    record.arm();
    let env = standin.env("gate");
    let ended = thread::scope(|scope| {
        scope.spawn(|| {
            first_start(&standin.pid);
            delivered.deliver(Signal::Terminate);
            fs::write(standin.pid.with_extension("go"), b"").expect("the gate opens");
        });
        launch(
            &mut record,
            &call(&IDENTITY, true, Duration::from_secs(30), &env),
        )
    });
    assert_eq!(
        ended,
        Err(Ended::Interrupted(Interrupted(Signal::Terminate)))
    );
    assert!(!record.is_armed());
    assert_eq!(record.pending(), None);
    assert_eq!(standin.started().len(), 1, "one call starts one child");
}

const EMPTY_CASE: &str = "host_stop::launch::an_empty_path_entry_names_the_working_directory";

#[test]
fn an_empty_path_entry_names_the_working_directory() {
    if let Some((_, place)) = window() {
        let bin = place.as_path();
        let pid = bin
            .parent()
            .expect("the stand-in's directory has a parent")
            .join("pid");
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        for path in ["", ":/nonexistent"] {
            let env: Vec<(OsString, OsString)> = [
                ("PATH", OsString::from(path)),
                ("HOST_STOP_MODE", OsString::from("echo")),
                ("HOST_STOP_PID", pid.clone().into_os_string()),
            ]
            .into_iter()
            .map(|(name, value)| (OsString::from(name), value))
            .collect();
            let reply = launch(
                &mut record,
                &call(&IDENTITY, true, Duration::from_secs(5), &env),
            )
            .unwrap_or_else(|ended| panic!("{path:?}: {ended:?}"));
            assert!(reply.contains(&format!("|{path}|/dev/null|")), "{reply}");
        }
        assert_eq!(starts(&pid).len(), 2, "one call starts one child");
        return;
    }
    let standin = Standin::new("launch-empty");
    let output = start_window(
        EMPTY_CASE,
        "empty",
        &standin.bin,
        "cd \"$HOST_STOP_PLACE\" &&",
    )
    .output()
    .expect("the window starts");
    passed("empty", &output);
    assert_eq!(standin.started().len(), 2, "the window ran its calls");
}

/// `writer` writes blocks of 64 KiB until a write fails and sends that failure, so it outlasts a pipe
/// of any capacity.
fn writer(mut writer: io::PipeWriter) -> mpsc::Receiver<io::Error> {
    let (done, written) = mpsc::channel();
    thread::spawn(move || {
        let block = vec![0; 1 << 16];
        let ended = loop {
            if let Err(error) = writer.write_all(&block) {
                break error;
            }
        };
        let _ = done.send(ended);
    });
    written
}

fn piped(program: &str, args: &[&OsStr], stdin: io::PipeReader) -> Command {
    let mut command = Command::new(program);
    command.args(args).stdin(stdin);
    command
}

#[test]
fn a_writer_to_a_child_that_never_reads_sees_its_pipe_broken_at_the_limit() {
    let store = Delivered::new();
    let mut record = Record::new(&store);
    let (reader, sender) = io::pipe().expect("the pipe is made");
    let written = writer(sender);
    let command = piped("/usr/bin/sleep", &[OsStr::new("30")], reader);
    let ended = output(
        &mut record,
        command,
        &["judge", "run"],
        Duration::from_millis(300),
    );
    let Err(Ended::Failed(failed)) = ended else {
        panic!("the child ended with {ended:?}");
    };
    assert_eq!(failed.what(), "judge run");
    let cut = matches!(
        failed.failure(),
        Failure::NoAnswer(reason) if reason.starts_with("timed out after")
    );
    assert!(cut, "{failed}");
    let ended = written
        .recv_timeout(Duration::from_secs(20))
        .expect("the writer's end closes once the child is reaped");
    assert_eq!(ended.kind(), io::ErrorKind::BrokenPipe);

    let scratch = Scratch::new("launch-gate");
    let gate = scratch.0.join("gate");
    let (reader, mut sender) = io::pipe().expect("the pipe is made");
    sender
        .write_all(b"token\n")
        .expect("the line is queued in the pipe");
    let written = writer(sender);
    let held = r#"read line; exec 0<&-; while [ ! -e "$1" ]; do /usr/bin/sleep 0.05; done; printf 'released %s' "$line""#;
    let command = piped(
        "/bin/sh",
        &[
            OsStr::new("-c"),
            OsStr::new(held),
            OsStr::new("sh"),
            gate.as_os_str(),
        ],
        reader,
    );
    let (broke, ended) = thread::scope(|scope| {
        let call = scope.spawn(|| {
            output(
                &mut record,
                command,
                &["judge", "run"],
                Duration::from_secs(60),
            )
        });
        let broke = written.recv_timeout(Duration::from_secs(10));
        fs::write(&gate, b"").expect("the gate opens");
        (broke, call.join().expect("the call returns"))
    });
    assert_eq!(
        broke.map(|ended| ended.kind()),
        Ok(io::ErrorKind::BrokenPipe),
        "the pipe broke when the child closed its input, while the child was held"
    );
    assert_eq!(
        ended,
        Ok("released token".to_owned()),
        "the child read the line it was given on its standard input"
    );
}

const OUTPUT_CHLD_CASE: &str =
    "host_stop::launch::output_refuses_an_ignored_sigchld_before_it_starts_the_command";

/// In a process started with SIGCHLD ignored, `output` refuses before it starts its command: a command
/// that would make a marker makes none, and a program that does not exist gives the SIGCHLD reason, not
/// the spawn's error. Under the default disposition the same command makes the marker.
#[test]
fn output_refuses_an_ignored_sigchld_before_it_starts_the_command() {
    let marked = |place: &Path| {
        let marker = place.join("marker");
        let mut command = Command::new("/usr/bin/touch");
        command.arg(&marker);
        let store = Delivered::new();
        let mut record = Record::new(&store);
        let ended = output(&mut record, command, &["touch"], Duration::from_secs(20));
        (ended, marker.exists())
    };
    if let Some((role, place)) = window() {
        assert_eq!(role, "output-chld");
        let status = fs::read_to_string("/proc/self/status").expect("the status reads");
        let ignored = status
            .lines()
            .find_map(|line| line.strip_prefix("SigIgn:"))
            .map(|mask| u64::from_str_radix(mask.trim(), 16).expect("a hexadecimal mask"))
            .expect("the status names the ignored signals");
        assert_ne!(
            ignored & (1 << (libc::SIGCHLD - 1)),
            0,
            "the window starts with SIGCHLD ignored"
        );
        let (ended, made) = marked(&place);
        let Err(Ended::Failed(failed)) = ended else {
            panic!("an ignored SIGCHLD refuses the command: {ended:?}");
        };
        assert_eq!(
            failed.to_string(),
            "touch gave no answer: SIGCHLD is ignored, so the child's exit cannot be read"
        );
        assert!(!made, "the command made no marker");
        let store = Delivered::new();
        let mut record = Record::new(&store);
        let absent = Command::new(place.join("absent"));
        let ended = output(&mut record, absent, &["absent"], Duration::from_secs(20));
        let Err(Ended::Failed(failed)) = ended else {
            panic!("an ignored SIGCHLD refuses the command: {ended:?}");
        };
        assert_eq!(
            failed.to_string(),
            "absent gave no answer: SIGCHLD is ignored, so the child's exit cannot be read"
        );
        return;
    }
    let control = Scratch::new("launch-output-default");
    let (ended, made) = marked(&control.0);
    assert_eq!(ended, Ok(String::new()));
    assert!(
        made,
        "under the default disposition the command makes its marker"
    );
    let scratch = Scratch::new("launch-output-chld");
    let output = super::start_window_with(
        OUTPUT_CHLD_CASE,
        "output-chld",
        &scratch.0,
        "",
        &["--ignore-signal=CHLD"],
    )
    .output()
    .expect("the window starts");
    passed("output-chld", &output);
}

const NOCLDWAIT_CASE: &str = "host_stop::launch::a_sigchld_action_with_sa_nocldwait_refuses_a_call_and_a_command_before_either_starts";

/// In a process whose SIGCHLD has its default action with `SA_NOCLDWAIT`, where the kernel reaps each
/// child as it ends, `launch` and `output` each refuse before a child starts and name the flag: the
/// stand-in writes no process ID and the command makes no marker. In a window without the flag the
/// stand-in answers and the command makes its marker.
#[test]
fn a_sigchld_action_with_sa_nocldwait_refuses_a_call_and_a_command_before_either_starts() {
    if let Some((role, place)) = window() {
        let flagged = role == "nocldwait";
        let standin = Standin::new("launch-nocldwait-window");
        let env = standin.env("echo");
        let marker = place.join("marker");
        let mut touch = Command::new("/usr/bin/touch");
        touch.arg(&marker);
        if flagged {
            crate::fis_support::window::nocldwait();
        }
        let store = Delivered::new();
        let mut record = Record::new(&store);
        let called = launch(
            &mut record,
            &call(&IDENTITY, true, Duration::from_secs(20), &env),
        );
        let touched = output(&mut record, touch, &["touch"], Duration::from_secs(20));
        if flagged {
            assert_eq!(
                failed(called),
                "sts get-caller-identity gave no answer: SIGCHLD carries SA_NOCLDWAIT, so the child's exit cannot be read"
            );
            assert_eq!(
                failed(touched),
                "touch gave no answer: SIGCHLD carries SA_NOCLDWAIT, so the child's exit cannot be read"
            );
            assert!(!standin.pid.exists(), "no stand-in started");
            assert!(!marker.exists(), "the command made no marker");
        } else {
            assert!(called.is_ok(), "the stand-in answers: {called:?}");
            assert_eq!(touched, Ok(String::new()));
            assert_eq!(standin.started().len(), 1, "the stand-in started once");
            assert!(marker.exists(), "the command made its marker");
        }
        return;
    }
    for window in ["nocldwait", "waitable"] {
        let scratch = Scratch::new("launch-nocldwait");
        let output = super::start_window_with(
            NOCLDWAIT_CASE,
            window,
            &scratch.0,
            "",
            &["--default-signal=CHLD"],
        )
        .output()
        .expect("the window starts");
        passed(window, &output);
    }
}

const READERS_CASE: &str = "host_stop::launch::a_call_cut_or_interrupted_while_a_descendant_holds_its_streams_leaves_no_reader_and_no_pipe_end";

/// The readers', closed-streams and descriptor-limit cases share this per-window timeout. The raised
/// and inherited arms' calls have a cut of 60 s, the descriptor-limit window's two calls one of 20 s
/// and the other calls one of 5 s. Each of a window's waits of its own ends within 10 s, but for
/// the descriptor-limit window's waits for its `/bin/true` probes, which have no bound. So a window
/// that passes this limit holds a call or a probe that does not return, or stood suspended for part
/// of that time.
const READERS_LIMIT: Duration = Duration::from_secs(120);

/// The command of the readers' case starts a holder on both of its output streams and exits. The
/// holder publishes its stat record at `$1` and reads one line from the FIFO `$1.gate`. A failed read
/// or a `line` value other than `go` makes the holder exit 9. `read` strips leading and trailing IFS
/// whitespace. Otherwise, the holder writes one line to its standard output with SIGPIPE ignored: it
/// makes `$1.wrote` when the write succeeds and `$1.met` when it fails.
const HOLDER: &str = r#"/bin/sh -c 'trap "" PIPE
read -r stat < /proc/$$/stat
printf "%s\n" "$stat" > "$1.tmp" && /bin/mv "$1.tmp" "$1" || exit 9
read -r line < "$1.gate" && [ "$line" = go ] || exit 9
if echo x; then : > "$1.wrote"; else : > "$1.met"; fi' sh "$1" &
exit 0
"#;

fn entries(directory: &str) -> usize {
    fs::read_dir(directory)
        .unwrap_or_else(|error| panic!("{directory}: {error}"))
        .count()
}

/// `read_ends` lists the status flags of each read end of a pipe among this process's descriptors:
/// of the pipe whose `/proc` link reads `pipe`, or of every pipe where `pipe` is `None`.
fn read_ends(pipe: Option<&Path>) -> Vec<i32> {
    let flags = |entry: fs::DirEntry| {
        let to = fs::read_link(entry.path()).ok()?;
        let named = match pipe {
            Some(pipe) => to == pipe,
            None => to.to_string_lossy().starts_with("pipe:"),
        };
        let info = fs::read_to_string(Path::new("/proc/self/fdinfo").join(entry.file_name()));
        let info = info.ok()?;
        let flags = info.lines().find_map(|line| line.strip_prefix("flags:"))?;
        let flags = i32::from_str_radix(flags.trim(), 8).ok()?;
        (named && flags & libc::O_ACCMODE == libc::O_RDONLY).then_some(flags)
    };
    fs::read_dir("/proc/self/fd")
        .expect("the descriptors list")
        .flatten()
        .filter_map(flags)
        .collect()
}

/// A call that ends at its cut, or at a raised signal, while a descendant of its child holds both
/// output streams returns with as many open descriptors in this process as before the call, beside
/// the pidfd the case opened on the holder, and the thread count returns to its value before the
/// call. The holder runs on, and its first write behind the return fails. Each arm runs in a process
/// of its own, a subreaper, which collects the holder. The raised arm delivers its signal once the
/// counts show the watcher, the two readers, their two read ends, the cancel pipe and the pidfd,
/// each count against its value before the call, and once this process holds one read end of each
/// pipe behind the holder's two output streams, with `O_NONBLOCK` set. Waiting for that state ensures
/// the test interrupts active readers. The inherited arm is the raised arm in a window that starts
/// with a non-blocking read end of another pipe among its descriptors. The holder waits for a gate
/// that the window releases behind the call's return, so the case starts each window as the leader
/// of a process group and kills that group where the window runs past [`READERS_LIMIT`]. The cut
/// arm's 5 s is a wall-clock margin: the command must start its holder inside it.
#[test]
fn a_call_cut_or_interrupted_while_a_descendant_holds_its_streams_leaves_no_reader_and_no_pipe_end()
{
    use crate::chaos_receipt_replay::{Gate, Killed, adopting};
    use crate::pre_push_checks::push::waited;
    use crate::process_support::{Pinned, records};
    let Some((role, place)) = window() else {
        for window in ["cut", "raised", "inherited"] {
            let scratch = Scratch::new("launch-readers");
            let mut command = start_window(READERS_CASE, window, &scratch.0, "");
            let pipe = (window == "inherited").then(|| io::pipe().expect("a pipe opens"));
            if let Some((inherited, _)) = &pipe {
                let end = std::os::fd::AsRawFd::as_raw_fd(inherited);
                // SAFETY: between fork and `execve`, the closure calls the async-signal-safe
                // `fcntl` on a descriptor this loop's turn holds open across the window's start.
                // `O_NONBLOCK` is a flag of the open file description, which the case's own read
                // end shares; the close-on-exec flag it clears is the window's descriptor's alone.
                unsafe {
                    std::os::unix::process::CommandExt::pre_exec(&mut command, move || {
                        let set = libc::fcntl(end, libc::F_SETFL, libc::O_NONBLOCK) == 0
                            && libc::fcntl(end, libc::F_SETFD, 0) == 0;
                        set.then_some(()).ok_or_else(io::Error::last_os_error)
                    });
                }
            }
            passed(window, &crate::restart::bounded(command, READERS_LIMIT));
        }
        return;
    };
    adopting();
    let raised = role != "cut";
    let own_ends = read_ends(None);
    assert!(
        role != "inherited" || own_ends.iter().any(|end| end & libc::O_NONBLOCK != 0),
        "the window's own read ends of pipes have the flags {own_ends:?}"
    );
    let marker = place.join("holder");
    let gate = Gate::at(&place.join("holder.gate"));
    let mut command = Command::new("/bin/sh");
    command
        .args(["-c", HOLDER, "sh"])
        .arg(&marker)
        .env("HOST_STOP_CASE", &marker)
        .stdin(Stdio::null());
    let store = Delivered::new();
    let mut record = Record::new(&store);
    record.arm();
    let cut = Duration::from_secs(if raised { 60 } else { 5 });
    let before = (entries("/proc/self/task"), entries("/proc/self/fd"));
    let (ended, holder) = thread::scope(|scope| {
        let watcher = scope.spawn(|| {
            assert!(
                waited(|| marker.exists()),
                "the holder publishes its record"
            );
            let named = records(&marker).expect("the holder's record reads");
            let [stat] = named.as_slice() else {
                panic!("one record: {named:?}");
            };
            let pinned = Pinned::carrying(stat.pid, "HOST_STOP_CASE", marker.as_os_str());
            let holder = Killed::collecting(pinned.expect("the holder is pinned"));
            if raised {
                let streams = [1, 2].map(|stream| {
                    fs::read_link(format!("/proc/{}/fd/{stream}", stat.pid))
                        .expect("the holder's output stream names its pipe")
                });
                assert_ne!(streams[0], streams[1], "the holder's streams are two pipes");
                let sample = || {
                    let ends = streams.each_ref().map(|pipe| read_ends(Some(pipe)));
                    (entries("/proc/self/task"), entries("/proc/self/fd"), ends)
                };
                let one = |ends: &Vec<_>| matches!(ends[..], [end] if end & libc::O_NONBLOCK != 0);
                let due = |(tasks, descriptors, ends): (usize, usize, [Vec<i32>; 2])| {
                    (tasks, descriptors) == (before.0 + 3, before.1 + 5) && ends.iter().all(one)
                };
                assert!(
                    waited(|| due(sample())),
                    "while the call waits, the threads, the descriptors and the flags of this \
                     process's read ends of the holder's two streams read {:?}, from {before:?}",
                    sample()
                );
                store.deliver(Signal::Terminate);
            }
            holder
        });
        let ended = output(&mut record, command, &["holder"], cut);
        (ended, watcher.join().expect("the watcher ends"))
    });
    let descriptors = entries("/proc/self/fd");
    if raised {
        assert_eq!(
            ended,
            Err(Ended::Interrupted(Interrupted(Signal::Terminate)))
        );
    } else {
        assert_eq!(failed(ended), "holder gave no answer: timed out after 5s");
    }
    assert!(
        !holder.pin.ended(),
        "{role}: the holder runs on with the streams"
    );
    assert_eq!(
        descriptors,
        before.1 + 1,
        "{role}: at the return the holder's pidfd is the one descriptor more than before the call"
    );
    assert!(
        waited(|| entries("/proc/self/task") == before.0),
        "{role}: {} threads where {} stood before the call",
        entries("/proc/self/task"),
        before.0
    );
    gate.release();
    assert!(waited(|| holder.pin.ended()), "{role}: the holder ends");
    assert!(
        place.join("holder.met").exists() && !place.join("holder.wrote").exists(),
        "{role}: the holder's first write behind the return fails on a pipe with no reader"
    );
    drop(holder);
    // SAFETY: `waitpid` with a null status pointer and `WNOHANG` touches no memory of the caller.
    let child = unsafe { libc::waitpid(-1, std::ptr::null_mut(), libc::WNOHANG) };
    assert_eq!(
        (child, io::Error::last_os_error().raw_os_error()),
        (-1, Some(libc::ECHILD)),
        "{role}: the window has no child left"
    );
}

/// The command of the closed-streams case publishes its stat record at `$1`, reads its standard
/// input to a line's end or the input's end, closes both output streams and runs on as `sleep`.
const CLOSER: &str = r#"read -r stat < /proc/$$/stat
printf "%s\n" "$stat" > "$1.tmp" && /bin/mv "$1.tmp" "$1" || exit 9
read -r line
exec >&- 2>&-
exec /bin/sleep 30
"#;

const CLOSED_CASE: &str = "host_stop::launch::a_cut_behind_two_closed_streams_returns_where_sigpipe_has_its_default_action";

/// The child closes both output streams once the watcher lets it and runs on. The watcher sees the
/// two reader threads start and then end, and then finds the child running through its pidfd: the
/// cut kills the child ahead of its cancel, so both readers ended ahead of the cut. The window
/// gives SIGPIPE its default action and unblocks it first: a cancel that wrote to a pipe with no
/// reader would end the window with that signal.
#[test]
fn a_cut_behind_two_closed_streams_returns_where_sigpipe_has_its_default_action() {
    use crate::process_support::{Pinned, records};
    let Some((_, place)) = window() else {
        let scratch = Scratch::new("launch-closed");
        let command = start_window(CLOSED_CASE, "closed", &scratch.0, "");
        passed("closed", &crate::restart::bounded(command, READERS_LIMIT));
        return;
    };
    // SAFETY: `signal` takes a signal number and a disposition constant and touches no memory of the
    // caller.
    let reset = unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
    assert_ne!(reset, libc::SIG_ERR, "{}", io::Error::last_os_error());
    // SAFETY: all-zero bytes are a valid `sigset_t`, which `sigemptyset` initializes before
    // `sigaddset` and `pthread_sigmask` read it; the set outlives the calls.
    let unblocked = unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGPIPE);
        libc::pthread_sigmask(libc::SIG_UNBLOCK, &set, std::ptr::null_mut())
    };
    assert_eq!(unblocked, 0, "SIGPIPE is unblocked");
    let marker = place.join("child");
    let (held, gate) = io::pipe().expect("the gate opens");
    let mut command = Command::new("/bin/sh");
    command
        .args(["-c", CLOSER, "sh"])
        .arg(&marker)
        .env("HOST_STOP_CASE", &marker)
        .stdin(held);
    let store = Delivered::new();
    let mut record = Record::new(&store);
    let cut = Duration::from_secs(5);
    let threads = entries("/proc/self/task");
    let (ended, _child) = thread::scope(|scope| {
        use crate::pre_push_checks::push::waited;
        let watcher = scope.spawn(move || {
            let readers = |count| waited(|| entries("/proc/self/task") == threads + 1 + count);
            assert!(readers(2), "both readers start beside the watcher");
            assert!(waited(|| marker.exists()), "the child publishes its record");
            let named = records(&marker).expect("the child's record reads");
            let [stat] = named.as_slice() else {
                panic!("one record: {named:?}");
            };
            let child = Pinned::carrying(stat.pid, "HOST_STOP_CASE", marker.as_os_str());
            let child = child.expect("the child is pinned");
            drop(gate);
            assert!(
                readers(0),
                "both readers end once the child closes its streams"
            );
            assert!(
                !child.ended(),
                "the cut ended the child ahead of the readers"
            );
            child
        });
        let ended = output(&mut record, command, &["closed"], cut);
        (ended, watcher.join().expect("the watcher ends"))
    });
    assert_eq!(failed(ended), "closed gave no answer: timed out after 5s");
}

const SPAWN_CASE: &str =
    "host_stop::launch::a_command_starts_at_the_lowest_descriptor_limit_its_spawn_alone_needs";

/// The window lowers its soft limit of open descriptors to the lowest value at which a spawn of the
/// command with both outputs piped succeeds, which it finds by spawning at each value from 3 up to
/// the limit it started with. A spawn that fails with `EMFILE` leads to the next value; another
/// failure of a spawn, or a probe that does not exit 0, fails the case.
/// `output` starts the command and returns its output at that value, so the descriptors `output`
/// opens itself are opened once the spawn has closed the child's ends. One below that value the
/// call fails with `EMFILE`.
#[test]
fn a_command_starts_at_the_lowest_descriptor_limit_its_spawn_alone_needs() {
    if window().is_none() {
        let scratch = Scratch::new("launch-spawn");
        let command = start_window(SPAWN_CASE, "spawn", &scratch.0, "");
        passed("spawn", &crate::restart::bounded(command, READERS_LIMIT));
        return;
    }
    // `limited` sets the soft limit to `soft` where one is given and returns the limit it found.
    let limited = |soft: Option<libc::rlim_t>| {
        // SAFETY: all-zero bytes are a valid `rlimit`, which `getrlimit` fills and `setrlimit`
        // reads; it outlives both calls.
        unsafe {
            let mut limit: libc::rlimit = std::mem::zeroed();
            assert_eq!(libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit), 0);
            let found = limit.rlim_cur;
            limit.rlim_cur = soft.unwrap_or(found);
            assert_eq!(libc::setrlimit(libc::RLIMIT_NOFILE, &limit), 0);
            found
        }
    };
    let inherited = limited(None);
    let command = || {
        let mut command = Command::new("/bin/true");
        command.stdin(Stdio::null());
        command
    };
    let spawns = |soft: libc::rlim_t| {
        limited(Some(soft));
        let spawned = command()
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        match spawned.and_then(|mut child| child.wait()) {
            Ok(status) => {
                assert!(status.success(), "at the limit {soft}: {status}");
                true
            }
            Err(error) if error.raw_os_error() == Some(libc::EMFILE) => false,
            Err(error) => panic!("at the limit {soft}: {error}"),
        }
    };
    let lowest = (3..=inherited)
        .find(|&soft| spawns(soft))
        .expect("a spawn succeeds at the limit the window started with");
    let store = Delivered::new();
    let mut record = Record::new(&store);
    let mut called = |soft: libc::rlim_t| {
        limited(Some(soft));
        output(&mut record, command(), &["true"], Duration::from_secs(20))
    };
    let short = failed(called(lowest - 1));
    assert!(short.ends_with("(os error 24)"), "{short}");
    assert_eq!(called(lowest), Ok(String::new()), "at the limit {lowest}");
}
