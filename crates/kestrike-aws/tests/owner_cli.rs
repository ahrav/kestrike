//! `kestrike-owner` in a default build refuses every invocation: it exits 2 with its one refusal line on standard
//! error, prints nothing on standard output and creates no entry in the directory it was started in and named.
//! Where its standard error refuses the line, as a file at its size limit does, it exits 2 as well and the line
//! is not written. The cases start the built binary through `CARGO_BIN_EXE_kestrike-owner`. A default build
//! opens no table: one case reads that binary's bytes and finds no name that a client of the store's table
//! carries into an executable.
#![cfg(all(target_os = "linux", target_pointer_width = "64"))]

use std::fs;
use std::path::{Path, PathBuf};

#[path = "../../kestrike/src/scratch.rs"]
mod scratch;

#[path = "../../kestrike/src/bind/local_fs.rs"]
mod local_fs;

#[path = "../../kestrike/tests/support/file_size_limit.rs"]
mod file_size_limit;

/// The refusing build's whole standard error.
const REFUSAL: &str = "kestrike-owner: refused: this build constructs no host gate, so it serves no volume and opens no device, table or store\n";

fn state_directory() -> PathBuf {
    // SAFETY: `geteuid` has no caller-side safety preconditions.
    let owner = unsafe { libc::geteuid() };
    scratch::own_dir(&scratch::temp_base(owner), "owner-cli", 0o700)
}

fn entries(directory: &Path) -> Vec<PathBuf> {
    fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect()
}

/// The refusal's case stands in a module of its own, so the test inventory names it as a case the target must
/// hold.
mod refusal {
    use std::fs::{self, File};
    use std::os::unix::process::ExitStatusExt;
    use std::path::PathBuf;
    use std::process::{Command, Output, Stdio};
    use std::time::{Duration, Instant};

    use super::file_size_limit::capped;
    use super::{REFUSAL, entries, state_directory};

    /// The longest one refusing process may run. A refusal reads no file and waits on nothing.
    const DEADLINE: Duration = Duration::from_secs(30);

