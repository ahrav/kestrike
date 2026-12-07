//! The command trusts the resolved checkout root and the input paths its caller supplies.
//! Argument faults take precedence over file reads.

use std::ffi::OsString;
use std::io::Write;
use std::path::Path;

use super::records::read_json;
use super::steps::{STEPS, step_minutes};
use super::{
    Accel, Args, AsanArgs, Basis, Domain, QemuArgs, Refusal, Run, envelope, envelope_text,
};
use crate::args::{
    Commands, Kind, Opt, Parsed, Prefixes, Reader, Reads, Values, Word, any, integer,
    integer_check, unrecognized,
};
use crate::text::Text;

const TOOL: &str = "qualified-envelope";
const TOP: &str = "usage: qualified-envelope [-h] {asan,qemu,minutes}";
const MIN: &str = "usage: qualified-envelope minutes [-h] {asan} STEP";
const HELP: Opt = Opt {
    names: &["-h", "--help"],
    kind: Kind::Help,
};
macro_rules! option {
    ($name:literal, $check:ident) => {
        Opt {
            names: &[$name],
            kind: Kind::Value {
                required: true,
                check: $check,
            },
        }
    };
}
const ASAN: &[Opt] = &[
    HELP,
    option!("--record", any),
    option!("--bindings", any),
    option!("--target", any),
    option!("--rustflags", any),
    option!("--sanitizer", any),
    option!("--compilers", any),
    option!("--configure", any),
    option!("--archives", any),
    option!("--lineage", any),
    option!("--runtime", any),
    option!("--rustc", any),
    option!("--llvm", any),
    option!("--build-minutes", integer_check),
    option!("--run-minutes", integer_check),
];
const QEMU: &[Opt] = &[
    HELP,
    option!("--artifact", any),
    option!("--compilers", any),
    option!("--configure", any),
    option!("--lineage", any),
    option!("--host-kernel", any),
    option!("--host-machine", any),
    option!("--runner", any),
    option!("--inputs", any),
    option!("--executable", any),
    option!("--initrd", any),
    option!("--accel", accel),
    option!("--cpus", integer_check),
    option!("--memory-mib", integer_check),
    option!("--backing-mib", integer_check),
    option!("--handshake-minutes", integer_check),
    option!("--run-minutes", integer_check),
];

fn accel(value: &Text) -> Result<(), String> {
    value
        .to_str()
        .and_then(Accel::from_name)
        .map(drop)
        .ok_or_else(|| {
            format!(
                "invalid choice: {} (choose from 'kvm', 'tcg')",
                value.repr()
            )
        })
}

fn arguments(domain: Domain, values: Values) -> Args {
    let field = |name| Text::from_os(values.get(name).expect("each envelope option is required"));
    let number = |name| integer(&field(name)).expect("the option reader checked the integer");
    match domain {
        Domain::Asan => Args::Asan(AsanArgs {
            record: field("--record"),
            bindings: field("--bindings"),
            target: field("--target"),
            rustflags: field("--rustflags"),
            sanitizer: field("--sanitizer"),
            compilers: field("--compilers"),
            configure: field("--configure"),
            archives: field("--archives"),
            lineage: field("--lineage"),
            runtime: field("--runtime"),
            rustc: field("--rustc"),
            llvm: field("--llvm"),
            build_minutes: number("--build-minutes"),
            run_minutes: number("--run-minutes"),
        }),
        Domain::Qemu => Args::Qemu(QemuArgs {
            artifact: field("--artifact"),
            compilers: field("--compilers"),
            configure: field("--configure"),
            lineage: field("--lineage"),
            host_kernel: field("--host-kernel"),
            host_machine: field("--host-machine"),
            runner: field("--runner"),
            inputs: field("--inputs"),
            executable: field("--executable"),
            initrd: field("--initrd"),
            accel: field("--accel")
                .to_str()
                .and_then(Accel::from_name)
                .expect("the option reader checked the accelerator"),
            cpus: number("--cpus"),
            memory_mib: number("--memory-mib"),
            backing_mib: number("--backing-mib"),
            handshake_minutes: number("--handshake-minutes"),
            run_minutes: number("--run-minutes"),
        }),
    }
}

fn measurement(top: &Path, lane: Domain) -> Text {
    Text::from_os(
        top.join("verification")
            .join(lane.name())
            .join("measurement.json")
            .as_os_str(),
    )
}

fn usage(word: &str, options: &[Opt]) -> String {
    let mut usage = format!("usage: {TOOL} {word} [-h]");
    for opt in &options[1..] {
        usage.push(' ');
        usage.push_str(opt.names[0]);
        usage.push_str(" VALUE");
    }
    usage
}

