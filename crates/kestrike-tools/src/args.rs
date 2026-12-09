//! [`Reader::parse`] parses command-line arguments against an [`Opt`] table, and [`Commands::parse`] reads a
//! command word before the options of that word's reader. Missing required options take precedence over
//! leftover arguments.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;

use crate::text::Text;

/// A check judges one value an option takes; its `Err` text follows `argument <names>: ` in the refusal.
pub type Check = fn(&Text) -> Result<(), String>;

pub fn any(_: &Text) -> Result<(), String> {
    Ok(())
}

/// `integer` reads `text` as Python 3.9's `argparse` reads a value of `type=int`: as `int` reads a text
/// under its default limit of 4,300 digits, leading zeros counted, each non-ASCII decimal digit as its
/// ASCII digit.
///
/// # Errors
///
/// For a text that `int` refuses, `integer` returns `invalid int value: ` and the text as
/// [`Text::repr`] writes it, which keeps a code point that Unicode 13.0 leaves unassigned as it is.
pub(crate) fn integer(text: &Text) -> Result<crate::json::Integer, String> {
    let digits = text.to_str().map_or_else(
        || text.clone(),
        |spelled| Text::from(crate::python::ascii_digits(spelled)),
    );
    crate::python::int(&crate::json::Value::String(digits))
        .map_err(|_| format!("invalid int value: {}", text.repr()))
}

pub(crate) fn integer_check(text: &Text) -> Result<(), String> {
    integer(text).map(drop)
}

/// One row of an option table: the names that select it, long names of the form `--name` and, on the help
/// row alone, `-h`, or the one name of a [`Kind::Positional`] row, and what it takes. [`Values::get`]
/// looks a row up by any of its names.
#[derive(Clone, Copy, Debug)]
pub struct Opt {
    pub names: &'static [&'static str],
    pub kind: Kind,
}

/// `parse` returns [`Parsed::Help`] when it accepts a `Kind::Help` option.
#[derive(Clone, Copy, Debug)]
pub enum Kind {
    Help,
    /// An option that takes one value. `check` judges the value of each occurrence `parse` reaches, the
    /// empty string and an explicit `--` (as in `--name=--`) included. `required` asks that the option
    /// appear.
    Value {
        required: bool,
        check: Check,
    },
    /// An option that takes one value at each occurrence and keeps every value in command-line order.
    /// `check` judges each value as it does for [`Kind::Value`].
    Repeated {
        check: Check,
    },
    /// An option that takes no value and is present or absent, as `action="store_true"` gives. An explicit
    /// value, as in `--name=V`, is refused as `ignored explicit argument 'V'`.
    Flag,
    /// An option that takes one or more values at each occurrence and keeps every value in command-line
    /// order, as `nargs="+"` with `action="append"` gives. Without an explicit value it takes each
    /// following argument of kind `Arg::Value`, at least one; with one, as in `--name=V`, it takes `V`
    /// alone. `check` judges each value as it does for [`Kind::Value`]. `required` asks that the option
    /// appear.
    Many {
        required: bool,
        check: Check,
    },
    /// A required argument that the command line gives by its position. Its row lists one name, which
    /// opens with a byte other than a dash and which [`Values::get`] looks the value up by. Each such
    /// row, in the table's order, takes the first leftover argument that reads as a value, and one
    /// `--` directly before or behind that argument leaves the leftovers. A row that takes a `--`
    /// which stands behind the `--` that ends the options, once that ending `--` has left the
    /// leftovers, receives an empty list, matching Python 3.9's `argparse`: [`Values::all`] returns
    /// an empty slice, and the row satisfies the positional requirement.
    Positional,
    /// Each occurrence takes one value from `choices`. At a value outside them the parser reports
    /// `invalid choice: <repr> (choose from <repr>, ...)`. `required` and a repeated occurrence behave as
    /// under [`Kind::Value`].
    Choice {
        required: bool,
        choices: &'static [&'static str],
    },
}

