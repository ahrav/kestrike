//! Ambiguous options take precedence over the command word, which takes precedence over later help.

use std::ffi::OsString;

use super::report::TOOL;
use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, Reads, Values, any};
use crate::text::Text;

const USAGE: &str = "usage: verify-receipts [options] gate";
const HELP: &str = "usage: verify-receipts [options] gate\n\nJudge the CI jobs for --event EVENT and --action ACTION.\n\
    gate refuses --base and accepts the following options without reading their values:\n\
    --lanes --run --run-attempt --job --module --evidence --revision --receipt --read-only\n";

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
];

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
                if word != "gate" {
                    return reader.refuse(format!(
                        "argument command: invalid choice: {} (choose from 'gate')",
                        Text::from_os(word).repr()
                    ));
                }
                break;
            }
        }
    }
    match reader.parse(args) {
        Parsed::Run(values) if values.get("--base").is_some() => {
            reader.refuse("--base names the commit admit compares the catalog with".into())
        }
        parsed => parsed,
    }
}
