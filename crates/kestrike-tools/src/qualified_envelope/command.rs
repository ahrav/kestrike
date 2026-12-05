//! The command reads `asan` or `qemu` and its options, writes the envelope of
//! [`envelope`](super::envelope) as JSON with a line feed on standard output, and returns 0. A usage
//! fault writes the refusing reader's usage and `<program>: error: <message>` on standard error, the
//! program `qualified-envelope`, `qualified-envelope asan` or `qualified-envelope qemu`, and returns 2;
//! a refusal or a fault of the writer writes `qualified-envelope: <sentence>` on standard error and
//! returns 1; a failed write to a standard stream returns 120.

use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::path::Path;

use crate::args::{
    Commands, Kind, Opt, Parsed, Prefixes, Reader, Values, Word, any, integer, integer_check,
};
use crate::json::Integer;
use crate::stream::Unbuffered;
use crate::text::{Text, text};

use super::measurement::{ACCELERATORS, Domain};
use super::writer::{Accel, Args, AsanArgs, QemuArgs, Run, envelope, envelope_text};

const TOOL: &str = "qualified-envelope";
const STREAM_FAILED: u8 = 120;

const HELP: &str = concat!(
    "usage: qualified-envelope [-h] {asan,qemu} ...\n\n",
    "Write an enveloped domain's envelope.\n\n",
    "positional arguments:\n",
    "  {asan,qemu}\n\n",
    "optional arguments:\n",
    "  -h, --help   show this help message and exit\n",
);
const ASAN_HELP: &str = concat!(
    "usage: qualified-envelope asan [-h] --record RECORD --bindings BINDINGS\n",
    "                               --target TARGET --rustflags RUSTFLAGS\n",
    "                               --sanitizer SANITIZER --compilers COMPILERS\n",
    "                               --configure CONFIGURE --archives ARCHIVES\n",
    "                               --lineage LINEAGE --runtime RUNTIME --rustc\n",
    "                               RUSTC --llvm LLVM --build-minutes BUILD_MINUTES\n",
    "                               --run-minutes RUN_MINUTES\n\n",
    "optional arguments:\n",
    "  -h, --help            show this help message and exit\n",
    "  --record RECORD\n",
    "  --bindings BINDINGS\n",
    "  --target TARGET\n",
    "  --rustflags RUSTFLAGS\n",
    "  --sanitizer SANITIZER\n",
    "  --compilers COMPILERS\n",
    "  --configure CONFIGURE\n",
    "  --archives ARCHIVES\n",
    "  --lineage LINEAGE\n",
    "  --runtime RUNTIME\n",
    "  --rustc RUSTC\n",
    "  --llvm LLVM\n",
    "  --build-minutes BUILD_MINUTES\n",
    "  --run-minutes RUN_MINUTES\n",
);
const QEMU_HELP: &str = concat!(
    "usage: qualified-envelope qemu [-h] --artifact ARTIFACT --compilers COMPILERS\n",
    "                               --configure CONFIGURE --lineage LINEAGE\n",
    "                               --host-kernel HOST_KERNEL --host-machine\n",
    "                               HOST_MACHINE --runner RUNNER --inputs INPUTS\n",
    "                               --executable EXECUTABLE --initrd INITRD --accel\n",
    "                               {kvm,tcg} --cpus CPUS --memory-mib MEMORY_MIB\n",
    "                               --backing-mib BACKING_MIB --handshake-minutes\n",
    "                               HANDSHAKE_MINUTES --run-minutes RUN_MINUTES\n\n",
    "optional arguments:\n",
    "  -h, --help            show this help message and exit\n",
    "  --artifact ARTIFACT\n",
    "  --compilers COMPILERS\n",
    "  --configure CONFIGURE\n",
    "  --lineage LINEAGE\n",
    "  --host-kernel HOST_KERNEL\n",
    "  --host-machine HOST_MACHINE\n",
    "  --runner RUNNER\n",
    "  --inputs INPUTS\n",
    "  --executable EXECUTABLE\n",
    "  --initrd INITRD\n",
    "  --accel {kvm,tcg}\n",
    "  --cpus CPUS\n",
    "  --memory-mib MEMORY_MIB\n",
    "  --backing-mib BACKING_MIB\n",
    "  --handshake-minutes HANDSHAKE_MINUTES\n",
    "  --run-minutes RUN_MINUTES\n",
);