fn minutes(
    args: &[OsString],
    leading: &[OsString],
    top: &Reader<'_>,
    sub: &Reader<'_>,
) -> Parsed<(Domain, Text)> {
    let mut lane = None;
    let mut step = None;
    let mut extras = leading.to_vec();
    let mut ended = false;
    let mut last_step = None;
    for (at, arg) in args.iter().enumerate() {
        match if ended {
            Ok(Reads::Value)
        } else {
            sub.reads(arg)
        } {
            Err(reason) => return sub.refuse(reason),
            Ok(Reads::End) => {
                ended = true;
                if step.is_some() && last_step != at.checked_sub(1) {
                    extras.push(arg.clone());
                }
            }
            Ok(Reads::Option) => {
                return sub
                    .parse(std::slice::from_ref(arg))
                    .map(|_| unreachable!("only help is an option"));
            }
            Ok(Reads::Unknown) => extras.push(arg.clone()),
            Ok(Reads::Value) if lane.is_none() => {
                lane = STEPS
                    .iter()
                    .map(|row| row.0)
                    .find(|domain| arg == domain.name());
                if lane.is_none() {
                    return sub.refuse(format!(
                        "argument lane: invalid choice: {} (choose from 'asan')",
                        Text::from_os(arg).repr()
                    ));
                }
            }
            Ok(Reads::Value) if step.is_none() => {
                step = Some(Text::from_os(arg));
                last_step = Some(at);
            }
            Ok(Reads::Value) => extras.push(arg.clone()),
        }
    }
    match (lane, step) {
        (None, _) => sub.refuse("the following arguments are required: lane, step".into()),
        (_, None) => sub.refuse("the following arguments are required: step".into()),
        (Some(lane), Some(step)) if extras.is_empty() => Parsed::Run((lane, step)),
        _ => top.refuse(unrecognized(&extras)),
    }
}

fn execute(argv: &[OsString], top: &Path, run: &Run) -> Parsed<Result<String, Refusal>> {
    let top_help = format!("{TOP}\n");
    let reader = Reader::new(TOOL, TOP, &top_help, Prefixes::Select, &[HELP]);
    let min_help = format!("{MIN}\n");
    let sub = Reader::new(
        "qualified-envelope minutes",
        MIN,
        &min_help,
        Prefixes::Select,
        &[HELP],
    );
    if let Some(at) = argv
        .iter()
        .position(|arg| reader.reads(arg) != Ok(Reads::Unknown))
        && argv[at] == "minutes"
    {
        return minutes(&argv[at + 1..], &argv[..at], &reader, &sub).map(|(domain, step)| {
            let path = measurement(top, domain);
            let value = read_json(&path, "measurement")?;
            let basis = Basis::at(&value, domain, &path)?;
            step_minutes(basis, &step).map(|bound| bound.to_string())
        });
    }
    let (asan, qemu) = (usage("asan", ASAN), usage("qemu", QEMU));
    let (a_help, q_help) = (format!("{asan}\n"), format!("{qemu}\n"));
    let words = [
        Word {
            word: "asan",
            reader: Reader::new(
                "qualified-envelope asan",
                &asan,
                &a_help,
                Prefixes::Select,
                ASAN,
            ),
        },
        Word {
            word: "qemu",
            reader: Reader::new(
                "qualified-envelope qemu",
                &qemu,
                &q_help,
                Prefixes::Select,
                QEMU,
            ),
        },
        Word {
            word: "minutes",
            reader: sub,
        },
    ];
    Commands::with_destination(TOOL, TOP, &top_help, &words, "domain")
        .parse(argv)
        .map(|(index, values)| {
            let domain = Domain::from_name(words[index].word).expect("minutes has its own reader");
            envelope(
                &arguments(domain, values),
                top,
                run,
                &measurement(top, domain),
            )
            .map(|value| envelope_text(&value))
        })
}

pub fn command(
    argv: &[OsString],
    top: &Path,
    run: &Run,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let (code, text) = match execute(argv, top, run) {
        Parsed::Run(Ok(text)) => (0, format!("{text}\n")),
        Parsed::Run(Err(reason)) => (1, format!("{TOOL}: {reason}\n")),
        Parsed::Help(text) => (0, text),
        Parsed::Refused { code, text } => (code, text),
    };
    if code != 0 {
        return if err
            .write_all(text.as_bytes())
            .and_then(|()| err.flush())
            .is_ok()
        {
            code
        } else {
            120
        };
    }
    if let Err(error) = out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        let _ = writeln!(err, "{TOOL}: standard output: {error}").and_then(|()| err.flush());
        return 120;
    }
    0
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
