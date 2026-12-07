//! The command trusts the resolved checkout root and the input paths its caller supplies.
//! Argument faults take precedence over file reads.

use std::ffi::OsString;
use std::io::Write;
use std::path::Path;

use super::records::read_json;
use super::steps::{STEPS, step_minutes};
use super::{ACCELERATORS, Accel, Args, AsanArgs, Basis, Domain, QemuArgs, Refusal, Run, envelope};
use crate::args::{
    Commands, Kind, Opt, Parsed, Prefixes, Reader, Reads, Values, Word, any, integer,
    integer_check, unrecognized,
};
use crate::json::{self, Value};
use crate::text::{Text, escaped};

const TOOL: &str = "qualified-envelope";
const TOP: &str = "usage: qualified-envelope [-h] {asan,qemu,minutes}";
const STREAM_FAILED: u8 = 120;
/// The minutes measurement counts one nesting level for each enclosing object or array.
const NESTING_BOUND: usize = 256;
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
                "invalid choice: {} (choose from '{}')",
                value.repr(),
                ACCELERATORS.join("', '")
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
    let path = top
        .join("verification")
        .join(lane.name())
        .join("measurement.json");
    Text::from_os(path.as_os_str())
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

/// Before the first separator, help and an invalid lane take precedence over missing
/// positions, which in turn take precedence over leftover words. A separator behind
/// a step belongs to the leftovers only when another word separates it from the step.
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

fn within_bound(value: &Value) -> bool {
    let mut stack: Vec<Box<dyn Iterator<Item = &Value>>> = vec![Box::new(std::iter::once(value))];
    while let Some(items) = stack.last_mut() {
        let child: Box<dyn Iterator<Item = &Value>> = match items.next() {
            None => {
                stack.pop();
                continue;
            }
            Some(Value::Array(a)) => Box::new(a.iter()),
            Some(Value::Object(o)) => Box::new(o.iter().map(|(_, v)| v)),
            _ => continue,
        };
        if stack.len() > NESTING_BOUND {
            return false;
        }
        stack.push(child);
    }
    true
}

fn execute(argv: &[OsString], top: &Path, run: &Run) -> Parsed<Result<String, Refusal>> {
    let top_help = format!("{TOP}\n\nWrite an enveloped domain's envelope.\n");
    let select = |name, usage, help, opts| Reader::new(name, usage, help, Prefixes::Select, opts);
    let reader = select(TOOL, TOP, &top_help, &[HELP]);
    let mut lanes: Vec<_> = STEPS.iter().map(|row| row.0.name()).collect();
    lanes.sort_unstable();
    lanes.dedup();
    let min = format!("usage: {TOOL} minutes [-h] {{{}}} STEP", lanes.join(","));
    let min_help = format!("{min}\n");
    let sub = select("qualified-envelope minutes", &min, &min_help, &[HELP]);
    if let Some(at) = argv
        .iter()
        .position(|arg| reader.reads(arg) != Ok(Reads::Unknown))
        && argv[at] == "minutes"
    {
        return minutes(&lanes, &argv[at + 1..], &argv[..at], &reader, &sub).map(
            |(domain, step)| {
                let path = measurement(top, domain);
                let value = read_json(&path, "measurement")?;
                if !within_bound(&value) {
                    return Err(Refusal::Sentence(Text::from(format!(
                        "unreadable measurement {path}: JSON nesting exceeds {NESTING_BOUND} levels"
                    ))));
                }
                let basis = Basis::at(&value, domain, &path)?;
                step_minutes(basis, &step).map(|bound| bound.to_string())
            },
        );
    }
    let (asan, qemu) = (usage("asan", ASAN), usage("qemu", QEMU));
    let (a_help, q_help) = (format!("{asan}\n"), format!("{qemu}\n"));
    let words = [
        Word {
            word: "asan",
            reader: select("qualified-envelope asan", &asan, &a_help, ASAN),
        },
        Word {
            word: "qemu",
            reader: select("qualified-envelope qemu", &qemu, &q_help, QEMU),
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
            let value = envelope(
                &arguments(domain, values),
                top,
                run,
                &measurement(top, domain),
            )?;
            json::try_indented_by_nonfinite(&value, 2)
                .map_err(|e| Refusal::Sentence(Text::from(e.to_string())))
        })
}

/// `argv` starts after the tool name. The resolved `top` selects the measurement;
/// relative input options use the working directory. [`Run`] supplies the envelope identity.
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
        Parsed::Run(Ok(text)) => written(out, format_args!("{text}\n")),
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
