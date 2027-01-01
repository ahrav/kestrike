//! The command line, `kestrike-reconciler <command> --config <file>`, `kestrike-reconciler marks <file>`,
//! `kestrike-reconciler format-set` or `kestrike-reconciler running-file [--kept <file>]...`, and the process's
//! exit codes. `sealed` takes an optional `--field <name>` behind its configuration, `report` the path of a host
//! report file and `running-file` the path of each kept executable; [`parse`] judges each ahead of any read.
//!
//! NO-WORD-COPIED: a refused command line of `check` or `install` reads the line of the first word the parse
//! refuses, built from the usage's own words: a flag by its name and its place. It opens with `expected` and
//! copies no word of the command line, so a reader of that line reads no path and no digest. Two refusals stand
//! ahead of that parse for every command and copy no word either, under an opening of their own: the fixed
//! line `an argument is not valid UTF-8`, which the program writes for an argument it cannot read as text, and
//! the fixed line `an argument holds a control character` of [`parse`].

use std::fmt;
use std::io::Write;
use std::path::PathBuf;

use kestrike::failover::records::Host;

use crate::check::{Prior, Words};
use crate::part::Field;

/// `init` recorded the watermark, `run` stopped on SIGTERM or SIGINT after its tick in progress, `verdict` read
/// the zone's volumes complete, whatever the verdicts it printed, `sealed` printed the zone part of a sealed
/// status its reader accepted or the one member of that part or of the status's stamp that `--field` names,
/// `report` printed a host report its reader accepted, `format-set` printed the
/// set its build declares, or `running-file` read every digest it names.
/// `init`, `verdict`, `check`, `install`, `sealed`, `report` and `running-file` return [`EXIT_OK`] only if the
/// report write succeeds ([`reported`]).
pub const EXIT_OK: u8 = 0;
/// The store table failed to open, the signal handlers failed to install, the boot clock failed to read (`run`,
/// and `verdict` ahead of its one read), or the status writer's draw from the operating system's entropy failed. A
/// boot clock that fails to read at the end of the withdrawing tick exits [`EXIT_WITHDRAWN`].
/// For `sealed`, the state directory's `status.sealed` is absent, could not be read or was refused, or the
/// accepted status holds no part of the configuration's zone. For `report`, the report file is absent, could not
/// be read or was refused. For `running-file`, a digest reads `unread` on its line.
/// The program sets the core limit and the file size signal's action at its start: where either fails, every
/// command, `format-set` among them, first writes that step's line to standard error and ends here once that
/// write returns, with no set.
/// On report write failure, [`reported`] maps [`EXIT_OK`] to [`EXIT_OPEN`].
pub const EXIT_OPEN: u8 = 1;
/// The command line, the configuration or a file it names failed a check. For `format-set`, the executable could
/// not be read, so no set is printed, or the set could not be written.
pub const EXIT_CONFIG: u8 = 2;
/// The store client withdrew under its alarm: `Regression`, `Checkpoint`, `Log` or `Namespace`
/// (`storage::store::Alarm`).
pub const EXIT_WITHDRAWN: u8 = 3;
/// The state directory failed a check or another process holds its lock. For `init` and `run`, `State::open` kept
/// an entry at `watermark.tmp` (`StateError::Staging`). For `init`, the state directory already holds a watermark,
/// or holds none and another entry. For `run`, the state directory holds no watermark, its watermark failed to
/// load or reload, or a status failed to publish into it on a tick after which the store client reads admitted; a
/// publish that fails on the withdrawing tick exits [`EXIT_WITHDRAWN`].
pub const EXIT_STATE: u8 = 4;
/// `verdict` read the zone's volumes incomplete: the listing failed, or it named a volume in two forms.
pub const EXIT_INCOMPLETE: u8 = 5;

pub const EXIT_LOCKED: u8 = 6;
pub const EXIT_DIGEST: u8 = 7;
pub const EXIT_UNPLACED: u8 = 9;
pub const EXIT_UNCONFIRMED: u8 = 10;

