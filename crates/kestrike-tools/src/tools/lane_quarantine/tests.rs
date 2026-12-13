use std::ffi::OsString;
use std::path::Path;

use super::host::{Host, Start, started};
use super::{USAGE, answer};
use crate::text::Text;
use crate::tools::json_field::document::Stop;
use crate::tools::json_field::replay_support::{Row, replay};

/// The tool's ending on a row's words, with the row's directory as the lane's working
/// directory, the row's `env` as its environment, the stand-ins of the row's `bin/` as the
/// commands it starts, and `{node}` and `{machine}` as the host's names, which the recorded
/// summary holds in the place of the recorder's own.
fn ended(row: &Row<'_>) -> Result<String, Stop> {
    let path = std::env::var_os("PATH").expect("the test process has a PATH");
    let start = |start: &Start<'_>| {
        let mut words = start.words.to_vec();
        words[0] = row.dir.join("bin").join(&words[0]).into_os_string();
        let mut environment = vec![(OsString::from("PATH"), path.clone())];
        for name in ["STABLE", "GITHUB_RUN_ID"] {
            if let Some(value) = row.env(name) {
                environment.push((OsString::from(name), OsString::from(value)));
            }
        }
        let stood_in = Start {
            words: &words,
            pinned: start.pinned,
            defaults: start.defaults,
        };
        started(row.dir, &stood_in, Some(&environment))
    };
    let host = Host {
        top: row.dir,
        env: &|name| row.env(name).map(OsString::from),
        start: &start,
        names: &|| Ok((Text::from("{node}"), Text::from("{machine}"))),
    };
    answer(&row.words(), &host)
}

/// Each recorded row holds how the quarantine lane's inline program ended under Python 3.9.25
/// over a registry, key queries and runs that a stand-in launcher serves, with the summary, the
/// reproducer's log and the stand-in's record of its starts, and the tool ends alike and leaves
/// the same bytes in each file.
#[test]
fn each_recorded_lane_ends_as_the_program_did_and_leaves_its_files() {
    replay(include_str!("recorded.json"), ended);
}

#[test]
fn another_count_of_operands_is_refused_with_the_usage() {
    let host = Host {
        top: Path::new("."),
        env: &|_| None,
        start: &|_: &Start<'_>| panic!("a refused command line starts no command"),
        names: &|| Ok((Text::from("node"), Text::from("machine"))),
    };
    for words in [&[][..], &["evidence"], &["evidence", "summary.md", "more"]] {
        let args: Vec<OsString> = words.iter().map(OsString::from).collect();
        assert_eq!(answer(&args, &host), Err(Stop::exit(2, USAGE)), "{words:?}");
    }
}

/// A command the lane starts reads the end of input at once, as under the inline program,
/// whose commands inherited its exhausted here-document: the lane's own standard input, an
/// open pipe here, does not reach the command.
#[test]
fn a_started_command_reads_the_end_of_input() {
    use crate::tools::json_field::replay_support::rerun_with_open_input;

    let name = "a_started_command_reads_the_end_of_input";
    if let Some(second) = rerun_with_open_input(module_path!(), name) {
        if let Err(report) = second {
            panic!("{report}");
        }
        return;
    }
    let words = ["/bin/sh", "-c", "read -r line; echo $?"].map(OsString::from);
    for defaults in [false, true] {
        let start = Start {
            words: &words,
            pinned: &[],
            defaults,
        };
        let ended = started(Path::new("."), &start, None).expect("the shell starts");
        assert_eq!((ended.code, ended.stdout.as_slice()), (0, &b"1\n"[..]));
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_node_named_unknown_gives_the_heading_an_empty_word() {
    use std::os::unix::process::CommandExt;

    const START: &str = "KESTRIKE_TOOLS_QUARANTINE_NAMES";
    const NAME: &str = "a_node_named_unknown_gives_the_heading_an_empty_word";
    if crate::restart::started_again(START).is_some() {
        let held = std::fs::read_to_string("/proc/sys/kernel/hostname");
        assert_eq!(held.expect("the node name reads"), "unknown\n");
        let (node, machine) = super::host::names().expect("uname answers");
        let kernel = crate::hardware_host::Kernel::read().expect("the kernel's values read");
        assert_eq!(node, "");
        assert_eq!(&machine, kernel.machine());
        assert_ne!(machine, "");
        return;
    }
    let executable = std::env::current_exe().expect("the test executable");
    let mut role = std::process::Command::new(executable);
    // SAFETY: `pre_exec` runs the hook in the forked child before `exec`; the hook must use only
    // async-signal-safe operations.
    unsafe {
        role.pre_exec(|| {
            const NODE: &[u8] = b"unknown";
            if libc::unshare(libc::CLONE_NEWUSER | libc::CLONE_NEWUTS) != 0
                || libc::sethostname(NODE.as_ptr().cast(), NODE.len()) != 0
            {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    crate::restart::rerun(role, module_path!(), NAME, START);
}
