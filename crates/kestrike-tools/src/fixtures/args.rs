//! The fixture writer's command line follows `argparse`'s conventions. It takes the required options
//! `--quint` and `--output` and the help option `-h`/`--help`.
//!
//! `--quint` and `--output` accept a value in the next argument or after `=`, where any text is the value,
//! the empty string and `--` included. A unique long-option prefix selects the matching option, and a
//! repeated option keeps its last value. The text of [`Parsed::Refused`] is the usage line and
//! `<tool>: error: <message>`, and its code is 2.

use std::ffi::OsString;
use std::time::Duration;

use crate::args::{Kind, Opt, Prefixes, Reader, Values, any, integer, integer_check};
use crate::json::Integer;
use crate::text::Text;

#[derive(Debug, PartialEq, Eq)]
pub struct Options {
    pub quint: OsString,
    pub output: OsString,
}

pub type Parsed = crate::args::Parsed<Options>;

const OPTIONS: [Opt; 3] = [
    Opt {
        names: &["-h", "--help"],
        kind: Kind::Help,
    },
    Opt {
        names: &["--quint"],
        kind: Kind::Value {
            required: true,
            check: any,
        },
    },
    Opt {
        names: &["--output"],
        kind: Kind::Value {
            required: true,
            check: any,
        },
    },
];

pub fn parse(tool: &str, about: &str, args: &[OsString]) -> Parsed {
    let usage = format!("usage: {tool} [-h] --quint QUINT --output OUTPUT");
    let help = format!(
        "{usage}\n\n{about}\n\noptional arguments:\n  -h, --help       show this help message and exit\n  \
         --quint QUINT\n  --output OUTPUT\n"
    );
    let reader = Reader::new(tool, &usage, &help, Prefixes::Select, &OPTIONS);
    reader.parse(args).map(|values| Options {
        quint: required(&values, "--quint"),
        output: required(&values, "--output"),
    })
}

pub(super) struct PooledOptions {
    pub paths: Options,
    pub jobs: usize,
    pub limit: Option<Duration>,
}

const POOLED: [Opt; 5] = [
    OPTIONS[0],
    OPTIONS[1],
    OPTIONS[2],
    Opt {
        names: &["--jobs"],
        kind: Kind::Value {
            required: false,
            check: integer_check,
        },
    },
    Opt {
        names: &["--timeout"],
        kind: Kind::Value {
            required: false,
            check: integer_check,
        },
    },
];

pub(super) fn parse_pooled(
    tool: &str,
    about: &str,
    args: &[OsString],
    limit: Duration,
) -> crate::args::Parsed<PooledOptions> {
    use crate::args::Parsed;
    let usage = format!(
        "usage: {tool} [-h] --quint QUINT --output OUTPUT [--jobs JOBS] [--timeout TIMEOUT]"
    );
    let help = format!(
        "{usage}\n\n{about}\n\noptional arguments:\n  -h, --help       show this help message and exit\n  --quint QUINT\n  --output OUTPUT\n  --jobs JOBS      simultaneous Quint runs\n  --timeout TIMEOUT\n                   seconds per run (default {}); 0 leaves the deadline to the caller\n",
        limit.as_secs()
    );
    let reader = Reader::new(tool, &usage, &help, Prefixes::Select, &POOLED);
    let values = match reader.parse(args) {
        Parsed::Run(values) => values,
        Parsed::Help(text) => return Parsed::Help(text),
        Parsed::Refused { code, text } => return Parsed::Refused { code, text },
    };
    let number = |name| {
        values
            .get(name)
            .map(|value| integer(&Text::from_os(value)).expect("integer check passed"))
    };
    let zero = Integer::from(0u64);
    let (jobs, timeout) = (number("--jobs"), number("--timeout"));
    if jobs.as_ref().is_some_and(|n| n <= &zero) || timeout.as_ref().is_some_and(|n| n < &zero) {
        return reader.refuse("--jobs must be positive and --timeout must not be negative".into());
    }
    let jobs = jobs.map_or_else(
        || crate::cpuinfo::online().map_or(1, |count| count.get().min(8)),
        |n| n.to_string().parse().unwrap_or(usize::MAX),
    );
    let limit = match timeout {
        Some(n) => match n.to_string().parse() {
            Ok(0) => None,
            Ok(seconds) => Some(Duration::from_secs(seconds)),
            Err(_) => return reader.refuse("--timeout exceeds the supported second count".into()),
        },
        None => Some(limit),
    };
    Parsed::Run(PooledOptions {
        paths: Options {
            quint: required(&values, "--quint"),
            output: required(&values, "--output"),
        },
        jobs,
        limit,
    })
}

/// `OPTIONS` marks `name` required, so the reader returns [`Values`] only with a value for it.
fn required(values: &Values, name: &str) -> OsString {
    values
        .get(name)
        .expect("the reader returns the values of a command line that gives each required option")
        .to_owned()
}
