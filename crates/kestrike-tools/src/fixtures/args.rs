//! The fixture writer's command line requires `--quint` and `--output`. A writer can also declare a required
//! [`Choice`] before `--output` or an optional [`Flag`] after it in the usage and help.
//!
//! `--quint` and `--output` accept a value in the next argument or after `=`. The `=` form also accepts
//! option-like values such as `--`. A unique long-option prefix selects the matching option, and a
//! repeated option keeps its last value. The text of [`Parsed::Refused`] is the usage line and
//! `<tool>: error: <message>`, and its code is 2.
//!
//! Repeated occurrences leave a flag present. The parser rejects explicit flag values such as `--deep=x`.

use std::ffi::{OsStr, OsString};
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

/// The writer requires one of `choices` as the option's value.
pub struct Choice {
    /// One long name that differs from `--help`, `--quint` and `--output`.
    pub name: &'static [&'static str; 1],
    pub choices: &'static [&'static str],
}

/// The writer's root checks whether its flag appeared before building traces.
pub struct Flag {
    /// One long name that differs from `--help`, `--quint` and `--output`, at most 15 bytes long.
    pub name: &'static [&'static str; 1],
    pub help: &'static str,
}

enum Extra<'a> {
    Choice(&'a Choice),
    Flag(&'a Flag),
}

/// `argparse` starts an option's help two columns behind the longest row, and at column 24 at most.
const HELP_COLUMN: usize = 24;

pub fn parse(tool: &str, about: &str, args: &[OsString]) -> Parsed {
    read(tool, about, None, args).map(|(options, _)| options)
}

/// `parse_chosen` extends [`parse`] with the required option `choice` and returns the entry in
/// `choice.choices` that matches the option's last value.
pub fn parse_chosen(
    tool: &str,
    about: &str,
    choice: &Choice,
    args: &[OsString],
) -> crate::args::Parsed<(Options, &'static str)> {
    read(tool, about, Some(Extra::Choice(choice)), args).map(|(options, values)| {
        let given = required(&values, choice.name[0]);
        let chosen = choice
            .choices
            .iter()
            .copied()
            .find(|entry| OsStr::new(entry) == given)
            .expect("the reader returns a value of the choices for a required choice");
        (options, chosen)
    })
}

/// `parse_flagged` reads the command line as [`parse`] does, and reports whether `flag` appeared.
///
/// # Panics
///
/// `parse_flagged` panics if the flag's name is `--help`, `--quint` or `--output`, is no long option name,
/// or is longer than 15 bytes.
pub fn parse_flagged(
    tool: &str,
    about: &str,
    flag: &Flag,
    args: &[OsString],
) -> crate::args::Parsed<(Options, bool)> {
    read(tool, about, Some(Extra::Flag(flag)), args)
        .map(|(options, values)| (options, values.flag(flag.name[0])))
}

fn read(
    tool: &str,
    about: &str,
    extra: Option<Extra<'_>>,
    args: &[OsString],
) -> crate::args::Parsed<(Options, Values)> {
    let mut options = OPTIONS.to_vec();
    let mut rows = vec![
        ("--quint QUINT".to_owned(), None),
        ("--output OUTPUT".to_owned(), None),
    ];
    match extra {
        Some(Extra::Choice(choice)) => {
            let [name] = choice.name;
            options.insert(
                2,
                Opt {
                    names: choice.name,
                    kind: Kind::Choice {
                        required: true,
                        choices: choice.choices,
                    },
                },
            );
            rows.insert(
                1,
                (format!("{name} {{{}}}", choice.choices.join(",")), None),
            );
        }
        Some(Extra::Flag(flag)) => {
            let [name] = flag.name;
            assert!(
                name.len() <= 15,
                "the flag {name} is longer than the help's column"
            );
            options.push(Opt {
                names: flag.name,
                kind: Kind::Flag,
            });
            rows.push(((*name).to_owned(), Some(flag.help)));
        }
        None => {}
    }
    let mut usage = format!("usage: {tool} [-h]");
    for (row, description) in &rows {
        if description.is_some() {
            usage.push_str(&format!(" [{row}]"));
        } else {
            usage.push_str(&format!(" {row}"));
        }
    }
    let column = rows
        .iter()
        .map(|(row, _)| row.len() + 4)
        .max()
        .unwrap_or(0)
        .min(HELP_COLUMN);
    let mut help = format!(
        "{usage}\n\n{about}\n\noptional arguments:\n  {:<width$}show this help message and exit\n",
        "-h, --help",
        width = column - 2
    );
    for (row, description) in &rows {
        if let Some(description) = description {
            help.push_str(&format!(
                "  {row:<width$}{description}\n",
                width = column - 2
            ));
        } else {
            help.push_str(&format!("  {row}\n"));
        }
    }
    let reader = Reader::new(tool, &usage, &help, Prefixes::Select, &options);
    reader.parse(args).map(|values| {
        let options = Options {
            quint: required(&values, "--quint"),
            output: required(&values, "--output"),
        };
        (options, values)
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
    limit: impl Into<Option<Duration>>,
) -> crate::args::Parsed<PooledOptions> {
    use crate::args::Parsed;
    let limit = limit.into();
    let usage = format!(
        "usage: {tool} [-h] --quint QUINT --output OUTPUT [--jobs JOBS] [--timeout TIMEOUT]"
    );
    let help = format!(
        "{usage}\n\n{about}\n\noptional arguments:\n  -h, --help       show this help message and exit\n  --quint QUINT\n  --output OUTPUT\n  --jobs JOBS      simultaneous Quint runs\n  --timeout TIMEOUT\n                   seconds per run (default {}); 0 leaves the deadline to the caller\n",
        limit.map_or(0, |value| value.as_secs())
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
        None => limit,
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
