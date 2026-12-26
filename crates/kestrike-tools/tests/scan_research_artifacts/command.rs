use std::fs::{self, OpenOptions};
use std::process::Stdio;

use super::{Repo, TOOL};
use crate::pre_push_checks::file_size::started;
use crate::pre_push_checks::push::{Run, Tool, finished};

const USAGE: &str = "usage: scan-research-artifacts [-h] [--head HEAD]\n";

const HELP: &str = "usage: scan-research-artifacts [-h] [--head HEAD]\n\nRefuse a commit whose tree holds \
                    a benchmark target or a profiler's output.\nThe tool reads the repository Git \
                    finds from the working directory. From a\nworking directory at or below the \
                    checkout's top, Git's search ends at that\ntop, and the tool exits 2 where Git \
                    then finds no repository, as in a copy of\nthe tree that holds no .git entry \
                    inside another checkout.\n\noptional arguments:\n  \
                    -h, --help   show this help message and exit\n  --head HEAD\n";

/// The file-size cases fill the standard output file to this many bytes.
const LIMIT: u64 = 1024;

#[test]
fn a_refused_command_line_exits_2_with_the_usage_and_the_help_exits_0() {
    let repo = Repo::new("command-line");
    for (args, words) in [
        (&["--bogus"][..], "unrecognized arguments: --bogus"),
        (&["--head"][..], "argument --head: expected one argument"),
        (
            &["--he", "X"][..],
            "ambiguous option: --he could match --help, --head",
        ),
        (
            &["-h="][..],
            "argument -h/--help: ignored explicit argument ''",
        ),
    ] {
        let run = repo.scan(args);
        assert_eq!(
            (run.code, run.stdout.as_str(), run.stderr),
            (Some(2), "", format!("{USAGE}{TOOL}: error: {words}\n")),
            "{args:?}"
        );
    }
    for flag in ["-h", "--help"] {
        let run = repo.scan(&[flag]);
        assert_eq!(
            (run.code, run.stdout.as_str(), run.stderr.as_str()),
            (Some(0), HELP, ""),
            "{flag}"
        );
    }
    let run = repo.scan(&["--head=--"]);
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr),
        (
            Some(2),
            "",
            format!(
                "{TOOL}: git rev-parse --verify --end-of-options --^{{commit}}: fatal: Needed a \
                 single revision\n"
            )
        )
    );
    let read_only = fs::File::open("/dev/null").expect("the null device opens");
    let child = repo
        .tool(&["--bogus"], &repo.repo)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(read_only)
        .spawn()
        .expect("the tool starts");
    let run = finished(Tool::from(child));
    assert_eq!((run.code, run.stdout.as_str()), (Some(120), ""));
}

/// `appending` starts the scan with `args`, its standard output appending to a file of [`LIMIT`]
/// bytes, and uses `n` as the soft file size limit when `soft` is `Some(n)`. It returns the run and
/// the bytes the run added to the file.
fn appending(repo: &Repo, args: &[&str], soft: Option<u64>) -> (Run, String) {
    let output = repo.temp.join("output");
    let full = "x".repeat(usize::try_from(LIMIT).expect("the limit fits usize"));
    fs::write(&output, &full).expect("the file is written");
    let file = OpenOptions::new()
        .append(true)
        .open(&output)
        .expect("the file opens");
    let mut command = repo.tool(args, &repo.repo);
    started(&mut command, libc::SIG_DFL, soft);
    let child = command
        .stdin(Stdio::null())
        .stdout(file)
        .stderr(Stdio::piped())
        .spawn()
        .expect("the tool starts");
    let run = finished(Tool::from(child));
    let bytes = fs::read_to_string(&output).expect("the file reads");
    let added = bytes
        .strip_prefix(full.as_str())
        .expect("the file keeps its first bytes");
    (run, added.to_owned())
}

#[test]
fn the_help_and_a_refusal_at_the_soft_file_size_limit_exit_120_and_add_no_byte() {
    let repo = Repo::new("file-size");
    repo.commit(&[("a.folded", "\n")]);
    let line = "refuses profile-output:a.folded is named as folded stacks\n";
    let too_large = "File too large (os error 27)";
    for soft in [Some(LIMIT), None] {
        let (run, added) = appending(&repo, &["-h"], soft);
        match soft {
            Some(_) => assert_eq!(
                (run.code, run.stderr, added.as_str()),
                (
                    Some(120),
                    format!("{TOOL}: standard output: {too_large}\n"),
                    ""
                )
            ),
            None => assert_eq!(
                (run.code, run.stderr.as_str(), added.as_str()),
                (Some(0), "", HELP)
            ),
        }
        let (run, added) = appending(&repo, &[], soft);
        match soft {
            Some(_) => assert_eq!(
                (run.code, run.stderr, added.as_str()),
                (
                    Some(120),
                    format!("{TOOL}: the refusal lines: {too_large}\n"),
                    ""
                )
            ),
            None => assert_eq!(
                (run.code, added.as_str()),
                (Some(1), line),
                "{}",
                run.stderr
            ),
        }
    }
}
