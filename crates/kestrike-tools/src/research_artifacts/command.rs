//! The tool's command line: `-h`/`--help`, and `--head` with the revision to scan, `HEAD` by default.

use std::ffi::{OsStr, OsString};
use std::io;
use std::os::fd::AsFd;
use std::path::Path;

use super::{TOOL, scan};
use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, any};
use crate::git::caller_environ;
use crate::stream::emit;
use crate::text::escaped;
use crate::tools::record_places::top::{Launch, level};

const USAGE: &str = "usage: scan-research-artifacts [-h] [--head HEAD]";

const HELP: &str = concat!(
    "usage: scan-research-artifacts [-h] [--head HEAD]\n\n",
    "Refuse a commit whose tree holds a benchmark target or a profiler's output.\n",
    "The tool reads the repository Git finds from the working directory. From a\n",
    "working directory at or below the checkout's top, Git's search ends at that\n",
    "top, and the tool exits 2 where Git then finds no repository, as in a copy of\n",
    "the tree that holds no .git entry inside another checkout.\n\n",
    "optional arguments:\n",
    "  -h, --help   show this help message and exit\n",
    "  --head HEAD\n",
);

const OPTIONS: [Opt; 2] = [
    Opt {
        names: &["-h", "--help"],
        kind: Kind::Help,
    },
    Opt {
        names: &["--head"],
        kind: Kind::Value {
            required: false,
            check: any,
        },
    },
];

/// `command` scans the revision of `--head`, or `HEAD`, in this process's environment, with its
/// refusal lines on standard output and its other lines on standard error, and returns [`scan`]'s
/// code. The help goes to standard output with exit 0, a refused command line to standard error with
/// exit 2, and a write that fails returns 120 where the caller catches or ignores SIGXFSZ and ignores
/// SIGPIPE.
pub fn command(top: &Path, args: &[OsString]) -> u8 {
    let stdout = io::stdout();
    let stderr = io::stderr();
    match Reader::new(TOOL, USAGE, HELP, Prefixes::Select, &OPTIONS).parse(args) {
        Parsed::Refused { code, text } => emit(stderr.as_fd(), &text).map_or(120, |()| code),
        Parsed::Help(text) => match emit(stdout.as_fd(), &text) {
            Ok(()) => 0,
            Err(error) => {
                let _ = emit(
                    stderr.as_fd(),
                    &format!("{TOOL}: standard output: {error}\n"),
                );
                120
            }
        },
        Parsed::Run(values) => {
            let refused = |sentence: &str| {
                let line = format!("{TOOL}: {}\n", escaped(sentence));
                emit(stderr.as_fd(), &line).map_or(120, |()| 2)
            };
            let launch = match Launch::new(top, caller_environ()) {
                Ok(launch) => launch,
                Err(sentence) => return refused(&sentence),
            };
            if let Some(sentence) = launch.refused(level) {
                return refused(&sentence);
            }
            let head = values.get("--head").unwrap_or(OsStr::new("HEAD"));
            scan(launch.environ(), head, stdout.as_fd(), stderr.as_fd())
        }
    }
}