pub const USAGE: &str = "usage: kestrike-reconciler init --config <file>\n       kestrike-reconciler run --config <file>\n       kestrike-reconciler verdict --config <file>\n       kestrike-reconciler marks <file>\n       kestrike-reconciler check --config <file> --candidate <file> [--prior <file> --prior-sha256 <digest>] [--retire <host>]... [--lost <host>]... [--uncompared]\n       kestrike-reconciler install --config <file> --candidate <file> --sha256 <digest> --lock <file> --directory <file> [--prior <file> --prior-sha256 <digest>] [--retire <host>]... [--lost <host>]... [--uncompared]\n       kestrike-reconciler format-set\n       kestrike-reconciler sealed --config <file> [--field <name>]\n       kestrike-reconciler report --config <file> <report file>\n       kestrike-reconciler running-file [--kept <file>]...\n       kestrike-reconciler help | --help | -h\n       kestrike-reconciler version | --version | -V\n";

/// `GUIDE` is relative to the repository root.
pub const GUIDE: &str = "docs/agents/reconciler.md";

/// What each command does, what it reads and whether it writes: one line for each line of [`USAGE`], in the
/// usage's order, which [`help`] prints behind that line.
const DOES: [&str; 12] = [
    "reads the configuration, the directory file and the status key file; writes: makes the state directory \
     where none stands and records the empty watermark in it; run it only for the first reconciler the zone \
     has had, and bring the recorded watermark into a directory whose zone has run before, on this host or \
     another",
    "reads the files `init` reads and, at its start, the state directory's watermark, status document and \
     seal, then each tick the directory file, the store table and the zone's EC2 listings; writes the status \
     files and the watermark into the state directory and no store record, until SIGTERM or SIGINT",
    "reads the files `init` reads and the zone's volume listing once, and prints each volume's verdict; writes \
     nothing",
    "reads one watermark file and prints its marks; writes nothing",
    "reads the configuration, the candidate, the directory file in place and, behind `--prior`, the kept copy \
     and the state directory's status document, and prints what the candidate changes; writes nothing",
    "reads what `check` reads; writes: puts the candidate in the directory file's place under the lock file and \
     keeps a copy of the file it replaces",
    "reads its own executable and prints the formats the build declares; writes nothing",
    "reads the files `init` reads and the state directory's sealed status, and prints the zone's part or one \
     field; writes nothing",
    "reads the files `init` reads and one host report file, and prints the report; writes nothing",
    "asks the service manager for the unit's main process and the executable its `ExecStart` names, reads the \
     file the process executes, that executable and each kept file, and prints a digest of each; writes \
     nothing and starts none of them",
    "prints this text; writes nothing",
    "prints the build's revision and the formats the build declares; `--version` and `-V` answer at any place \
     of a command line; writes nothing",
];

/// Each exit status in one clause, under the sentence on where the program names the condition: a line on
/// standard error, or the report on standard output of a `running-file` that ends 1 and of a `verdict` that ends 5.
/// The line of a `format-set` that ends 2 is attempted and not owed, as the cache crate's word says of it.
/// 126 is the status of the CPU check that runs ahead of the program's first instruction.
const EXITS: &str = "exit status; behind every status but 0 the program names the condition, in a line on standard error or, as `running-file` at 1 and `verdict` at 5 can, in its report on standard output; a `format-set` at 2 prints its line only where standard error takes it:\n  \
                     0    the command did its work; `run` stopped on SIGTERM or SIGINT\n  \
                     1    a start failed ahead of its work, `run` could not open the store table, `run` or `verdict` could not read its \
                     clock, `--version` found no recorded revision, `sealed`, `report` or `running-file` could not read or refused what it was asked \
                     for, or standard output refused a report whose work stands\n  \
                     2    the command line, the configuration, a file it names or a candidate failed a check; `format-set` could not read its executable or write its set\n  \
                     3    `run`: the store client withdrew under its alarm\n  \
                     4    `init`, `run`: the state directory failed a check or is locked; `init` found a \
                     watermark or another entry, `run` found no watermark, could not load it or could not publish a status\n  \
                     5    `verdict`: the read of the zone's volumes was incomplete\n  \
                     6    `install`: another process holds the lock\n  \
                     7    `install`: the candidate's bytes are not those that `--sha256` names\n  \
                     9    `install`: a step up to the placing failed, and this run put no file in \
                     place\n  \
                     10   `install`: this run put the new file in place, and what the configured name holds now, or whether the placing lasts, was not confirmed\n  \
                     126  ahead of every command: the host's CPU lacks a feature that the build requires\n";

