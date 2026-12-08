//! [`entry`] runs the guest binder from its command line. It reads the namespace ids from the
//! inventory under the checkout, parses the options, makes SIGTERM and SIGINT record into
//! [`INTERRUPT`], runs [`Run::guest`] over a [`Supervision`] and writes the outcome line. The caller
//! trusts the checkout at `top` and the directory `--artifacts` names.

use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::{
    Accel, Args, Ended, Environment, Finished, Outcome, Run, RunFault, Stop, Supervision,
    namespace_ids, remove_tree,
};
use crate::args::{self, Kind, Opt, Parsed, Prefixes, Reader, Values};
use crate::json::{self, Integer, Value};
use crate::process::Interrupt;
use crate::stream::Unbuffered;
use crate::text::{Text, text};

const TOOL: &str = "guest-binder";
const INVENTORY: &str = "scripts/test-inventory.json";
const FAULT: u8 = 1;
const STREAM_FAILED: u8 = 120;

const HELP: &str = concat!(
    "usage: guest-binder [-h] --qemu QEMU --kernel KERNEL --initrd INITRD\n",
    "                    --artifacts ARTIFACTS [--accel {kvm,tcg}]\n",
    "                    [--memory-mib MEMORY_MIB] [--cpus CPUS]\n",
    "                    [--backing-mib BACKING_MIB]\n",
    "                    [--handshake-seconds HANDSHAKE_SECONDS]\n",
    "                    [--deadline-seconds DEADLINE_SECONDS]\n\n",
    "Run the ignored guest binder case in a disposable QEMU guest.\n\n",
    "optional arguments:\n",
    "  -h, --help            show this help message and exit\n",
    "  --qemu QEMU\n",
    "  --kernel KERNEL\n",
    "  --initrd INITRD\n",
    "  --artifacts ARTIFACTS\n",
    "  --accel {kvm,tcg}\n",
    "  --memory-mib MEMORY_MIB\n",
    "  --cpus CPUS\n",
    "  --backing-mib BACKING_MIB\n",
    "  --handshake-seconds HANDSHAKE_SECONDS\n",
    "  --deadline-seconds DEADLINE_SECONDS\n",
);

/// The handlers [`entry`] registers for SIGTERM and SIGINT record into this value, which the run's
/// supervision reads.
pub static INTERRUPT: Interrupt = Interrupt::new();

const OPTIONS: [Opt; 11] = [
    Opt {
        names: &["-h", "--help"],
        kind: Kind::Help,
    },
    value(&["--qemu"], true, args::any),
    value(&["--kernel"], true, args::any),
    value(&["--initrd"], true, args::any),
    value(&["--artifacts"], true, args::any),
    value(&["--accel"], false, accel),
    value(&["--memory-mib"], false, args::integer_check),
    value(&["--cpus"], false, args::integer_check),
    value(&["--backing-mib"], false, args::integer_check),
    value(&["--handshake-seconds"], false, args::integer_check),
    value(&["--deadline-seconds"], false, args::integer_check),
];

const fn value(names: &'static [&'static str], required: bool, check: args::Check) -> Opt {
    Opt {
        names,
        kind: Kind::Value { required, check },
    }
}

fn accel(text: &Text) -> Result<(), String> {
    match text.to_str() {
        Some("kvm" | "tcg") => Ok(()),
        _ => Err(format!(
            "invalid choice: {} (choose from 'kvm', 'tcg')",
            text.repr()
        )),
    }
}

/// The handlers record into [`INTERRUPT`] whatever the signal's disposition at the start, and
/// `entry` leaves the signal mask as it stands. A failed read of the inventory, a failed
/// registration and a [`RunFault`] each write one line on standard error and return 1.
pub fn entry(top: &Path, args: &[OsString]) -> u8 {
    let (stdout, stderr) = (io::stdout(), io::stderr());
    let (mut out, mut err) = (Unbuffered(stdout.as_fd()), Unbuffered(stderr.as_fd()));
    let ids = match inventory_ids(&top.join(INVENTORY)) {
        Ok(ids) => ids,
        Err(message) => return faulted(&mut err, &message),
    };
    let reader = Reader::new(TOOL, usage(HELP), HELP, Prefixes::Select, &OPTIONS);
    let values = match reader.parse(args) {
        Parsed::Run(values) => values,
        Parsed::Help(text) => return printed(&mut out, &mut err, &text, 0),
        Parsed::Refused { code, text } => {
            return err
                .write_all(text.as_bytes())
                .map_or(STREAM_FAILED, |()| code);
        }
    };
    let parsed = options(&values);
    if let Err(error) = install() {
        return faulted(
            &mut err,
            &format!("the signal handlers are not installed: {error}"),
        );
    }
    match guest(parsed, &ids, &Environment::of_process()) {
        Ok(finished) => reported(&finished, &mut out, &mut err),
        Err(fault) => faulted(&mut err, &fault.to_string()),
    }
}

fn usage(help: &str) -> &str {
    help.split_once("\n\n").map_or(help, |(usage, _)| usage)
}