impl Opt {
    fn name(&self) -> String {
        self.names.join("/")
    }
}

#[derive(Clone, Copy)]
enum Judge {
    Check(Check),
    Choices(&'static [&'static str]),
}

impl Judge {
    fn judge(self, text: &Text) -> Result<(), String> {
        match self {
            Self::Check(check) => check(text),
            Self::Choices(choices) if choices.iter().any(|choice| *text == *choice) => Ok(()),
            Self::Choices(choices) => {
                let shown: Vec<String> = choices
                    .iter()
                    .map(|choice| Text::from(*choice).repr())
                    .collect();
                Err(format!(
                    "invalid choice: {} (choose from {})",
                    text.repr(),
                    shown.join(", ")
                ))
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Values(Vec<(&'static [&'static str], Vec<OsString>)>);

impl Values {
    /// Returns the value the command line gave for the row that lists `name`, `None` when the command
    /// line left the option out; any of a row's names selects it. A required option's value is `Some`.
    /// For a [`Kind::Positional`] row, `get` returns `None` if the row received an empty list and
    /// `Some` otherwise.
    /// It is the last entry of [`Values::all`]: the last value for a [`Kind::Repeated`] or [`Kind::Many`]
    /// row, whose every value `all` returns, and the empty value for a [`Kind::Flag`] row that appeared,
    /// whose presence [`Values::flag`] tells.
    ///
    /// # Panics
    ///
    /// `get` panics when no row of the option table lists `name`.
    #[track_caller]
    pub fn get(&self, name: &str) -> Option<&OsStr> {
        self.all(name).last().map(OsString::as_os_str)
    }

    /// Returns every value the command line gave for the row that lists `name`, in command-line order:
    /// each occurrence for a [`Kind::Repeated`] row, each value of each occurrence for a [`Kind::Many`]
    /// row, one empty value for a [`Kind::Flag`] row that appeared, and at most the last for any other
    /// row.
    ///
    /// # Panics
    ///
    /// `all` panics when no row of the option table lists `name`.
    #[track_caller]
    pub fn all(&self, name: &str) -> &[OsString] {
        match self.0.iter().find(|(names, _)| names.contains(&name)) {
            Some((_, values)) => values,
            None => panic!("the option table names {name}"),
        }
    }

    /// Whether the command line gave the [`Kind::Flag`] row that lists `name`.
    ///
    /// # Panics
    ///
    /// `flag` panics when no row of the option table lists `name`.
    #[track_caller]
    pub fn flag(&self, name: &str) -> bool {
        !self.all(name).is_empty()
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Parsed<T = Values> {
    Run(T),
    /// The caller writes the help to standard output and exits 0.
    Help(String),
    /// The caller writes `text` to standard error and exits with `code`.
    Refused {
        code: u8,
        text: String,
    },
}

impl<T> Parsed<T> {
    pub fn map<U>(self, run: impl FnOnce(T) -> U) -> Parsed<U> {
        match self {
            Self::Run(values) => Parsed::Run(run(values)),
            Self::Help(text) => Parsed::Help(text),
            Self::Refused { code, text } => Parsed::Refused { code, text },
        }
    }
}

/// Whether a unique prefix of a long name selects its row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prefixes {
    /// A unique prefix of a long name, as `--out` for `--output`, selects its row.
    Select,
    /// Only a whole name selects a row.
    Refuse,
}

pub struct Reader<'a> {
    tool: &'a str,
    usage: &'a str,
    help: &'a str,
    prefixes: Prefixes,
    options: &'a [Opt],
}

#[derive(Clone, Copy)]
struct Match<'a> {
    option: usize,
    string: &'a [u8],
    explicit: Option<&'a [u8]>,
}

/// How [`Reader::reads`] reads one argument.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reads {
    /// `--`, which ends the options.
    End,
    Value,
    Option,
    Unknown,
}

#[derive(Clone, Copy)]
enum Arg<'a> {
    Value,
    Unknown,
    Option(Match<'a>),
}

impl<'t> Reader<'t> {
    /// `tool` and `usage` open each refusal of code 2, which writes `usage`, a newline, then
    /// `<tool>: error: <message>`; `help` is returned unchanged in [`Parsed::Help`]. With
    /// [`Prefixes::Select`], a unique prefix of a long name selects its row; an exact long name and the `-h`
    /// cluster rules apply whatever `prefixes` says. In a table without a `Kind::Help` row, `-h`
    /// remains unrecognized, and `--help` follows the ordinary long-name rules.
    ///
    /// # Panics
    ///
    /// `new` panics on any violation of these requirements: each row lists at least one name; each option
    /// name starts with `-`, spans at least two bytes, differs from `--`, and occurs exactly once in the
    /// table; a `Kind::Positional` row lists one name, which is not empty, opens with no dash and occurs
    /// once in the table; the table holds at most one
    /// `Kind::Help` row; `-h`, permitted on the help row alone, is the only short name.
    pub fn new(
        tool: &'t str,
        usage: &'t str,
        help: &'t str,
        prefixes: Prefixes,
        options: &'t [Opt],
    ) -> Self {
        let names: Vec<&str> = options
            .iter()
            .flat_map(|option| option.names.iter().copied())
            .collect();
        assert!(
            options.iter().all(|option| !option.names.is_empty()),
            "each option has a name"
        );
        for option in options {
            if let Kind::Positional = option.kind {
                let [name] = option.names else {
                    panic!("a positional row lists one name");
                };
                assert!(
                    !name.is_empty() && !name.starts_with('-'),
                    "the positional name {name:?} is not empty and opens with no dash"
                );
                continue;
            }
            for name in option.names {
                assert!(
                    name.starts_with('-') && name.len() >= 2 && *name != "--",
                    "the option name {name} starts with a dash and differs from --"
                );
            }
        }
        for (at, name) in names.iter().enumerate() {
            assert!(
                !names[..at].contains(name),
                "the option name {name} appears once"
            );
        }
        let helps: Vec<&Opt> = options
            .iter()
            .filter(|option| matches!(option.kind, Kind::Help))
            .collect();
        assert!(helps.len() <= 1, "the table holds at most one help row");
        for option in options {
            for name in option.names {
                let short = !name.starts_with("--") && !matches!(option.kind, Kind::Positional);
                assert!(
                    !short || (*name == "-h" && matches!(option.kind, Kind::Help)),
                    "the help row holds the one short name, -h; {name} breaks it"
                );
            }
        }
        Self {
            tool,
            usage,
            help,
            prefixes,
            options,
        }
    }

