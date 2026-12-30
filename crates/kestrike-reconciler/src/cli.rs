//! The command line, `kestrike-reconciler <command> --config <file>`, `kestrike-reconciler marks <file>` or
//! `kestrike-reconciler format-set`, and the process's exit codes. `sealed` takes an optional `--field <name>`
//! behind its configuration and `report` the path of a host report file; [`parse`] judges both ahead of any
//! read.

use std::fmt;
use std::io::Write;
use std::path::PathBuf;

use kestrike::failover::records::Host;

use crate::check::{Prior, Words};
use crate::part::Field;

/// `init` recorded the watermark, `run` stopped on SIGTERM or SIGINT after its tick in progress, `verdict` read
/// the zone's volumes complete, whatever the verdicts it printed, `sealed` printed the zone part of a sealed
/// status its reader accepted, `report` printed a host report its reader accepted, or `format-set` printed the
/// set its build declares.
/// `init`, `verdict`, `check`, `install`, `sealed` and `report` return [`EXIT_OK`] only if the report write
/// succeeds ([`reported`]).
pub const EXIT_OK: u8 = 0;
/// The store table failed to open, the signal handlers failed to install, the boot clock failed to read (`run`,
/// and `verdict` ahead of its one read), or the status writer's draw from the operating system's entropy failed. A
/// boot clock that fails to read at the end of the withdrawing tick exits [`EXIT_WITHDRAWN`].
/// For `sealed`, the state directory's `status.sealed` is absent, could not be read or was refused, or the
/// accepted status holds no part of the configuration's zone. For `report`, the report file is absent, could not
/// be read or was refused.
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

pub const USAGE: &str = "usage: kestrike-reconciler init --config <file>\n       kestrike-reconciler run --config <file>\n       kestrike-reconciler verdict --config <file>\n       kestrike-reconciler marks <file>\n       kestrike-reconciler check --config <file> --candidate <file> [--prior <file> --prior-sha256 <digest>] [--retire <host>]... [--lost <host>]... [--uncompared]\n       kestrike-reconciler install --config <file> --candidate <file> --sha256 <digest> --lock <file> --directory <file> [--prior <file> --prior-sha256 <digest>] [--retire <host>]... [--lost <host>]... [--uncompared]\n       kestrike-reconciler format-set\n       kestrike-reconciler sealed --config <file> [--field <name>]\n       kestrike-reconciler report --config <file> <report file>\n";

/// `GUIDE` is relative to the repository root.
pub const GUIDE: &str = "docs/agents/reconciler.md";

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
    Init {
        config: PathBuf,
    },
    /// Surveys the zone and publishes its status each tick until a stop request, a withdrawn store client, or a
    /// state directory or store table that fails to open.
    Run {
        config: PathBuf,
    },
    /// Reads the zone's volume listing once and prints the zone loop's verdict for each listed volume. It opens
    /// neither the state directory nor the store table.
    Verdict {
        config: PathBuf,
    },
    /// `marks` prints the format version and each mark from the watermark file at `file`.
    Marks {
        file: PathBuf,
    },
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
    /// `field` names. It reads `status.sealed` without the directory's lock and writes nothing.
    Sealed {
        config: PathBuf,
        field: Option<Field>,
    },
    /// Prints the host report in `file`, authenticated under the key the configuration's directory file holds for
    /// the report's writer. It opens no state directory and writes nothing.
    Report {
        config: PathBuf,
        file: PathBuf,
    },
}

fn digest(text: &str) -> Option<String> {
    crate::file::key(text).map(|_| text.to_owned())
}

fn named(hosts: &mut Vec<Host>, host: &str) -> Option<()> {
    let digits = !host.is_empty() && host.bytes().all(|digit| digit.is_ascii_digit());
    let host = digits.then(|| host.parse().ok().and_then(Host::new))??;
    if hosts.contains(&host) {
        return None;
    }
    hosts.push(host);
    Some(())
}

