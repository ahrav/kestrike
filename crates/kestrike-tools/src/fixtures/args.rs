//! The fixture writer's command line follows `argparse`'s conventions. It takes the required options
//! `--quint` and `--output`, the help option `-h`/`--help` and, where the writer declares a [`Flag`], that
//! flag.
//!
//! `--quint` and `--output` accept a value in the next argument or after `=`, where any text is the value,
//! the empty string and `--` included. A unique long-option prefix selects the matching option, and a
//! repeated option keeps its last value. The text of [`Parsed::Refused`] is the usage line and
//! `<tool>: error: <message>`, and its code is 2.
//!
//! Repeated occurrences leave the flag present. The parser rejects explicit values such as `--deep=x`.

use std::ffi::OsString;

use crate::args::{Kind, Opt, Prefixes, Reader, Values, any};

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

/// The writer's root checks whether its flag appeared before building traces.
pub struct Flag {
    /// One long name that differs from `--help`, `--quint` and `--output`. A name of at most 15 bytes keeps
    /// its help in the column of the other options' help.
    pub name: &'static [&'static str; 1],
    pub help: &'static str,
}

pub fn parse(tool: &str, about: &str, args: &[OsString]) -> Parsed {
    read(tool, about, None, args).map(|(options, _)| options)
}

/// `parse_flagged` reads the command line as [`parse`] does, with `flag` behind `--output` in the table, the
/// usage and the help, and returns beside the options whether the flag appeared.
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
    read(tool, about, Some(flag), args)
}

fn read(
    tool: &str,
    about: &str,
    flag: Option<&Flag>,
    args: &[OsString],
) -> crate::args::Parsed<(Options, bool)> {
    let mut options = OPTIONS.to_vec();
    let (usage, line) = match flag {
        Some(flag) => {
            let [name] = flag.name;
            assert!(
                name.len() <= 15,
                "the flag {name} is longer than the help's column"
            );
            options.push(Opt {
                names: flag.name,
                kind: Kind::Flag,
            });
            (
                format!(" [{name}]"),
                format!("  {name:<15}  {}\n", flag.help),
            )
        }
        None => (String::new(), String::new()),
    };
    let usage = format!("usage: {tool} [-h] --quint QUINT --output OUTPUT{usage}");
    let help = format!(
        "{usage}\n\n{about}\n\noptional arguments:\n  -h, --help       show this help message and exit\n  \
         --quint QUINT\n  --output OUTPUT\n{line}"
    );
    let reader = Reader::new(tool, &usage, &help, Prefixes::Select, &options);
    reader.parse(args).map(|values| {
        let set = flag.is_some_and(|flag| values.flag(flag.name[0]));
        let options = Options {
            quint: required(&values, "--quint"),
            output: required(&values, "--output"),
        };
        (options, set)
    })
}

/// `OPTIONS` marks `name` required, so the reader returns [`Values`] only with a value for it.
fn required(values: &Values, name: &str) -> OsString {
    values
        .get(name)
        .expect("the reader returns the values of a command line that gives each required option")
        .to_owned()
}
