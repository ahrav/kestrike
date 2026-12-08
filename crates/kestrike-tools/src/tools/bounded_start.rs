//! The tool `bounded-start`, which starts a tool of this binary through [`crate::bounded_start`]: the
//! program is the link that names this process's running image, followed by the top level, the tool's
//! name and its arguments.

pub const NAME: &str = "bounded-start";

#[cfg(target_os = "linux")]
macro_rules! usage {
    () => {
        "usage: bounded-start [-h] --seconds SECONDS --bytes BYTES -- TOOL [ARGUMENT ...]"
    };
}

#[cfg(target_os = "linux")]
const USAGE: &str = usage!();

#[cfg(target_os = "linux")]
const HELP: &str = concat!(
    usage!(),
    "\n\n",
    "Start a tool of this binary in a session of its own under a limit in seconds, a bound on\n",
    "its standard output in bytes and a bound of one line of at most 4,096 bytes on its standard\n",
    "error. The supervisor reads the tool's output as it arrives, and the tool's state at most\n",
    "20 ms apart and once more at the limit: a tool that a reading finds exited by itself with both\n",
    "of its streams at their end, standard output within BYTES and standard error empty or that\n",
    "one line, has a clean end, whatever the clock reads then; every other end of a start exits 125.\n",
    "So the tool can run past the limit by the wait's own pauses, about 2 ms (the poll's timeout\n",
    "is rounded up to whole milliseconds, and a pause of up to 1 ms between two readings can pass\n",
    "the limit), and by the scheduler's delay. A reader thread for each stream reads the tool's\n",
    "output, so a read that the kernel holds behind a stalled writer, as one that sits in splice\n",
    "from an empty socket, delays no reading of the clock and no stop. Three waits run outside\n",
    "the limit, each up to 10 seconds: the wait for both streams' end behind the tool's exit,\n",
    "the wait for the leader's reap behind the stop's kill, and the wait for a reader thread\n",
    "behind the stop. A start that leaves a reader thread behind names it in its line, written\n",
    "inside these bounds, and exits 125 only once the writer that holds the pipe lets it go:\n",
    "a requester takes that line, or its own deadline, as the end.\n\n",
    "optional arguments:\n",
    "  -h, --help         show this help message and exit\n",
    "  --seconds SECONDS\n",
    "  --bytes BYTES\n",
);

/// The link that names the image this process runs, also where a build replaced the file at the
/// image's path.
#[cfg(target_os = "linux")]
const SELF_IMAGE: &str = "/proc/self/exe";

/// `run` catches SIGXFSZ ahead of its first write, reads `--seconds`, `--bytes` and the words behind
/// `--`, installs the handlers of SIGINT, SIGTERM and SIGHUP ahead of the start, and returns the exit
/// of [`crate::bounded_start::report`] for the start. `run` returns 0 behind the help on standard
/// output, the parser's refusal code behind its refusal on standard error, and 120 where either
/// write fails. A tool named `bounded-start`, a SIGXFSZ that cannot be caught and a failed install
/// of the handlers are refusals of exit 125 with no start; where SIGXFSZ cannot be caught, `run`
/// attempts to block SIGXFSZ in the calling thread before reporting the refusal.
///
/// Behind the start, `run` sets each of the three signals whose handler it installed back to its
/// default action, so any of them terminates a supervisor blocked writing the report, unless the
/// supervisor is the first process of a PID namespace, whose kernel drops a signal at its default
/// action. A signal ignored at the start stays ignored. A signal the handlers
/// recorded ahead of that reset, or a reset that fails, turns a clean end into a refusal, and every
/// other end keeps its own reason. The reset holds for the rest of the process, which runs one tool
/// and exits with its code.
#[cfg(target_os = "linux")]
pub fn run(top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use std::io;
    use std::os::fd::AsFd;
    use std::path::Path;

    use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, integer, integer_check, unrecognized};
    use crate::bounded_start::{Bounds, Ended, report, start, taken};
    use crate::process::{INTERRUPT, child_defaults, handled_set, install_handlers};
    use crate::stream::{block_file_size_signal, catch_file_size_signal, emit};
    use crate::text::Text;

    const NUMBER: Kind = Kind::Value {
        required: true,
        check: integer_check,
    };
    const OPTIONS: [Opt; 3] = [
        Opt {
            names: &["-h", "--help"],
            kind: Kind::Help,
        },
        Opt {
            names: &["--seconds"],
            kind: NUMBER,
        },
        Opt {
            names: &["--bytes"],
            kind: NUMBER,
        },
    ];
    let (stdout, stderr) = (io::stdout(), io::stderr());
    let reported = |ended: Ended| report(ended, stdout.as_fd(), stderr.as_fd());
    let refused = |reason: String| reported(Ended::Refused(reason));
    let said = |code: u8, text: &str| emit(stderr.as_fd(), text).map_or(120, |()| code);
    if let Err(error) = catch_file_size_signal() {
        let _ = block_file_size_signal();
        return refused(format!("SIGXFSZ cannot be caught: {error}"));
    }
    let reader = Reader::new(NAME, USAGE, HELP, Prefixes::Refuse, &OPTIONS);
    let parsed = match reader.parse_known(args) {
        Parsed::Run((values, extras)) => match extras.split_first() {
            Some((end, words)) if end == "--" => match words.first() {
                Some(_) => Parsed::Run((values, words.to_vec())),
                None => reader.refuse("the following arguments are required: TOOL".to_owned()),
            },
            None => reader.refuse("the following arguments are required: TOOL".to_owned()),
            Some(_) => {
                let ahead = extras.iter().take_while(|extra| *extra != "--");
                reader.refuse(unrecognized(&ahead.cloned().collect::<Vec<_>>()))
            }
        },
        parsed => parsed,
    };
    let (values, words) = match parsed {
        Parsed::Run(read) => read,
        Parsed::Help(text) => return emit(stdout.as_fd(), &text).map_or(120, |()| 0),
        Parsed::Refused { code, text } => return said(code, &text),
    };
    let tool = &words[0];
    if tool == NAME {
        return refused(format!("the tool {NAME} would start itself"));
    }
    let number = |name: &str| {
        let value = values.get(name).unwrap_or_default();
        integer(&Text::from_os(value)).expect("the reader checked the value")
    };
    let bounds = match Bounds::new(&number("--seconds"), &number("--bytes")) {
        Ok(bounds) => bounds,
        Err(reason) => return refused(reason),
    };
    if let Err(error) = install_handlers() {
        return refused(format!("the signal handlers cannot be installed: {error}"));
    }
    let mut argv = vec![top.as_os_str().to_owned()];
    argv.extend(words.iter().cloned());
    let image = Path::new(SELF_IMAGE);
    let ended = start(image, &argv, bounds, io::stdin().as_fd(), &INTERRUPT);
    let reset = child_defaults(&handled_set());
    match (INTERRUPT.recorded(), reset, ended) {
        (Some(signal), _, Ended::Clean { .. }) => refused(taken(signal)),
        (None, Err(error), Ended::Clean { .. }) => {
            refused(format!("the signal handlers cannot be reset: {error}"))
        }
        (_, _, ended) => reported(ended),
    }
}

/// `run` rejects the run with exit 2 on a host other than Linux, whose process and file controls the run
/// needs.
#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"bounded-start: error: the run needs Linux\n");
    2
}