    /// The refusal of code 2 with `message`, in the form of each refusal of [`Reader::parse`].
    pub fn refuse<T>(&self, message: String) -> Parsed<T> {
        Parsed::Refused {
            code: 2,
            text: format!("{}\n{}: error: {message}\n", self.usage, self.tool),
        }
    }

    /// `parse` classifies every argument before it reads any value, so a classification error takes
    /// precedence over help and value errors. An occurrence of [`Kind::Value`] or [`Kind::Repeated`] consumes
    /// the next argument only when it lacks an explicit value and the next argument has kind `Arg::Value`.
    /// An occurrence of [`Kind::Many`] with an explicit value takes that value alone; without one it takes
    /// each next argument of kind `Arg::Value` up to the first that is not, and is refused where it takes
    /// none. `parse` calls the option's
    /// `check` for every supplied value; a later occurrence replaces an earlier one, except under
    /// [`Kind::Repeated`] and [`Kind::Many`], which keep each. `parse` returns
    /// `Parsed::Help` immediately upon accepting help. Missing required options take precedence over
    /// leftover arguments.
    pub fn parse(&self, args: &[OsString]) -> Parsed {
        match self.parse_known(args) {
            Parsed::Run((values, extras)) if extras.is_empty() => Parsed::Run(values),
            Parsed::Run((_, extras)) => self.refuse(unrecognized(&extras)),
            Parsed::Help(text) => Parsed::Help(text),
            Parsed::Refused { code, text } => Parsed::Refused { code, text },
        }
    }