    /// The exit and the piped streams of `command`, started here. A process still running at [`DEADLINE`] is
    /// killed and fails the case, which `named` tells apart.
    fn ended(command: &mut Command, named: &dyn std::fmt::Debug) -> Output {
        let mut child = command.spawn().unwrap();
        let deadline = Instant::now() + DEADLINE;
        while child.try_wait().unwrap().is_none() {
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("{named:?}: the process ran past {DEADLINE:?}");
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        child.wait_with_output().unwrap()
    }

    /// Whether `output` is the refusal alone: exit status 2, the one refusal line on standard error and
    /// nothing on standard output. The error says which of the three differs.
    fn refused(output: &Output) -> Result<(), String> {
        let stderr = String::from_utf8_lossy(&output.stderr);
        if output.status.code() != Some(2) {
            return Err(format!("the status is {:?}", output.status.code()));
        }
        if stderr != REFUSAL {
            return Err(format!("standard error holds {stderr:?}"));
        }
        if !output.stdout.is_empty() {
            return Err(format!("standard output holds {:?}", output.stdout));
        }
        Ok(())
    }

    /// A default build asked to serve, to initialize, for its format set or for nothing exits 2 with the
    /// refusal alone on standard error and nothing on standard output, and the empty state directory it was
    /// started in, and named, stays empty. The twenty command lines a lab build answers, `init --config FILE`,
    /// `reset --config FILE`, `reset --config FILE fresh`, `retire --config FILE --shard ID --volume ID`,
    /// `abandon --config FILE --shard ID --volume ID --others N`,
    /// `run --config FILE --incarnation N --ended LABEL --takeover STATE`,
    /// `supervise --config FILE`, `status --config FILE`, `launch --config FILE`, `format-set`,
    /// `start --config FILE -- BIND-PROGRAM`, `kill --config FILE`, `supervised-restart --config FILE`,
    /// `stop --config FILE`, `page --config FILE --run NAME --at open|close`,
    /// `nominate --config FILE`, `stop-proven --config FILE`, `start-kept --config FILE`,
    /// `nominate --config FILE --former-runs` and `shard --config FILE`, are
    /// among the invocations. The case observes the process's exit, its two streams and that directory; it
    /// reads no open the process makes. A process still running at [`DEADLINE`] is killed and fails the case.
    #[test]
    fn a_default_build_asked_to_serve_exits_2_with_the_refusal_and_leaves_an_empty_state_directory_empty()
     {
        let state = state_directory();
        let named = state.to_str().unwrap();
        let serving = [
            "run",
            "--config",
            named,
            "--incarnation",
            "1",
            "--ended",
            "none",
            "--takeover",
            "unsettled",
        ];
        let invocations: [&[&str]; 27] = [
            &["owner", "run", named],
            &["owner", "init", named],
            &["init", "--config", named],
            &["reset", "--config", named],
            &["reset", "--config", named, "fresh"],
            &[
                "retire", "--config", named, "--shard", "1", "--volume", "vol-0a",
            ],
            &[
                "abandon", "--config", named, "--shard", "1", "--volume", "vol-0a", "--others", "0",
            ],
            &["supervise", "--config", named],
            &["status", "--config", named],
            &["launch", "--config", named],
            &["format-set"],
            &["start", "--config", named, "--", "/bin/true"],
            &["kill", "--config", named],
            &["supervised-restart", "--config", named],
            &["stop", "--config", named],
            &["page", "--config", named, "--run", "span-1", "--at", "open"],
            &["nominate", "--config", named],
            &["stop-proven", "--config", named],
            &["start-kept", "--config", named],
            &["nominate", "--config", named, "--former-runs"],
            &["shard", "--config", named],
            &serving,
            &["run"],
            &["--version"],
            &["-V"],
            &["run", "--version"],
            &[],
        ];
        for arguments in invocations {
            let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-owner"));
            command
                .env_clear()
                .current_dir(&state)
                .args(arguments)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            let output = ended(&mut command, &arguments);
            assert_eq!(refused(&output), Ok(()), "{arguments:?}");
            assert_eq!(entries(&state), Vec::<PathBuf>::new(), "{arguments:?}");
        }
        fs::remove_dir(&state).unwrap();
    }

    /// A default build exits 2 also where its standard error refuses the refusal's line, with standard output
    /// empty. Each start has standard error a new file under a file size limit of zero, with the limit's
    /// signal at its default action and unblocked in the child ([`capped`]), so the first byte written to that
    /// file is answered with the signal: the premise starts a shell so, which ends by that signal. A build
    /// that writes its line with the signal at the action it was started with has no exit status here. At
    /// this limit the file takes no byte; no complete line is owed, and under a limit inside the line a
    /// prefix of it would stand.
    #[test]
    fn a_default_build_whose_standard_error_refuses_the_line_exits_2_and_writes_nothing() {
        let state = state_directory();
        let aside = state_directory();
        let refusing = aside.join("standard-error");
        let at_the_limit = |program: &str, arguments: &[&str]| {
            let mut command = Command::new(program);
            command
                .env_clear()
                .current_dir(&state)
                .args(arguments)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(File::create(&refusing).unwrap());
            let output = ended(capped(&mut command, 0), &arguments);
            assert_eq!(output.stdout, b"", "{arguments:?}");
            assert_eq!(fs::read(&refusing).unwrap(), b"", "{arguments:?}");
            output.status
        };
        let premise = at_the_limit("/bin/sh", &["-c", "echo line >&2"]);
        assert_eq!(
            premise.signal(),
            Some(libc::SIGXFSZ),
            "premise: a write at the limit ends a process by the limit's signal"
        );
        for arguments in [&[][..], &["format-set"]] {
            let status = at_the_limit(env!("CARGO_BIN_EXE_kestrike-owner"), arguments);
            assert_eq!(status.code(), Some(2), "{arguments:?}: {status:?}");
            assert_eq!(entries(&state), Vec::<PathBuf>::new(), "{arguments:?}");
        }
        fs::remove_file(&refusing).unwrap();
        fs::remove_dir(&aside).unwrap();
        fs::remove_dir(&state).unwrap();
    }

    /// The names a client of the store's table carries into an executable that reaches it: the action of the
    /// table's open, the service's signing name, and the suffix of its endpoint's host.
    const TABLE_NAMES: [&str; 3] = ["DescribeTable", "dynamodb", "amazonaws.com"];

    /// The names of [`TABLE_NAMES`] that stand in `bytes`.
    fn table_names(bytes: &[u8]) -> Vec<&'static str> {
        let held = |name: &&str| {
            let mut windows = bytes.windows(name.len());
            windows.any(|window| window == name.as_bytes())
        };
        TABLE_NAMES.into_iter().filter(held).collect()
    }

    /// A default build opens no table: its executable holds none of the names a client of the store's table
    /// carries ([`TABLE_NAMES`]), so it holds no code that opens one. The lab build's words, whose module
    /// `table` builds that client, stand under the lab cfg, and a default build's `main` calls none of them. A
    /// default build that compiled the table's open into a word it answers would carry the three names. The
    /// case reads the bytes of the built executable and starts no process.
    #[test]
    fn a_default_build_s_executable_holds_no_name_of_the_store_table_s_client() {
        let executable = fs::read(env!("CARGO_BIN_EXE_kestrike-owner")).unwrap();
        assert!(executable.len() > 4096, "the built executable");
        assert_eq!(table_names(&executable), Vec::<&str>::new());
    }