const HELP_ROW: Opt = Opt {
    names: &["-h", "--help"],
    kind: Kind::Help,
};

const fn required(names: &'static [&'static str], check: fn(&Text) -> Result<(), String>) -> Opt {
    Opt {
        names,
        kind: Kind::Value {
            required: true,
            check,
        },
    }
}

const ASAN: [Opt; 15] = [
    HELP_ROW,
    required(&["--record"], any),
    required(&["--bindings"], any),
    required(&["--target"], any),
    required(&["--rustflags"], any),
    required(&["--sanitizer"], any),
    required(&["--compilers"], any),
    required(&["--configure"], any),
    required(&["--archives"], any),
    required(&["--lineage"], any),
    required(&["--runtime"], any),
    required(&["--rustc"], any),
    required(&["--llvm"], any),
    required(&["--build-minutes"], integer_check),
    required(&["--run-minutes"], integer_check),
];

const QEMU: [Opt; 17] = [
    HELP_ROW,
    required(&["--artifact"], any),
    required(&["--compilers"], any),
    required(&["--configure"], any),
    required(&["--lineage"], any),
    required(&["--host-kernel"], any),
    required(&["--host-machine"], any),
    required(&["--runner"], any),
    required(&["--inputs"], any),
    required(&["--executable"], any),
    required(&["--initrd"], any),
    required(&["--accel"], accel_check),
    required(&["--cpus"], integer_check),
    required(&["--memory-mib"], integer_check),
    required(&["--backing-mib"], integer_check),
    required(&["--handshake-minutes"], integer_check),
    required(&["--run-minutes"], integer_check),
];

fn accel(text: &Text) -> Option<Accel> {
    text.to_str().and_then(Accel::from_name)
}

fn accel_check(text: &Text) -> Result<(), String> {
    if accel(text).is_some() {
        return Ok(());
    }
    let choices: Vec<String> = ACCELERATORS
        .iter()
        .map(|name| Text::from(*name).repr())
        .collect();
    Err(format!(
        "invalid choice: {} (choose from {})",
        text.repr(),
        choices.join(", ")
    ))
}

/// `run` writes help and the envelope to descriptor 1 and every usage text and refusal line to
/// descriptor 2. `run` returns 0 on success, 1 for a refusal or writer fault, 2 for a usage fault, and
/// 120 for a failed standard-stream write. Help uses only built-in text; an envelope reads
/// `GITHUB_RUN_ATTEMPT`, `GITHUB_RUN_ID` and the measurement of its domain under the resolved `top`.
/// Where SIGXFSZ is unblocked at its default action, a write past the soft file size limit ends the
/// process; where the signal is caught or blocked, that write fails and `run` returns 120.
/// `run` writes its texts as UTF-8 bytes and reads an integer option of at most 4,300 digits, leading
/// zeros counted. A standard stream closed at the start reads as the null device.
pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let (stdout, stderr) = (io::stdout(), io::stderr());
    command(
        top,
        args,
        &mut Unbuffered(stdout.as_fd()),
        &mut Unbuffered(stderr.as_fd()),
    )
}

fn usage(help: &str) -> &str {
    help.split_once("\n\n").map_or(help, |(usage, _)| usage)
}