    /// `parse_known` reads `args` as [`Reader::parse`] does and returns the leftover arguments, in
    /// command-line order, beside the values. Each `Kind::Positional` row, in the table's order, takes
    /// the first leftover that reads as a value, and the `--` that ends the options leaves the
    /// leftovers where it stands directly before or behind that value. A row that takes a `--` once
    /// the ending `--` has left the leftovers receives an empty list. A row that no leftover fills
    /// joins the refusal of the required options at its place in the table.
    pub fn parse_known(&self, args: &[OsString]) -> Parsed<(Values, Vec<OsString>)> {
        let args: Vec<&[u8]> = args.iter().map(|arg| arg.as_bytes()).collect();
        let mut kinds = Vec::with_capacity(args.len());
        let mut ended = None;
        for (at, arg) in args.iter().enumerate() {
            kinds.push(if ended.is_some() {
                Arg::Value
            } else if *arg == b"--" {
                ended = Some(at);
                Arg::Unknown
            } else {
                match self.classify(arg) {
                    Ok(kind) => kind,
                    Err(message) => return self.refuse(message),
                }
            });
        }
        let mut values: Vec<Vec<OsString>> = vec![Vec::new(); self.options.len()];
        let mut extras = Vec::new();
        let mut at = 0;
        while at < args.len() {
            let Arg::Option(found) = kinds[at] else {
                extras.push(at);
                at += 1;
                continue;
            };
            let option = &self.options[found.option];
            let check = match option.kind {
                Kind::Help => {
                    let Some(explicit) = found.explicit else {
                        return Parsed::Help(self.help.to_owned());
                    };
                    return match ignored(found.string, explicit) {
                        None => Parsed::Help(self.help.to_owned()),
                        Some(rest) => self.refuse(format!(
                            "argument {}: ignored explicit argument {}",
                            option.name(),
                            Text::from_os(OsStr::from_bytes(rest)).repr()
                        )),
                    };
                }
                Kind::Flag => {
                    if let Some(explicit) = found.explicit {
                        return self.refuse(format!(
                            "argument {}: ignored explicit argument {}",
                            option.name(),
                            Text::from_os(OsStr::from_bytes(explicit)).repr()
                        ));
                    }
                    values[found.option] = vec![OsString::new()];
                    at += 1;
                    continue;
                }
                Kind::Many { check, .. } => {
                    let mut taken = Vec::new();
                    match found.explicit {
                        Some(explicit) => taken.push(explicit),
                        None => {
                            while let Some(Arg::Value) = kinds.get(at + 1) {
                                at += 1;
                                taken.push(args[at]);
                            }
                        }
                    }
                    if taken.is_empty() {
                        return self.refuse(format!(
                            "argument {}: expected at least one argument",
                            option.name()
                        ));
                    }
                    at += 1;
                    for value in taken {
                        let value = OsStr::from_bytes(value);
                        if let Err(message) = check(&Text::from_os(value)) {
                            return self.refuse(format!("argument {}: {message}", option.name()));
                        }
                        values[found.option].push(value.to_owned());
                    }
                    continue;
                }
                Kind::Value { check, .. } | Kind::Repeated { check } => Judge::Check(check),
                Kind::Choice { choices, .. } => Judge::Choices(choices),
                Kind::Positional => unreachable!("a positional row selects by no option name"),
            };
            let value = match (found.explicit, kinds.get(at + 1)) {
                (Some(explicit), _) => explicit,
                (None, Some(Arg::Value)) => {
                    at += 1;
                    args[at]
                }
                (None, _) => {
                    return self
                        .refuse(format!("argument {}: expected one argument", option.name()));
                }
            };
            at += 1;
            let value = OsStr::from_bytes(value);
            if let Err(message) = check.judge(&Text::from_os(value)) {
                return self.refuse(format!("argument {}: {message}", option.name()));
            }
            let kept = &mut values[found.option];
            if !matches!(option.kind, Kind::Repeated { .. }) {
                kept.clear();
            }
            kept.push(value.to_owned());
        }
        let positional = |option: &Opt| matches!(option.kind, Kind::Positional);
        let mut filled = vec![false; self.options.len()];
        for row in (0..self.options.len()).filter(|&row| positional(&self.options[row])) {
            let taken = extras
                .iter()
                .copied()
                .find(|&at| matches!(kinds[at], Arg::Value));
            let Some(taken) = taken else {
                break;
            };
            let beside = |at: usize| at + 1 == taken || taken + 1 == at;
            let ending = |at: usize| Some(at) == ended && beside(at);
            // `argparse` strips the first `--` of the arguments a row takes: the ending `--` where it
            // stands beside the value, and otherwise a value that is itself `--`.
            if extras.iter().any(|&at| ending(at)) || args[taken] != b"--" {
                values[row].push(OsStr::from_bytes(args[taken]).to_owned());
            }
            filled[row] = true;
            extras.retain(|&at| at != taken && !ending(at));
        }
        let missing: Vec<String> = self
            .options
            .iter()
            .zip(values.iter().zip(&filled))
            .filter(|(option, (value, filled))| match option.kind {
                Kind::Value { required: true, .. }
                | Kind::Many { required: true, .. }
                | Kind::Choice { required: true, .. } => value.is_empty(),
                Kind::Positional => !**filled,
                _ => false,
            })
            .map(|(option, _)| option.name())
            .collect();
        if !missing.is_empty() {
            return self.refuse(format!(
                "the following arguments are required: {}",
                missing.join(", ")
            ));
        }
        let names = self.options.iter().map(|option| option.names);
        let extras = extras
            .iter()
            .map(|&at| OsStr::from_bytes(args[at]).to_owned())
            .collect();
        Parsed::Run((Values(names.zip(values).collect()), extras))
    }