/// The values behind `flags`, which open `args` in that order with one word behind each, and the words that
/// follow them. `before` counts the words between the command and `args`.
///
/// # Errors
///
/// The place of the first word that does not fit: its count among the words behind the command, in this
/// module's own words. The place copies no word of the command line, so a refusal spells no path, digest or
/// key that a slip put in another word's place. An optional word that stands in a fixed word's place is
/// named, as one of this module's own: it is a right word ahead of its place.
fn head<'a, const N: usize>(
    args: &'a [String],
    before: usize,
    flags: [&str; N],
) -> Result<([&'a str; N], &'a [String]), String> {
    let mut values = [""; N];
    for (at, flag) in flags.into_iter().enumerate() {
        let count = before + 2 * at + 1;
        values[at] = match &args[(2 * at).min(args.len())..] {
            [word, value, ..] if word == flag => value.as_str(),
            [word] if word == flag => {
                return Err(format!("`{flag}`, word {count}, has no word behind it"));
            }
            [] => return Err(format!("`{flag}`, word {count}, is missing")),
            [word, ..] => {
                let early = OPTIONAL.into_iter().find(|optional| word == optional);
                return Err(match early {
                    Some(optional) => format!(
                        "word {count} is `{optional}`, an optional word, and `{flag}` stands ahead of every \
                         optional word"
                    ),
                    None => format!("word {count} is not `{flag}`"),
                });
            }
        };
    }
    Ok((values, &args[2 * N..]))
}

const OPTIONAL: [&str; 5] = [
    "--prior",
    "--prior-sha256",
    "--retire",
    "--lost",
    "--uncompared",
];

/// The optional words of `check` and `install` in `args`, which stand `before` words behind the command.
///
/// # Errors
///
/// The place of the first word that does not fit, as [`head`] states one, or the pair of words that do not
/// stand together.
fn words(args: &[String], before: usize) -> Result<Words, String> {
    let mut words = Words::default();
    let (mut prior, mut sha256) = (None, None);
    let mut rest = args;
    while let [word, tail @ ..] = rest {
        let count = before + args.len() - rest.len() + 1;
        let Some(flag) = OPTIONAL.into_iter().find(|flag| word == flag) else {
            return Err(format!(
                "word {count} is none of `--prior`, `--prior-sha256`, `--retire`, `--lost` and `--uncompared`"
            ));
        };
        let second = || format!("word {count} is a second `{flag}`");
        if flag == "--uncompared" {
            if std::mem::replace(&mut words.uncompared, true) {
                return Err(second());
            }
            rest = tail;
            continue;
        }
        let [value, tail @ ..] = tail else {
            return Err(format!("`{flag}`, word {count}, has no word behind it"));
        };
        let behind = |fault: &str| format!("word {}, behind `{flag}`, {fault}", count + 1);
        let host = || behind("is no host's number or names a host a second time");
        match flag {
            "--prior" if prior.is_some() => return Err(second()),
            "--prior" => prior = Some(PathBuf::from(value)),
            "--prior-sha256" if sha256.is_some() => return Err(second()),
            "--prior-sha256" => sha256 = Some(digest(value).ok_or_else(|| behind(DIGITS))?),
            "--retire" => named(&mut words.retire, value).ok_or_else(host)?,
            _ => named(&mut words.lost, value).ok_or_else(host)?,
        }
        rest = tail;
    }
    words.prior = match (prior, sha256) {
        (Some(path), Some(sha256)) if !words.uncompared => Some(Prior { path, sha256 }),
        (None, None) => None,
        (Some(_), Some(_)) => return Err("`--prior` stands beside `--uncompared`".to_owned()),
        _ => return Err("`--prior` and `--prior-sha256` stand one without the other".to_owned()),
    };
    Ok(words)
}

const DIGITS: &str = "is not 64 lowercase hexadecimal digits";

const WORDS: &str = "optional `--prior <file> --prior-sha256 <digest>`, `--retire <host>` for each host the edit \
                     retires, `--lost <host>` beside it for each such host that the compared directory does \
                     not list `draining`, and `--uncompared`, which excludes `--prior`";

fn check(args: &[String]) -> Result<Command, String> {
    let parsed = head(args, 0, ["--config", "--candidate"])
        .and_then(|(fixed, rest)| Ok((fixed, words(rest, 4)?)));
    let ([config, candidate], words) = parsed.map_err(|place| {
        format!("expected `--config <file> --candidate <file>` and then {WORDS} after check, where {place}")
    })?;
    Ok(Command::Check {
        config: PathBuf::from(config),
        candidate: PathBuf::from(candidate),
        words,
    })
}

fn install(args: &[String]) -> Result<Command, String> {
    let parsed =
        head(args, 0, ["--config", "--candidate", "--sha256"]).and_then(|(fixed, rest)| {
            let sha256 =
                digest(fixed[2]).ok_or_else(|| format!("word 6, behind `--sha256`, {DIGITS}"))?;
            let (placed, rest) = head(rest, 6, ["--lock", "--directory"])?;
            Ok((fixed, sha256, placed, words(rest, 10)?))
        });
    let ([config, candidate, _], sha256, [lock, directory], words) = parsed.map_err(|place| {
        format!(
            "expected `--config <file> --candidate <file> --sha256 <digest> --lock <file> --directory <file>`, \
             each digest as 64 lowercase hexadecimal digits, and then {WORDS} after install, where {place}"
        )
    })?;
    Ok(Command::Install {
        config: PathBuf::from(config),
        candidate: PathBuf::from(candidate),
        sha256,
        lock: PathBuf::from(lock),
        directory: PathBuf::from(directory),
        words,
    })
}

/// The `sealed` command of `args`, the arguments behind the word. A `--field` name is held to the members of a
/// zone part's view here, ahead of any read.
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
            "`--field` names no field of a zone part: {name:?}; a field reads `zones.<path>` as the status \
             contract names it, and no name stands below `zones.rows`"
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

/// The command `args`, the arguments after the program name, name.
///
/// # Errors
///
/// `parse` names unknown commands and reports that `--help` and `-h` must appear alone and that `format-set` takes
/// no argument. For empty input or malformed `init`, `run`, or `verdict` arguments, it reports the expected
/// `--config <file>`. For `check` and `install` it reports the expected words and the
/// place of the first word that does not fit ([`head`]). For `sealed` it reports the expected words or a `--field`
/// name that names no field, and for `report` the expected `--config <file> <report file>`.
/// If any argument contains a control character, `parse` returns the place of the first such argument, the
/// command or a word by its count behind the command, and prints no argument. The error opens `expected`, as
/// every refusal of a command line's words does.
pub fn parse(args: &[String]) -> Result<Command, String> {
    if let Some(at) = args
        .iter()
        .position(|arg| arg.chars().any(char::is_control))
    {
        let place = match at {
            0 => "the command".to_owned(),
            at => format!("word {at} behind the command"),
        };
        return Err(format!(
            "expected no control character in the command line, where {place} holds one"
        ));
    }
    let Some(command) = args.first() else {
        return Err("expected `--config <file>` after the command".to_owned());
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
        "--help" | "-h" => {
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