fn command(top: &Path, args: &[OsString], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let words = [
        Word {
            word: "asan",
            reader: Reader::new(
                "qualified-envelope asan",
                usage(ASAN_HELP),
                ASAN_HELP,
                Prefixes::Select,
                &ASAN,
            ),
        },
        Word {
            word: "qemu",
            reader: Reader::new(
                "qualified-envelope qemu",
                usage(QEMU_HELP),
                QEMU_HELP,
                Prefixes::Select,
                &QEMU,
            ),
        },
    ];
    let printed = match Commands::named(TOOL, usage(HELP), HELP, "domain", &words).parse(args) {
        Parsed::Help(text) => text,
        Parsed::Refused { code, text } => {
            return written(err, &text).map_or(STREAM_FAILED, |()| code);
        }
        Parsed::Run((word, values)) => {
            let domain =
                Domain::from_name(words[word].word).expect("each command word names a domain");
            match enveloped(top, domain, &values) {
                Ok(text) => text,
                Err(sentence) => {
                    let line = format!("{TOOL}: {sentence}\n");
                    return written(err, &line).map_or(STREAM_FAILED, |()| 1);
                }
            }
        }
    };
    match written(out, &printed) {
        Ok(()) => 0,
        Err(error) => {
            let line = format!("{TOOL}: standard output: {error}\n");
            let _ = written(err, &line);
            STREAM_FAILED
        }
    }
}

/// The reader requires every option of `values` and has checked each integer and the accelerator.
fn enveloped(top: &Path, domain: Domain, values: &Values) -> Result<String, String> {
    let value = |name: &str| {
        Text::from_os(
            values
                .get(name)
                .unwrap_or_else(|| panic!("the reader requires {name}")),
        )
    };
    let number = |name: &str| -> Integer {
        integer(&value(name)).unwrap_or_else(|_| panic!("the reader checked {name}"))
    };
    let args = match domain {
        Domain::Asan => Args::Asan(AsanArgs {
            record: value("--record"),
            bindings: value("--bindings"),
            target: value("--target"),
            rustflags: value("--rustflags"),
            sanitizer: value("--sanitizer"),
            compilers: value("--compilers"),
            configure: value("--configure"),
            archives: value("--archives"),
            lineage: value("--lineage"),
            runtime: value("--runtime"),
            rustc: value("--rustc"),
            llvm: value("--llvm"),
            build_minutes: number("--build-minutes"),
            run_minutes: number("--run-minutes"),
        }),
        Domain::Qemu => Args::Qemu(QemuArgs {
            artifact: value("--artifact"),
            compilers: value("--compilers"),
            configure: value("--configure"),
            lineage: value("--lineage"),
            host_kernel: value("--host-kernel"),
            host_machine: value("--host-machine"),
            runner: value("--runner"),
            accel: accel(&value("--accel")).expect("the reader checked --accel"),
            inputs: value("--inputs"),
            executable: value("--executable"),
            initrd: value("--initrd"),
            cpus: number("--cpus"),
            memory_mib: number("--memory-mib"),
            backing_mib: number("--backing-mib"),
            handshake_minutes: number("--handshake-minutes"),
            run_minutes: number("--run-minutes"),
        }),
    };
    let top = fs::canonicalize(top).map_err(|error| {
        text!(
            "the top ",
            top.as_os_str(),
            " does not resolve: ",
            error.to_string()
        )
        .to_string()
    })?;
    let measurement = top
        .join("verification")
        .join(domain.name())
        .join("measurement.json");
    let run = Run {
        attempt: variable("GITHUB_RUN_ATTEMPT"),
        id: variable("GITHUB_RUN_ID"),
    };
    let written = envelope(&args, &top, &run, &Text::from_os(measurement.as_os_str()))
        .map_err(|refusal| refusal.to_string())?;
    Ok(format!("{}\n", envelope_text(&written)))
}

fn variable(name: &str) -> Option<Text> {
    std::env::var_os(name).map(|value| Text::from_os(&value))
}

fn written(stream: &mut dyn Write, text: &str) -> io::Result<()> {
    stream.write_all(text.as_bytes())?;
    stream.flush()
}