    fn strings(&self) -> impl Iterator<Item = (usize, &'static [u8])> + '_ {
        self.options
            .iter()
            .enumerate()
            .filter(|(_, row)| !matches!(row.kind, Kind::Positional))
            .flat_map(|(option, row)| row.names.iter().map(move |name| (option, name.as_bytes())))
    }

    fn exact(&self, string: &[u8]) -> Option<usize> {
        self.strings()
            .find(|&(_, name)| name == string)
            .map(|(option, _)| option)
    }

    /// How [`Reader::parse`] reads `arg` by the table: the end of the options, a value, a row's option or
    /// an unknown option; `Err` holds the refusal's message of an ambiguous prefix.
    pub fn reads(&self, arg: &OsStr) -> Result<Reads, String> {
        if arg.as_bytes() == b"--" {
            return Ok(Reads::End);
        }
        Ok(match self.classify(arg.as_bytes())? {
            Arg::Value => Reads::Value,
            Arg::Unknown => Reads::Unknown,
            Arg::Option(_) => Reads::Option,
        })
    }

    fn classify<'a>(&self, arg: &'a [u8]) -> Result<Arg<'a>, String> {
        if arg.first() != Some(&b'-') {
            return Ok(Arg::Value);
        }
        if let Some(option) = self.exact(arg) {
            return Ok(Arg::Option(Match {
                option,
                string: arg,
                explicit: None,
            }));
        }
        if arg.len() == 1 {
            return Ok(Arg::Value);
        }
        if let Some(equals) = arg.iter().position(|&byte| byte == b'=') {
            let (string, explicit) = (&arg[..equals], &arg[equals + 1..]);
            if let Some(option) = self.exact(string) {
                return Ok(Arg::Option(Match {
                    option,
                    string,
                    explicit: Some(explicit),
                }));
            }
        }
        match self.prefix_matches(arg).as_slice() {
            [] => {}
            [found] => return Ok(Arg::Option(*found)),
            matches => {
                let names: Vec<String> = matches.iter().map(|found| shown(found.string)).collect();
                return Err(format!(
                    "ambiguous option: {} could match {}",
                    shown(arg),
                    names.join(", ")
                ));
            }
        }
        if looks_negative(arg) || arg.contains(&b' ') {
            return Ok(Arg::Value);
        }
        Ok(Arg::Unknown)
    }

