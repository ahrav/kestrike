//! [`parse`] and [`parse_chosen`] both require `--quint` and `--output`; `parse_chosen` also requires a
//! writer's [`Choice`]. The usage and help list the [`Choice`] option between `--quint` and `--output`.
//!
//! `--quint` and `--output` accept a value in the next argument or after `=`, where any text is the value,
//! the empty string and `--` included. A unique long-option prefix selects the matching option, and a
//! repeated option keeps its last value. The text of [`Parsed::Refused`] is the usage line and
//! `<tool>: error: <message>`, and its code is 2.

use std::ffi::{OsStr, OsString};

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

/// The writer requires one of `choices` as the option's value.
pub struct Choice {
    /// One long name that differs from `--help`, `--quint` and `--output`.
    pub name: &'static [&'static str; 1],
    pub choices: &'static [&'static str],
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
    read(tool, about, Some(choice), args).map(|(options, chosen)| {
        let chosen =
            chosen.expect("the reader returns a value of the choices for a required choice");
        (options, chosen)
    })
}

fn read(
    tool: &str,
    about: &str,
    choice: Option<&Choice>,
    args: &[OsString],
) -> crate::args::Parsed<(Options, Option<&'static str>)> {
    let mut options = OPTIONS.to_vec();
    let mut rows = vec!["--quint QUINT".to_owned(), "--output OUTPUT".to_owned()];
    if let Some(choice) = choice {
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
        rows.insert(1, format!("{name} {{{}}}", choice.choices.join(",")));
    }
    let usage = format!("usage: {tool} [-h] {}", rows.join(" "));
    let column = rows
        .iter()
        .map(|row| row.len() + 4)
        .max()
        .unwrap_or(0)
        .min(HELP_COLUMN);
    let mut help = format!(
        "{usage}\n\n{about}\n\noptional arguments:\n  {:<width$}show this help message and exit\n",
        "-h, --help",
        width = column - 2
    );
    for row in &rows {
        help.push_str(&format!("  {row}\n"));
    }
    let reader = Reader::new(tool, &usage, &help, Prefixes::Select, &options);
    reader.parse(args).map(|values| {
        let chosen = choice.and_then(|choice| {
            let given = values.get(choice.name[0])?;
            let mut entries = choice.choices.iter().copied();
            entries.find(|entry| OsStr::new(entry) == given)
        });
        let options = Options {
            quint: required(&values, "--quint"),
            output: required(&values, "--output"),
        };
        (options, chosen)
    })
}

/// `OPTIONS` marks `name` required, so the reader returns [`Values`] only with a value for it.
fn required(values: &Values, name: &str) -> OsString {
    values
        .get(name)
        .expect("the reader returns the values of a command line that gives each required option")
        .to_owned()
}
