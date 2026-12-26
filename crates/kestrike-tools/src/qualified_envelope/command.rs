//! The command trusts the resolved checkout root and the input paths its caller supplies.
//! Argument faults take precedence over file reads.

use std::ffi::OsString;
use std::io::Write;
use std::path::Path;

use super::records::read_json_bounded;
use super::steps::{STEPS, step_minutes};
use super::{
    Accel, ArchiveRows, Args, AsanArgs, Basis, Domain, QemuArgs, Refusal, Run, envelope,
    envelope_text,
};
use crate::args::{
    Commands, Kind, Opt, Parsed, Prefixes, Reader, Reads, Values, Word, any, integer,
    integer_check, unrecognized,
};
use crate::json::Value;
use crate::text::{Text, escaped};

const TOOL: &str = "qualified-envelope";
const STREAM_FAILED: u8 = 120;
/// Step deadlines use a depth bound independent of the envelope writer.
const NESTING_BOUND: usize = 256;
const HELP: Opt = Opt {
    names: &["-h", "--help"],
    kind: Kind::Help,
};
macro_rules! option {
    ($name:literal, $check:ident) => {
        option!($name, $check, true)
    };
    ($name:literal, $check:ident, $required:literal) => {
        Opt {
            names: &[$name],
            kind: Kind::Value {
                required: $required,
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
    option!("--archive-rows", any, false),
    option!("--archive-rows-sha256", any, false),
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
    option!("--archive-rows", any, false),
    option!("--archive-rows-sha256", any, false),
];

fn accel(value: &Text) -> Result<(), String> {
    value
        .to_str()
        .and_then(Accel::from_name)
        .map(drop)
        .ok_or_else(|| {
            format!(
                "invalid choice: {} (choose from '{}')",
                value.repr(),
                Accel::ALL.map(Accel::name).join("', '")
            )
        })
}

fn arguments(domain: Domain, values: Values) -> Result<Args, Refusal> {
    let field = |name| Text::from_os(values.get(name).expect("each envelope option is required"));
    let number = |name| integer(&field(name)).expect("the option reader checked the integer");
    let archive_rows = match (
        values.get("--archive-rows"),
        values.get("--archive-rows-sha256"),
    ) {
        (Some(path), Some(measured)) => Some(ArchiveRows {
            path: Text::from_os(path),
            measured: Text::from_os(measured),
        }),
        (None, None) => None,
        _ => {
            return Err(Refusal::Sentence(Text::from(
                "a run names --archive-rows and --archive-rows-sha256 together, and this run names one",
            )));
        }
    };
    Ok(match domain {
        Domain::Asan => Args::Asan(AsanArgs {
            record: field("--record"),
            bindings: field("--bindings"),
            target: field("--target"),
            rustflags: field("--rustflags"),
            sanitizer: field("--sanitizer"),
            compilers: field("--compilers"),
            configure: field("--configure"),
            archives: field("--archives"),
            archive_rows,
            lineage: field("--lineage"),
            runtime: field("--runtime"),
            rustc: field("--rustc"),
            llvm: field("--llvm"),
            build_minutes: number("--build-minutes"),
            run_minutes: number("--run-minutes"),
        }),
        Domain::Qemu => Args::Qemu(QemuArgs {
            artifact: field("--artifact"),
            archive_rows,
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
    })
}

fn measurement(top: &Path, lane: Domain) -> Text {
    let path = top
        .join("verification")
        .join(lane.name())
        .join("measurement.json");
    Text::from_os(path.as_os_str())
}

fn usage(word: &str, options: &[Opt]) -> String {
    let mut usage = format!("usage: {TOOL} {word} [-h]");
    for opt in &options[1..] {
        let required = matches!(opt.kind, Kind::Value { required: true, .. });
        let (open, close) = if required { ("", "") } else { ("[", "]") };
        usage.push_str(&format!(" {open}{} VALUE{close}", opt.names[0]));
    }
    usage
}

/// Before the first separator, help and an invalid lane take precedence over missing
/// positions, then leftover words. The reader skips a first separator immediately
/// following the step and treats every later separator as a positional value.
fn minutes(
    lanes: &[&str],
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
                        "argument lane: invalid choice: {} (choose from '{}')",
                        Text::from_os(arg).repr(),
                        lanes.join("', '")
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

fn lane_names(names: impl Iterator<Item = &'static str>) -> Vec<&'static str> {
    names
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn execute(argv: &[OsString], top: &Path, run: &Run) -> Parsed<Result<Value, Refusal>> {
    let select = |name, usage, help, opts| Reader::new(name, usage, help, Prefixes::Select, opts);
    let lanes = lane_names(STEPS.iter().map(|row| row.0.name()));
    let min = format!("usage: {TOOL} minutes [-h] {{{}}} STEP", lanes.join(","));
    let min_help = format!("{min}\n");
    let sub = select("qualified-envelope minutes", &min, &min_help, &[HELP]);
    let (asan, qemu) = (usage("asan", ASAN), usage("qemu", QEMU));
    let (a_help, q_help) = (format!("{asan}\n"), format!("{qemu}\n"));
    let words = [
        (
            "asan",
            select("qualified-envelope asan", &asan, &a_help, ASAN),
        ),
        (
            "qemu",
            select("qualified-envelope qemu", &qemu, &q_help, QEMU),
        ),
        ("minutes", sub),
    ]
    .map(|(word, reader)| Word { word, reader });
    let step_word = &words[2];
    let choices = words.each_ref().map(|w| w.word).join(",");
    let top_usage = format!("usage: {TOOL} [-h] {{{choices}}}");
    let top_help = format!("{top_usage}\n\nWrite an enveloped domain's envelope.\n");
    let reader = select(TOOL, &top_usage, &top_help, &[HELP]);
    // The two positional arguments require the step reader before ordinary option parsing.
    if let Some(at) = argv
        .iter()
        .position(|arg| reader.reads(arg) != Ok(Reads::Unknown))
        && argv[at] == step_word.word
    {
        let sub = &step_word.reader;
        return minutes(&lanes, &argv[at + 1..], &argv[..at], &reader, sub).map(
            |(domain, step)| {
                let path = measurement(top, domain);
                let value = read_json_bounded(&path, "measurement", Some(NESTING_BOUND))?;
                step_minutes(Basis::at(&value, domain, &path)?, &step).map(Value::Integer)
            },
        );
    }
    Commands::with_destination(TOOL, &top_usage, &top_help, &words, "domain")
        .parse(argv)
        .map(|(index, values)| {
            let domain = Domain::from_name(words[index].word).expect("minutes has its own reader");
            let path = measurement(top, domain);
            envelope(&arguments(domain, values)?, top, run, &path)
        })
}

/// `argv` starts after the tool name. The resolved `top` locates checkout inputs;
/// relative option paths use the working directory. [`Run`] supplies the envelope identity.
/// Success and help go to `out` (0); refusals and faults (1) and usage errors (2) go to `err`.
/// A write or flush error returns 120, with a best-effort diagnostic for an `out` error.
/// The caller owns signal dispositions, including the file-size-limit signal.
pub fn command(
    argv: &[OsString],
    top: &Path,
    run: &Run,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    fn written(stream: &mut dyn Write, text: std::fmt::Arguments<'_>) -> std::io::Result<()> {
        stream.write_fmt(text).and_then(|()| stream.flush())
    }
    let success = match execute(argv, top, run) {
        Parsed::Run(Ok(value)) => match envelope_text(&value) {
            Ok(text) => written(out, format_args!("{text}\n")),
            Err(error) => {
                return written(err, format_args!("{TOOL}: {error}\n"))
                    .map_or(STREAM_FAILED, |()| 1);
            }
        },
        Parsed::Help(text) => written(out, format_args!("{text}")),
        Parsed::Run(Err(reason)) => {
            let message = match reason {
                Refusal::Fault(fault) => escaped(&fault.to_string()),
                Refusal::Sentence(sentence) => sentence.to_string(),
            };
            return written(err, format_args!("{TOOL}: {message}\n")).map_or(STREAM_FAILED, |()| 1);
        }
        Parsed::Refused { code, text } => {
            return written(err, format_args!("{text}")).map_or(STREAM_FAILED, |()| code);
        }
    };
    if let Err(error) = success {
        let _ = written(err, format_args!("{TOOL}: standard output: {error}\n"));
        return STREAM_FAILED;
    }
    0
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