    fn prefix_matches<'a>(&self, arg: &'a [u8]) -> Vec<Match<'a>> {
        let mut matches = Vec::new();
        if arg[1] == b'-' {
            let (prefix, explicit) = match arg.iter().position(|&byte| byte == b'=') {
                Some(equals) => (&arg[..equals], Some(&arg[equals + 1..])),
                None => (arg, None),
            };
            for (option, string) in self.strings() {
                if self.prefixes == Prefixes::Select && string.starts_with(prefix) {
                    matches.push(Match {
                        option,
                        string,
                        explicit,
                    });
                }
            }
        } else {
            for (option, string) in self.strings() {
                if string == &arg[..2] {
                    matches.push(Match {
                        option,
                        string,
                        explicit: Some(&arg[2..]),
                    });
                }
            }
        }
        matches
    }
}

/// One command word of a [`Commands`] reader and the reader of the arguments that follow it.
pub struct Word<'a> {
    pub word: &'a str,
    pub reader: Reader<'a>,
}

/// [`Commands::parse`] reads a command word and the options after it, as `argparse` reads a parser with
/// required subparsers named `command`.
pub struct Commands<'a> {
    destination: &'a str,
    top: Reader<'a>,
    words: &'a [Word<'a>],
}

/// The help row of a [`Commands`] reader's own table.
const TOP: [Opt; 1] = [Opt {
    names: &["-h", "--help"],
    kind: Kind::Help,
}];

impl<'a> Commands<'a> {
    /// `tool`, `usage` and `help` are those of the reader's own refusals and help, as [`Reader::new`]
    /// takes them; its one option is `-h`/`--help`, which a unique prefix selects. `words` holds each
    /// command word with the reader of its options.
    pub fn new(tool: &'a str, usage: &'a str, help: &'a str, words: &'a [Word<'a>]) -> Self {
        Self::with_destination(tool, usage, help, words, "command")
    }

    /// `destination` names the required command word in diagnostics.
    pub fn with_destination(
        tool: &'a str,
        usage: &'a str,
        help: &'a str,
        words: &'a [Word<'a>],
        destination: &'a str,
    ) -> Self {
        Self {
            destination,
            top: Reader::new(tool, usage, help, Prefixes::Select, &TOP),
            words,
        }
    }