fn inventory_ids(path: &Path) -> Result<Vec<Text>, String> {
    let named = Text::from_os(path.as_os_str());
    let bytes =
        fs::read(path).map_err(|error| format!("the inventory {named} cannot be read: {error}"))?;
    let source = std::str::from_utf8(&bytes)
        .map_err(|error| format!("the inventory {named} is not UTF-8: {error}"))?;
    match json::parse(source) {
        Ok(Value::Object(inventory)) => {
            namespace_ids(inventory.get("qemu")).map_err(|fault| fault.to_string())
        }
        Ok(_) => Err(format!("the inventory {named} is not a JSON object")),
        Err(error) => Err(format!("the inventory {named} is not JSON: {error}")),
    }
}

/// `options` reads values that `OPTIONS` has checked: each integer by `args::integer_check` and
/// each `--accel` by `accel`.
fn options(values: &Values) -> Args {
    let path = |name| PathBuf::from(values.get(name).unwrap_or_default());
    let integer = |name, default: u64| {
        values.get(name).map_or(Integer::from(default), |given| {
            args::integer(&Text::from_os(given)).expect("the reader admitted the integer")
        })
    };
    let accel = match values.get("--accel").map(|given| given.as_bytes()) {
        None | Some(b"kvm") => Accel::Kvm,
        Some(b"tcg") => Accel::Tcg,
        Some(_) => unreachable!("the reader admits kvm and tcg alone"),
    };
    Args {
        qemu: path("--qemu"),
        kernel: path("--kernel"),
        initrd: path("--initrd"),
        artifacts: path("--artifacts"),
        accel,
        memory_mib: integer("--memory-mib", 2048),
        cpus: integer("--cpus", 2),
        backing_mib: integer("--backing-mib", 64),
        handshake_seconds: integer("--handshake-seconds", 120),
        deadline_seconds: integer("--deadline-seconds", 600),
    }
}

/// The handlers register inside `process::blocked`, so a SIGTERM or SIGINT sent to the calling
/// thread meanwhile stays pending until the mask is set back.
fn install() -> io::Result<()> {
    crate::process::blocked(|| {
        for signal in [libc::SIGTERM, libc::SIGINT] {
            // SAFETY: the action calls `Interrupt::record`, which runs a lock-free compare-exchange
            // and a lock-free bounded increment on atomics of a static, so the action is
            // async-signal-safe.
            unsafe { signal_hook::low_level::register(signal, move || INTERRUPT.record(signal)) }?;
        }
        Ok(())
    })?
}

fn guest(args: Args, ids: &[Text], environment: &Environment) -> Result<Finished, RunFault> {
    let mut run = Run::new(args.clone());
    if !args.qemu.as_os_str().as_bytes().contains(&b'/') {
        let reason = text!(
            "--qemu ",
            args.qemu,
            " holds no slash; name the program by its path"
        );
        return run.finish(Outcome::Rejected, Some(reason));
    }
    let ran = run.guest(
        environment,
        |run, argv| {
            let dir = run
                .dir()
                .map(Path::to_path_buf)
                .ok_or_else(|| Stop::resource(&"the run has no directory"))?;
            let supervision = Supervision {
                handshake: seconds(&args.handshake_seconds),
                deadline: seconds(&args.deadline_seconds),
                ids,
                interrupt: &INTERRUPT,
            };
            supervision
                .supervise(argv, &dir, run.record_mut())
                .map_err(Ended::from)
        },
        remove_tree,
    );
    match ran {
        Ok(outcome) => run.finish(outcome, None),
        Err(Ended::Stopped(stop)) => run.finish(stop.outcome(), Some(stop.reason().clone())),
        Err(Ended::Fault(fault)) => Err(fault),
    }
}

/// `Run::guest` calls its supervision only behind `check`, which holds each deadline to 1 to 3600.
fn seconds(value: &Integer) -> Duration {
    Duration::from_secs(
        value
            .to_string()
            .parse()
            .expect("a checked deadline fits a u64"),
    )
}

/// UTF-8 has no form of a surrogate, so an outcome line that holds one ends the run with exit 1.
fn reported(finished: &Finished, out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    if let Some(line) = &finished.record_line
        && err.write_all(format!("{line}\n").as_bytes()).is_err()
    {
        return FAULT;
    }
    match finished.line.to_str() {
        Some(line) => printed(out, err, &format!("{line}\n"), finished.exit),
        None => faulted(
            err,
            "the outcome line holds a surrogate, which UTF-8 cannot encode",
        ),
    }
}

fn printed(out: &mut dyn Write, err: &mut dyn Write, text: &str, exit: u8) -> u8 {
    match out.write_all(text.as_bytes()) {
        Ok(()) => exit,
        Err(error) => {
            let _ = err.write_all(format!("{TOOL}: standard output: {error}\n").as_bytes());
            STREAM_FAILED
        }
    }
}

fn faulted(err: &mut dyn Write, message: &str) -> u8 {
    let _ = err.write_all(format!("{TOOL}: {message}\n").as_bytes());
    FAULT
}
