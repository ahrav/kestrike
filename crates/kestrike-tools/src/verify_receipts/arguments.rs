//! Ambiguous options take precedence over the command word, which takes precedence over later help.

use std::ffi::{OsStr, OsString};

use super::policy::EVENT_HEAVY;

#[cfg(target_os = "linux")]
use super::report::Output;
use super::report::TOOL;
use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, Reads, Values, any};
use crate::text::Text;

const USAGE: &str = "usage: verify-receipts [options] {admit,receipt,credit,aggregate,gate}";
const HELP: &str = "usage: verify-receipts [options] {admit,receipt,credit,aggregate,gate}\n\n\
    Admit obligation records and credit them from lane receipts.\n\n\
    options: --lanes --event --action --run --run-attempt --job --module --evidence --revision\n\
    --receipt --read-only --base --ledger\n\n\
    admit --ledger PATH, once for each ledger, reads the ledger at PATH, a path below the\n\
    checkout's top, and refuses an entry whose link to a record of verification/obligations.json\n\
    does not resolve. A verification ledger holds rows, each with the judge that names its record;\n\
    a formal ledger holds targets and properties, a property naming its record in intent.ref. A\n\
    file of another form is refused by name. With no --ledger, admit reads each ledger that a line\n\
    of verification/ledgers.txt names, and no ledger where that file is absent or empty. With\n\
    --base REF, admit also holds each ledger it reads and, with no --ledger, the list to the merge\n\
    base of REF and HEAD.\n";

pub(super) const COMMANDS: [&str; 5] = ["admit", "receipt", "credit", "aggregate", "gate"];

const fn value(names: &'static [&'static str]) -> Opt {
    Opt {
        names,
        kind: Kind::Value {
            required: false,
            check: any,
        },
    }
}

const OPTIONS: &[Opt] = &[
    Opt {
        names: &["-h", "--help"],
        kind: Kind::Help,
    },
    Opt {
        names: &["command"],
        kind: Kind::Positional,
    },
    value(&["--lanes"]),
    value(&["--event"]),
    value(&["--action"]),
    value(&["--run"]),
    value(&["--run-attempt"]),
    value(&["--job"]),
    value(&["--module"]),
    value(&["--evidence"]),
    value(&["--revision"]),
    value(&["--receipt"]),
    Opt {
        names: &["--read-only"],
        kind: Kind::Flag,
    },
    value(&["--base"]),
    Opt {
        names: &["--ledger"],
        kind: Kind::Repeated { check: any },
    },
];

/// `refused` returns the reader's diagnostic for `message` with exit code 2.
#[cfg(target_os = "linux")]
pub(super) fn refused(message: String) -> Output {
    let reader = Reader::new(TOOL, USAGE, HELP, Prefixes::Select, OPTIONS);
    match reader.refuse::<Values>(message) {
        Parsed::Refused { code, text } => Output::diagnostic(code, text),
        _ => Output::diagnostic(2, String::new()),
    }
}

/// `taken_as_values` tells whether the command's reader takes each of `words` as a value: not as
/// an option of its table, an unknown option, a prefix of several options or the `--` that ends
/// the options. Its one caller, the pointer rule's reading of a judge, is compiled on Linux alone.
#[cfg(target_os = "linux")]
pub(super) fn taken_as_values(words: &[&str]) -> bool {
    let reader = Reader::new(TOOL, USAGE, HELP, Prefixes::Select, OPTIONS);
    let value = |word: &&str| matches!(reader.reads(OsStr::new(word)), Ok(Reads::Value));
    words.iter().all(value)
}

/// Finding the command before a later refusal can take one parse per argument.
/// Classifying each growing prefix costs quadratic work in the supplied argument count.
pub(super) fn parse(args: &[OsString]) -> Parsed<Values> {
    let reader = Reader::new(TOOL, USAGE, HELP, Prefixes::Select, OPTIONS);
    for arg in args {
        match reader.reads(arg) {
            Ok(Reads::End) => break,
            Err(reason) => return reader.refuse(reason),
            Ok(_) => (),
        }
    }
    for end in 1..=args.len() {
        match reader.parse_known(&args[..end]) {
            Parsed::Help(_) => break,
            Parsed::Refused { .. } => continue,
            Parsed::Run((values, _)) => {
                let word = values
                    .get("command")
                    .expect("command is a required positional");
                if !COMMANDS.iter().any(|command| word == *command) {
                    return reader.refuse(format!(
                        "argument command: invalid choice: {} (choose from 'admit', 'receipt', 'credit', 'aggregate', 'gate')",
                        Text::from_os(word).repr()
                    ));
                }
                break;
            }
        }
    }
    match reader.parse(args) {
        Parsed::Run(values) => match checked(&values) {
            Some(reason) => reader.refuse(reason),
            None => Parsed::Run(values),
        },
        parsed => parsed,
    }
}

fn present(values: &Values, name: &str) -> bool {
    values.get(name).is_some_and(|value| !value.is_empty())
}

/// `checked` returns the first argument error in this order: `--base`, then `--ledger`, on a
/// command other than `admit`; for `aggregate`, missing `--lanes` or an unrecognized or missing
/// `--event`, then a missing or empty `--revision`, `--run`, or `--run-attempt`; for `receipt` and
/// `credit`, missing `--job` or `--evidence`; then, for `admit` as well, missing `--module` for
/// jobs `loom`, `genmc`, `kani`, or `tlc`.
fn checked(values: &Values) -> Option<String> {
    let command = values.get("command")?;
    if values.get("--base").is_some() && command != "admit" {
        return Some("--base names the commit admit compares the catalog with".into());
    }
    if values.get("--ledger").is_some() && command != "admit" {
        return Some("--ledger names a ledger admit reads".into());
    }
    if command == "gate" {
        return None;
    }
    if command == "aggregate" {
        let event = values.get("--event");
        let known = EVENT_HEAVY
            .iter()
            .any(|(name, _)| event == Some(OsStr::new(name)));
        if values.get("--lanes").is_none() || !known {
            return Some(
                "aggregate needs --lanes and --event, one of ['pull_request', 'push', 'schedule', 'workflow_dispatch']"
                    .into(),
            );
        }
        if !(present(values, "--revision")
            && present(values, "--run")
            && present(values, "--run-attempt"))
        {
            return Some("aggregate needs the expected --revision, --run and --run-attempt".into());
        }
        return None;
    }
    let admit = command == "admit";
    let command = Text::from_os(command);
    if !admit && (values.get("--job").is_none() || values.get("--evidence").is_none()) {
        return Some(format!("{command} needs --job and --evidence"));
    }
    let job = values.get("--job").map(Text::from_os)?;
    let modular = ["loom", "genmc", "kani", "tlc"]
        .iter()
        .any(|name| job == *name);
    (modular && values.get("--module").is_none()).then(|| format!("the {job} job needs --module"))
}