    /// The search fails for an executable that holds a name of the table's client: over bytes that hold one
    /// name between others it answers that name, over bytes that hold all three it answers each, and over
    /// bytes that hold each name cut short by its last byte it answers none. The bytes and the names are
    /// written out here and not taken from [`TABLE_NAMES`], so an entry of that list that is spelled
    /// otherwise than the client spells it fails the case. The signing name and the suffix of the endpoint's
    /// host are held to the client crate's own: its DynamoDB class and the host its configuration builds.
    #[test]
    fn the_search_of_an_executable_finds_each_name_of_the_table_s_client_its_bytes_hold() {
        let violation = "an executable that holds a name of the table's client";
        let samples: [(&[u8], &str); 3] = [
            (b"\x7fELF\0ahead\0DescribeTable\0behind", "DescribeTable"),
            (b"\x7fELF\0ahead\0dynamodb\0behind", "dynamodb"),
            (b"\x7fELF\0ahead\0amazonaws.com\0behind", "amazonaws.com"),
        ];
        for (bytes, name) in samples {
            assert_eq!(table_names(bytes), [name], "{violation}: {name}");
        }
        let all = b"DescribeTable\0dynamodb\0amazonaws.com";
        let each = ["DescribeTable", "dynamodb", "amazonaws.com"];
        assert_eq!(table_names(all), each, "{violation}");
        let cut = b"DescribeTabl\0dynamod\0amazonaws.co";
        assert_eq!(table_names(cut), Vec::<&str>::new());
        let class = kestrike_aws::DYNAMODB;
        let endpoint =
            kestrike_aws::Config::new(class, "us-east-1").expect("the class in a Region");
        assert_eq!(class.name, "dynamodb");
        assert_eq!(endpoint.host(), "dynamodb.us-east-1.amazonaws.com");
    }

    /// The check of the refusal fails for a program that answers: one that prints a form line on standard
    /// output and exits 0, the first line of what a build that compiled the word `format-set` outside the lab
    /// cfg would print, one that prints the refusal and exits 0, one that prints a line on standard output
    /// beside the refusal and one that prints a second line on standard error. Each stand-in is a shell that
    /// prints the stated text, so the case shows that the check reads the status and both streams.
    #[test]
    fn the_refusal_s_check_fails_for_a_program_that_answers_with_a_print_or_another_status() {
        let answer = |script: &str| {
            Command::new("/bin/sh")
                .env_clear()
                .args(["-c", script, "sh", REFUSAL])
                .stdin(Stdio::null())
                .output()
                .unwrap()
        };
        let whole = answer("printf %s \"$1\" >&2; exit 2");
        assert_eq!(refused(&whole), Ok(()), "premise: the stand-in can refuse");
        for (violation, script, differs) in [
            (
                "a program that prints a form line on standard output and exits 0",
                "echo format-set=1; exit 0",
                "the status is Some(0)",
            ),
            (
                "a program that prints the refusal and exits 0",
                "printf %s \"$1\" >&2; exit 0",
                "the status is Some(0)",
            ),
            (
                "a program that prints a line on standard output beside the refusal",
                "printf %s \"$1\" >&2; echo format-set=1; exit 2",
                "standard output holds [102, 111, 114, 109, 97, 116, 45, 115, 101, 116, 61, 49, 10]",
            ),
            (
                "a program that prints a second line on standard error",
                "printf %s \"$1\" >&2; echo more >&2; exit 2",
                "standard error holds \"kestrike-owner: refused: this build constructs no host gate, so it serves no volume and opens no device, table or store\\nmore\\n\"",
            ),
        ] {
            assert_eq!(
                refused(&answer(script)),
                Err(differs.to_owned()),
                "{violation}"
            );
        }
    }
}

/// Two state directories of one process are two directories, and making the second leaves the first and the
/// entry it holds in place: a state directory is the directory of one call, never one that a path formed from
/// the process's number names.
#[test]
fn a_second_state_directory_leaves_the_first_and_its_entry_in_place() {
    let first = state_directory();
    let kept = first.join("kept");
    fs::write(&kept, b"").unwrap();
    let second = state_directory();
    assert_ne!(first, second);
    assert_eq!(entries(&first), std::slice::from_ref(&kept));
    fs::remove_file(&kept).unwrap();
    fs::remove_dir(&first).unwrap();
    fs::remove_dir(&second).unwrap();
}
