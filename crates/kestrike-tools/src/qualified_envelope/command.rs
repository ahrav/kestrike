//! The command reads `asan` or `qemu` and its options, writes the envelope of
//! [`envelope`](super::envelope) as JSON with a line feed on standard output, and returns 0. A usage
//! fault writes the usage and `qualified-envelope: error: <message>` on standard error and returns 2;
//! a refusal or a fault of the writer writes `qualified-envelope: <sentence>` on standard error and
//! returns 1; a failed write to a standard stream returns 120.

use std::ffi::{OsStr, OsString};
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

use super::measurement::ACCELERATORS;
use super::writer::{Accel, Args, AsanArgs, QemuArgs, Run, envelope, envelope_text};

const TOOL: &str = "qualified-envelope";
const STREAM_FAILED: u8 = 120;

const USAGE: &str = "usage: qualified-envelope [-h] {asan,qemu} ...";
const HELP: &str = concat!(
    "usage: qualified-envelope [-h] {asan,qemu} ...\n\n",
    "Write an enveloped domain's envelope.\n\n",
    "positional arguments:\n",
    "  {asan,qemu}\n\n",
    "optional arguments:\n",
    "  -h, --help   show this help message and exit\n",
);
const ASAN_USAGE: &str = concat!(
    "usage: qualified-envelope asan [-h] --record RECORD --bindings BINDINGS\n",
    "                               --target TARGET --rustflags RUSTFLAGS\n",
    "                               --sanitizer SANITIZER --compilers COMPILERS\n",
    "                               --configure CONFIGURE --archives ARCHIVES\n",
    "                               --lineage LINEAGE --runtime RUNTIME --rustc\n",
    "                               RUSTC --llvm LLVM --build-minutes BUILD_MINUTES\n",
    "                               --run-minutes RUN_MINUTES",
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
const QEMU_USAGE: &str = concat!(
    "usage: qualified-envelope qemu [-h] --artifact ARTIFACT --compilers COMPILERS\n",
    "                               --configure CONFIGURE --lineage LINEAGE\n",
    "                               --host-kernel HOST_KERNEL --host-machine\n",
    "                               HOST_MACHINE --runner RUNNER --inputs INPUTS\n",
    "                               --executable EXECUTABLE --initrd INITRD --accel\n",
    "                               {kvm,tcg} --cpus CPUS --memory-mib MEMORY_MIB\n",
    "                               --backing-mib BACKING_MIB --handshake-minutes\n",
    "                               HANDSHAKE_MINUTES --run-minutes RUN_MINUTES",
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
    [Accel::Kvm, Accel::Tcg]
        .into_iter()
        .find(|accel| *text == accel.name())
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

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let (stdout, stderr) = (io::stdout(), io::stderr());
    command(
        top,
        args,
        &mut Unbuffered(stdout.as_fd()),
        &mut Unbuffered(stderr.as_fd()),
    )
}

fn command(top: &Path, args: &[OsString], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let words = [
        Word {
            word: "asan",
            reader: Reader::new(
                "qualified-envelope asan",
                ASAN_USAGE,
                ASAN_HELP,
                Prefixes::Select,
                &ASAN,
            ),
        },
        Word {
            word: "qemu",
            reader: Reader::new(
                "qualified-envelope qemu",
                QEMU_USAGE,
                QEMU_HELP,
                Prefixes::Select,
                &QEMU,
            ),
        },
    ];
    let printed = match Commands::named(TOOL, USAGE, HELP, "domain", &words).parse(args) {
        Parsed::Help(text) => text,
        Parsed::Refused { code, text } => {
            return written(err, &text).map_or(STREAM_FAILED, |()| code);
        }
        Parsed::Run((word, values)) => match enveloped(top, words[word].word, &values) {
            Ok(text) => text,
            Err(sentence) => {
                let line = format!("{TOOL}: {sentence}\n");
                return written(err, &line).map_or(STREAM_FAILED, |()| 1);
            }
        },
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
fn enveloped(top: &Path, word: &str, values: &Values) -> Result<String, String> {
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
    let args = match word {
        "asan" => Args::Asan(AsanArgs {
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
        _ => Args::Qemu(QemuArgs {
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
    let measurement = top.join("verification").join(word).join("measurement.json");
    let run = Run {
        attempt: variable("GITHUB_RUN_ATTEMPT"),
        id: variable("GITHUB_RUN_ID"),
    };
    let written = envelope(&args, &top, &run, &Text::from_os(measurement.as_os_str()))
        .map_err(|refusal| refusal.to_string())?;
    Ok(format!("{}\n", envelope_text(&written)))
}

fn variable(name: &str) -> Option<Text> {
    std::env::var_os(name).map(|value| Text::from_os(OsStr::new(&value)))
}

fn written(stream: &mut dyn Write, text: &str) -> io::Result<()> {
    stream.write_all(text.as_bytes())?;
    stream.flush()
}