/// The help: behind each line of [`USAGE`] the line of [`DOES`] for its command, then [`EXITS`], then the
/// guide's path.
pub fn help() -> String {
    let mut text = String::new();
    for (usage, does) in USAGE.lines().zip(DOES) {
        text.push_str(usage);
        text.push_str("\n           ");
        text.push_str(does);
        text.push('\n');
    }
    text.push_str(EXITS);
    text.push_str("guide: ");
    text.push_str(GUIDE);
    text.push_str(" (in the source repository)\n");
    text
}

/// `report` ignores stderr write errors so the caller retains control of the exit code.
pub fn report(message: fmt::Arguments<'_>) {
    let _ = writeln!(std::io::stderr(), "kestrike-reconciler: {message}");
}

pub fn print(text: &[u8]) -> std::io::Result<()> {
    use std::os::fd::AsFd;
    kestrike::soak::limits_as_errors()?;
    let duplicate = std::io::stdout().as_fd().try_clone_to_owned()?;
    std::fs::File::from(duplicate).write_all(text)
}

/// `reported` preserves the command's exit code when stdout accepts the report. On report write failure it
/// writes `standard output: <error>` followed by `stands` on standard error, and maps [`EXIT_OK`] to
/// [`EXIT_OPEN`].
pub fn reported(text: &[u8], code: u8, stands: fmt::Arguments<'_>) -> u8 {
    let Err(error) = print(text) else {
        return code;
    };
    report(format_args!("standard output: {error}{stands}"));
    match code {
        EXIT_OK => EXIT_OPEN,
        code => code,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Validates the configuration and the files it names, creates the state directory when absent, and records
    /// the empty watermark once.
    Init { config: PathBuf },
    /// Surveys the zone and publishes its status each tick until a stop request, a withdrawn store client, or a
    /// state directory or store table that fails to open.
    Run { config: PathBuf },
    /// Reads the zone's volume listing once and prints the zone loop's verdict for each listed volume. It opens
    /// neither the state directory nor the store table.
    Verdict { config: PathBuf },
    /// `marks` prints the format version and each mark from the watermark file at `file`.
    Marks { file: PathBuf },
    Check {
        config: PathBuf,
        candidate: PathBuf,
        words: Words,
    },
    Install {
        config: PathBuf,
        candidate: PathBuf,
        sha256: String,
        lock: PathBuf,
        directory: PathBuf,
        words: Words,
    },
    /// Prints the help ([`help`]) on standard output. It reads no file and writes nothing else.
    Help,
    /// Prints the format set this program's build declares, under the SHA-256 of the regular file at
    /// `/proc/self/exe`, which on the kernel's own `/proc` is the file the kernel started, this program's
    /// executable where the program is started by that executable's path, as
    /// `kestrike::failover::rollout::print::word` writes it. It reads no configuration and no file a configuration
    /// names, opens neither the state directory nor the store table, and sends no request. Once the program's
    /// startup is done it ends [`EXIT_OK`] or [`EXIT_CONFIG`]; where the startup's step for the core limit or for
    /// the file size signal's action fails, the program writes that step's line to standard error ahead of the
    /// word and ends [`EXIT_OPEN`] once that write returns, as for every command.
    FormatSet,
    /// Prints the zone part of the sealed status in the configuration's state directory, or the one member
    /// `field` names, of that part or of the status's stamp. It reads `status.sealed` without the directory's
    /// lock and writes nothing.
    Sealed {
        config: PathBuf,
        field: Option<Field>,
    },
    /// Prints the host report in `file`, authenticated under the key the configuration's directory file holds for
    /// the report's writer. It opens no state directory and writes nothing.
    Report { config: PathBuf, file: PathBuf },
    /// Prints which file the unit's main process executes at the word's read and the SHA-256 of each executable
    /// the deployment can start: the file at the unit's path and each file of `kept`, in the command line's
    /// order (`running_file`). It starts no file that it names and writes nothing.
    RunningFile { kept: Vec<PathBuf> },
}

/// The line of a flag that takes a value and stands as the last word.
fn valueless(flag: &str) -> String {
    format!("expected a value behind `{flag}`, the last word")
}

/// The line of a word that the optional words of `check` and `install` do not hold, with its place among
/// them: `place` counts every word behind the leading ones, a flag's value among them, from 1.
fn unknown(place: usize) -> String {
    format!(
        "expected one of `--prior`, `--prior-sha256`, `--retire`, `--lost` and `--uncompared` as word \
         {place} of the optional words, where another word stands"
    )
}

/// The digest that `text` spells behind `flag`, 64 lowercase hexadecimal digits.
///
/// # Errors
///
/// The line of any other text, which names `flag` and no part of `text`.
fn digest(flag: &str, text: &str) -> Result<String, String> {
    match crate::file::key(text) {
        Some(_) => Ok(text.to_owned()),
        None => Err(format!(
            "expected 64 lowercase hexadecimal digits behind `{flag}`"
        )),
    }
}

/// Adds the host that `text` names behind `flag` to `hosts`, the hosts that flag has named so far.
///
/// # Errors
///
/// The line of a text that is no host number, or of a host that `hosts` holds: either names `flag` and no
/// part of `text`.
fn named(hosts: &mut Vec<Host>, flag: &str, text: &str) -> Result<(), String> {
    let digits = !text.is_empty() && text.bytes().all(|digit| digit.is_ascii_digit());
    let host = digits.then(|| text.parse().ok().and_then(Host::new));
    let host = host.flatten().ok_or_else(|| {
        let max = u64::MAX;
        format!("expected a host number behind `{flag}`: decimal digits alone, from 1 to {max}")
    })?;
    if hosts.contains(&host) {
        return Err(format!("expected each host behind `{flag}` once"));
    }
    hosts.push(host);
    Ok(())
}

/// The line of `flag` where it stands a second time.
fn once(flag: &str, taken: bool) -> Result<(), String> {
    match taken {
        true => Err(format!("expected `{flag}` at most once")),
        false => Ok(()),
    }
}

/// The line of `--uncompared` and `flag`, a word of the prior pair, on one command line, where `beside` says
/// that the other of the two already stands.
fn apart(flag: &str, beside: bool) -> Result<(), String> {
    match beside {
        true => Err(format!("expected no `{flag}` beside `--uncompared`")),
        false => Ok(()),
    }
}

/// The optional words of `check` and `install` that `args` holds, the words behind the leading ones: each in
/// any place and at most once, but `--retire` and `--lost`, which stand once for each host.
///
/// # Errors
///
/// The line of the first word the parse refuses. A word of the prior pair that stands a second time, and a
/// word of that pair beside `--uncompared`, is refused where it is seen, ahead of its value; a pair that lacks
/// one of its two words is refused behind the last word. A line names the usage's own words and copies no
/// word of `args`.
fn words(mut args: &[String]) -> Result<Words, String> {
    let mut words = Words::default();
    let (mut prior, mut sha256) = (None, None);
    let all = args.len();
    loop {
        match args.first().map(String::as_str) {
            Some("--prior") => {
                once("--prior", prior.is_some())?;
                apart("--prior", words.uncompared)?;
            }
            Some("--prior-sha256") => {
                once("--prior-sha256", sha256.is_some())?;
                apart("--prior-sha256", words.uncompared)?;
            }
            Some("--uncompared") => {
                once("--uncompared", words.uncompared)?;
                apart("--prior", prior.is_some())?;
                apart("--prior-sha256", sha256.is_some())?;
            }
            _ => {}
        }
        let place = all - args.len() + 1;
        args = match args {
            [] => break,
            [flag, rest @ ..] if flag == "--uncompared" => {
                words.uncompared = true;
                rest
            }
            [flag, path, rest @ ..] if flag == "--prior" => {
                prior = Some(PathBuf::from(path));
                rest
            }
            [flag, text, rest @ ..] if flag == "--prior-sha256" => {
                sha256 = Some(digest("--prior-sha256", text)?);
                rest
            }
            [flag, host, rest @ ..] if flag == "--retire" => {
                named(&mut words.retire, "--retire", host)?;
                rest
            }
            [flag, host, rest @ ..] if flag == "--lost" => {
                named(&mut words.lost, "--lost", host)?;
                rest
            }
            [flag] => {
                let valued = ["--prior", "--prior-sha256", "--retire", "--lost"];
                let valued = valued.into_iter().find(|valued| flag == valued);
                return Err(valued.map_or_else(|| unknown(place), valueless));
            }
            _ => return Err(unknown(place)),
        };
    }
    words.prior = match (prior, sha256) {
        (Some(path), Some(sha256)) => Some(Prior { path, sha256 }),
        (None, None) => None,
        (Some(_), None) => {
            return Err("expected `--prior-sha256 <digest>` beside `--prior <file>`".to_owned());
        }
        (None, Some(_)) => {
            return Err("expected `--prior <file>` beside `--prior-sha256 <digest>`".to_owned());
        }
    };
    Ok(words)
}

/// The values of `flags`, the leading words of `command`, which stand in that order ahead of every other word
/// of `args`, and the words behind them.
///
/// # Errors
///
/// The line of the first place that holds no flag of `flags` with its value: the flag by its name and its
/// place, and no word of `args`.
fn leading<'a, const N: usize>(
    command: &str,
    flags: [&str; N],
    args: &'a [String],
) -> Result<([&'a str; N], &'a [String]), String> {
    let mut values = [""; N];
    let mut rest = args;
    for (at, flag) in flags.into_iter().enumerate() {
        let place = match at.checked_sub(1) {
            Some(before) => format!("behind the value of `{}`", flags[before]),
            None => format!("as the first word after {command}"),
        };
        rest = match rest {
            [word, value, rest @ ..] if word == flag => {
                values[at] = value.as_str();
                rest
            }
            [word] if word == flag => return Err(valueless(flag)),
            [] => {
                return Err(format!(
                    "expected `{flag}` {place}, where the command line ends"
                ));
            }
            _ => {
                return Err(format!(
                    "expected `{flag}` {place}, where another word stands"
                ));
            }
        };
    }
    Ok((values, rest))
}

/// The `check` command of `args`, the arguments behind the word.
///
/// # Errors
///
/// The line of [`leading`] for the two leading words, then the line of [`words`].
fn check(args: &[String]) -> Result<Command, String> {
    let ([config, candidate], rest) = leading("check", ["--config", "--candidate"], args)?;
    Ok(Command::Check {
        config: PathBuf::from(config),
        candidate: PathBuf::from(candidate),
        words: words(rest)?,
    })
}

/// The `install` command of `args`, the arguments behind the word.
///
/// # Errors
///
/// The line of [`leading`] for the five leading words, then the line of [`digest`] for the text behind
/// `--sha256`, then the line of [`words`].
fn install(args: &[String]) -> Result<Command, String> {
    let flags = [
        "--config",
        "--candidate",
        "--sha256",
        "--lock",
        "--directory",
    ];
    let ([config, candidate, sha256, lock, directory], rest) = leading("install", flags, args)?;
    Ok(Command::Install {
        config: PathBuf::from(config),
        candidate: PathBuf::from(candidate),
        sha256: digest("--sha256", sha256)?,
        lock: PathBuf::from(lock),
        directory: PathBuf::from(directory),
        words: words(rest)?,
    })
}

/// The `sealed` command of `args`, the arguments behind the word. A `--field` name is held to the members of a
/// zone part's view and of a status's stamp here, ahead of any read.
fn sealed(args: &[String]) -> Result<Command, String> {
    let (config, name) = match args {
        [flag, config] if flag == "--config" => (config, None),
        [flag, config, second, name] if flag == "--config" && second == "--field" => {
            (config, Some(name))
        }
        _ => {
            let expected =
                "expected `--config <file>` and an optional `--field <name>` after sealed";
            return Err(expected.to_owned());
        }
    };
    let unknown = |name: &String| {
        format!(
            "`--field` names no field of a sealed status: {name:?}; a field reads `zones.<path>` as the status \
             contract names it, with no name below `zones.rows`, or is one of `sealed_at_us`, `sequence`, \
             `writer`, `writer.boot` and `writer.host`"
        )
    };
    let field = name
        .map(|name| Field::named(name).ok_or_else(|| unknown(name)))
        .transpose()?;
    Ok(Command::Sealed {
        config: PathBuf::from(config),
        field,
    })
}

/// The `running-file` command of `args`, the arguments behind the word: `--kept <file>` any number of times.
/// Each path is held to an absolute one that no earlier `--kept` names, two spellings that are equal as paths
/// among them, here, ahead of any read.
fn running_file(mut args: &[String]) -> Result<Command, String> {
    let mut kept: Vec<PathBuf> = Vec::new();
    while let [flag, path, rest @ ..] = args {
        let path = PathBuf::from(path);
        if flag != "--kept" || !path.is_absolute() || kept.contains(&path) {
            break;
        }
        kept.push(path);
        args = rest;
    }
    match args {
        [] => Ok(Command::RunningFile { kept }),
        _ => Err(
            "expected `--kept <file>` any number of times after running-file, each path absolute and \
             none given twice"
                .to_owned(),
        ),
    }
}

/// The command `args`, the arguments after the program name, name.
///
/// # Errors
///
/// `parse` names unknown commands and reports that `help`, `--help` and `-h` must appear alone and that
/// `format-set` takes no argument. For empty input it reports that a command is expected, and for malformed
/// `init`, `run`, or `verdict` arguments the expected
/// `--config <file>`. For `check` and `install` it reports the first word it refuses, by the usage's own words
/// (NO-WORD-COPIED). For `sealed` it reports the expected words or a `--field`
/// name that names no field, for `report` the expected `--config <file> <report file>`, and for `running-file`
/// the expected `--kept <file>` words.
/// If any argument contains a control character, `parse` returns the fixed error
/// `an argument holds a control character`.
pub fn parse(args: &[String]) -> Result<Command, String> {
    if args.iter().any(|arg| arg.chars().any(char::is_control)) {
        return Err("an argument holds a control character".to_owned());
    }
    let Some(command) = args.first() else {
        return Err("expected a command as the first word, where the command line ends".to_owned());
    };
    let make: fn(PathBuf) -> Command = match command.as_str() {
        "init" => |config| Command::Init { config },
        "run" => |config| Command::Run { config },
        "verdict" => |config| Command::Verdict { config },
        "check" => return check(&args[1..]),
        "install" => return install(&args[1..]),
        "marks" => {
            return match &args[1..] {
                [file] => Ok(Command::Marks {
                    file: PathBuf::from(file),
                }),
                _ => Err("expected `<file>` after marks".to_owned()),
            };
        }
        "--help" | "-h" | "help" => {
            return match &args[1..] {
                [] => Ok(Command::Help),
                _ => Err(format!("expected no argument after `{command}`")),
            };
        }
        "format-set" => {
            return match &args[1..] {
                [] => Ok(Command::FormatSet),
                _ => Err("`format-set` takes no argument".to_owned()),
            };
        }
        "sealed" => return sealed(&args[1..]),
        "report" => {
            return match &args[1..] {
                [flag, config, file] if flag == "--config" => Ok(Command::Report {
                    config: PathBuf::from(config),
                    file: PathBuf::from(file),
                }),
                _ => Err("expected `--config <file> <report file>` after report".to_owned()),
            };
        }
        "running-file" => return running_file(&args[1..]),
        other => return Err(format!("unknown command {other:?}")),
    };
    match &args[1..] {
        [flag, config] if flag == "--config" => Ok(make(PathBuf::from(config))),
        _ => Err("expected `--config <file>` after the command".to_owned()),
    }
}

#[cfg(test)]
#[path = "cli_tests.rs"]
mod tests;
