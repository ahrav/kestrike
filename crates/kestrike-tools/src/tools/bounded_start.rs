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

/// `run` reads `--seconds`, `--bytes` and the words behind `--`, installs the handlers of SIGINT,
/// SIGTERM and SIGHUP ahead of any thread, and returns the exit of [`crate::bounded_start::report`]
/// for the start. `run` returns 0 behind the help on standard output, the parser's refusal code
/// behind its refusal on standard error, and 120 where either write fails. A tool named
/// `bounded-start` and a failed install of the handlers are refusals of exit 125 with no start.
#[cfg(target_os = "linux")]
pub fn run(top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use std::ffi::OsString;
    use std::io;
    use std::os::fd::AsFd;
    use std::path::Path;

    use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, integer, integer_check, unrecognized};
    use crate::bounded_start::{Bounds, Ended, report, start};
    use crate::process::{INTERRUPT, install_handlers};
    use crate::stream::emit;
    use crate::text::Text;

    const OPTIONS: [Opt; 3] = [
        Opt {
            names: &["-h", "--help"],
            kind: Kind::Help,
        },
        Opt {
            names: &["--seconds"],
            kind: Kind::Value {
                required: true,
                check: integer_check,
            },
        },
        Opt {
            names: &["--bytes"],
            kind: Kind::Value {
                required: true,
                check: integer_check,
            },
        },
    ];
    let (stdout, stderr) = (io::stdout(), io::stderr());
    let refused = |ended: Ended| report(ended, stdout.as_fd(), stderr.as_fd());
    let reader = Reader::new(NAME, USAGE, HELP, Prefixes::Refuse, &OPTIONS);
    let (values, extras) = match reader.parse_known(args) {
        Parsed::Run(read) => read,
        Parsed::Help(text) => return emit(stdout.as_fd(), &text).map_or(120, |()| 0),
        Parsed::Refused { code, text } => {
            return emit(stderr.as_fd(), &text).map_or(120, |()| code);
        }
    };
    let end = extras.iter().position(|extra| extra == "--");
    let (ahead, behind) = extras.split_at(end.map_or(extras.len(), |end| end + 1));
    let leftover = ahead.strip_suffix(&[OsString::from("--")]).unwrap_or(ahead);
    let usage = |text: String| match reader.refuse::<()>(text) {
        Parsed::Refused { code, text } => emit(stderr.as_fd(), &text).map_or(120, |()| code),
        Parsed::Run(()) | Parsed::Help(_) => 2,
    };
    if !leftover.is_empty() {
        return usage(unrecognized(leftover));
    }
    let Some(tool) = behind.first() else {
        return usage("the following arguments are required: TOOL".to_owned());
    };
    if tool == NAME {
        return refused(Ended::Refused(format!(
            "the tool {NAME} would start itself"
        )));
    }
    let number = |name: &str| {
        let value = values.get(name).unwrap_or_default();
        integer(&Text::from_os(value)).expect("the reader checked the value")
    };
    let bounds = match Bounds::new(&number("--seconds"), &number("--bytes")) {
        Ok(bounds) => bounds,
        Err(reason) => return refused(Ended::Refused(reason)),
    };
    if let Err(error) = install_handlers() {
        let reason = format!("the signal handlers cannot be installed: {error}");
        return refused(Ended::Refused(reason));
    }
    let mut words = vec![top.as_os_str().to_owned()];
    words.extend(behind.iter().cloned());
    let ended = start(
        Path::new(SELF_IMAGE),
        &words,
        &bounds,
        io::stdin().as_fd(),
        &INTERRUPT,
    );
    refused(ended)
}

/// `run` rejects the run with exit 2 on a host other than Linux, whose process and file controls the run
/// needs.
#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"bounded-start: error: the run needs Linux\n");
    2
}