    /// `parse` reads `args` in order up to the command word: help before it returns the reader's help,
    /// another argument that reads as an option is unrecognized, and the first other argument, `--`
    /// included where another argument follows it, is the command word; a `--` that ends `args` leaves the
    /// command missing. The word's reader parses the arguments after it, and its help and
    /// refusals are its own. The arguments that neither reader recognizes, those before the word first,
    /// are refused as unrecognized with the reader's own usage. `parse` returns the index of the word in
    /// `words` and the word's values.
    pub fn parse(&self, args: &[OsString]) -> Parsed<(usize, Values)> {
        let mut extras = Vec::new();
        let mut at = 0;
        while at < args.len() {
            let arg = args[at].as_bytes();
            if arg == b"--" {
                break;
            }
            match self.top.classify(arg) {
                Ok(Arg::Value) => break,
                Ok(Arg::Unknown) | Err(_) => extras.push(args[at].clone()),
                Ok(Arg::Option(found)) => match found
                    .explicit
                    .and_then(|explicit| ignored(found.string, explicit))
                {
                    None => return Parsed::Help(self.top.help.to_owned()),
                    Some(rest) => {
                        return self.top.refuse(format!(
                            "argument -h/--help: ignored explicit argument {}",
                            Text::from_os(OsStr::from_bytes(rest)).repr()
                        ));
                    }
                },
            }
            at += 1;
        }
        let trailing = args.get(at).is_some_and(|arg| arg == "--") && at + 1 == args.len();
        let Some(given) = args.get(at).filter(|_| !trailing) else {
            return self.top.refuse(format!(
                "the following arguments are required: {}",
                self.destination
            ));
        };
        let Some(index) = self
            .words
            .iter()
            .position(|word| given.as_bytes() == word.word.as_bytes())
        else {
            let choices: Vec<String> = self
                .words
                .iter()
                .map(|word| Text::from(word.word).repr())
                .collect();
            return self.top.refuse(format!(
                "argument {}: invalid choice: {} (choose from {})",
                self.destination,
                Text::from_os(given).repr(),
                choices.join(", ")
            ));
        };
        match self.words[index].reader.parse_known(&args[at + 1..]) {
            Parsed::Run((values, more)) => {
                extras.extend(more);
                if extras.is_empty() {
                    Parsed::Run((index, values))
                } else {
                    self.top.refuse(unrecognized(&extras))
                }
            }
            Parsed::Help(text) => Parsed::Help(text),
            Parsed::Refused { code, text } => Parsed::Refused { code, text },
        }
    }
}

/// `ignored` returns the part of the text attached to the help name `string` that `parse` refuses, `None`
/// when the argument is help. After a long name (as in `--help=x`, `--help=`) and after `-h=` with nothing
/// behind it, that part is the whole text. After `-h`, an attachment of `h`s alone (as in `-hh`) is help,
/// and any other attachment is refused from its first byte that differs from `h`.
fn ignored<'a>(string: &[u8], explicit: &'a [u8]) -> Option<&'a [u8]> {
    let short = string[1] != b'-';
    if !short || explicit.is_empty() {
        return Some(explicit);
    }
    let rest = explicit.iter().position(|&letter| letter != b'h')?;
    Some(&explicit[rest..])
}

/// `looks_negative` matches the `argparse` pattern `^-\d+$|^-\d*\.\d+$` as Python 3.9 matches it against
/// a text: `\d` is a decimal digit (category `Nd`) of Unicode 13.0, so a decimal digit that Unicode
/// assigned later is none, and `$` also matches before a final newline. `arg` reads as
/// [`Text::from_os`] decodes it, so a byte outside a UTF-8 sequence is a lone surrogate, which is no
/// digit, and an argument that is not UTF-8 is no negative number.
fn looks_negative(arg: &[u8]) -> bool {
    let Ok(arg) = std::str::from_utf8(arg) else {
        return false;
    };
    let arg = arg.strip_suffix('\n').unwrap_or(arg);
    let Some(number) = arg.strip_prefix('-') else {
        return false;
    };
    let digits = |part: &str| {
        part.chars()
            .all(|c| crate::classes::is_digit(c) && !crate::python::is_later_digit(u32::from(c)))
    };
    match number.split_once('.') {
        None => !number.is_empty() && digits(number),
        Some((whole, fraction)) => digits(whole) && !fraction.is_empty() && digits(fraction),
    }
}

/// The message of a refusal of the leftover arguments `extras`: `unrecognized arguments: ` and each
/// argument, joined by a space.
pub fn unrecognized(extras: &[OsString]) -> String {
    let shown: Vec<String> = extras.iter().map(|arg| shown(arg.as_bytes())).collect();
    format!("unrecognized arguments: {}", shown.join(" "))
}

fn shown(arg: &[u8]) -> String {
    Text::from_os(OsStr::from_bytes(arg)).to_string()
}

#[cfg(test)]
#[path = "args_tests.rs"]
mod tests;
