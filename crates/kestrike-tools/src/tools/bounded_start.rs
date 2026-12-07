//! The tool `bounded-start`, which starts a tool of this binary through [`crate::bounded_start`]: the
//! program is the link that names this process's running image, followed by the top level, the tool's
//! name and its arguments.

pub const NAME: &str = "bounded-start";

#[cfg(target_os = "linux")]
const USAGE: &str =
    "usage: bounded-start [-h] --seconds SECONDS --bytes BYTES -- TOOL [ARGUMENT ...]";

#[cfg(target_os = "linux")]
const HELP: &str = concat!(
    "usage: bounded-start [-h] --seconds SECONDS --bytes BYTES -- TOOL [ARGUMENT ...]\n\n",
    "Start a tool of this binary in a session of its own under a limit in seconds and a bound on\n",
    "its standard output in bytes.\n\n",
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
/// of the handlers are refusals of exit 125 with no start.
///
/// Behind the start, `run` sets the three signals back to their default actions, so one of them
/// ends a supervisor that waits in a write of the report; the tool's group is stopped by then. A
/// signal the handlers recorded ahead of that reset turns a clean end into the signal's refusal.
#[cfg(target_os = "linux")]
pub fn run(top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use std::io;
    use std::os::fd::AsFd;
    use std::path::Path;

    use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, integer, integer_check, unrecognized};
    use crate::bounded_start::{Bounds, Ended, report, start};
    use crate::process::{INTERRUPT, child_defaults, handled_set, install_handlers};
    use crate::stream::{catch_file_size_signal, emit};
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
        return refused(format!("SIGXFSZ cannot be caught: {error}"));
    }
    let reader = Reader::new(NAME, USAGE, HELP, Prefixes::Refuse, &OPTIONS);
    let usage = |message: String| said(2, &format!("{USAGE}\n{NAME}: error: {message}\n"));
    let (values, extras) = match reader.parse_known(args) {
        Parsed::Run(read) => read,
        Parsed::Help(text) => return emit(stdout.as_fd(), &text).map_or(120, |()| 0),
        Parsed::Refused { code, text } => return said(code, &text),
    };
    let words = match extras.split_first() {
        Some((end, words)) if end == "--" => words,
        _ => {
            let ahead = extras.iter().take_while(|extra| *extra != "--");
            return usage(unrecognized(&ahead.cloned().collect::<Vec<_>>()));
        }
    };
    let Some(tool) = words.first() else {
        return usage("the following arguments are required: TOOL".to_owned());
    };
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
    if let Err(error) = child_defaults(&handled_set()) {
        return refused(format!("the signal handlers cannot be reset: {error}"));
    }
    match (INTERRUPT.recorded(), ended) {
        (Some(signal), Ended::Clean { .. }) => refused(format!("took signal {signal}")),
        (_, ended) => reported(ended),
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
